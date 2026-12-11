from __future__ import annotations

import audioop
import platform
import socket
import struct
import sys
import threading
import time
from dataclasses import dataclass, field
from typing import Callable, List, Tuple

from bindcurse.core import get_orchestrator
from bindcurse.core.config import (
    AUDIO_HEADER_SIZE,
    AUDIO_MAGIC,
    DEFAULT_BUFFER_SIZE,
    DEFAULT_UDP_PORT,
    PROTOCOL_PREFIX,
)
from bindcurse.services.network.os_network import (
    get_windows_ips,
    probe_primary_ip,
)

_SEQ_STRUCT = struct.Struct("<I")
_RECV_BUF_SIZE = 8192


@dataclass(slots=True)
class DeviceInfo:
    ip: str
    port: int
    client_name: str = "Dispositivo"
    session_state: str = "CONECTADO"  # "ENLAZADO", "TRANSMITIENDO", "DESCONECTADO"
    first_seen: float = field(default_factory=time.time)
    last_seen: float = field(default_factory=time.time)
    packets: int = 0
    lost_packets: int = 0
    expected_seq: int = 0
    bytes_received: int = 0
    kbps: float = 0.0
    pps: float = 0.0
    rms_level: float = 0.0
    peak_level: float = 0.0
    blocked: bool = False
    _window_bytes: int = 0
    _window_packets: int = 0
    _window_start: float = field(default_factory=time.monotonic)
    _last_seen_mono: float = field(default_factory=time.monotonic)

    @property
    def display_name(self) -> str:
        if self.client_name and self.client_name not in ("Dispositivo", "Cliente"):
            return f"{self.client_name}\n({self.ip}:{self.port})"
        return f"{self.ip}:{self.port}"

    @property
    def address_str(self) -> str:
        return f"{self.ip}:{self.port}"

    @property
    def is_active(self) -> bool:
        return (
            time.monotonic() - self._last_seen_mono
        ) < 2.5 and self.session_state != "DESCONECTADO"


def get_local_ips() -> List[Tuple[str, str]]:
    """
    Returns a list of (interface_or_label, ip_address) tuples for active local IPv4 addresses.
    The primary outbound LAN IP is placed first.
    """
    results: List[Tuple[str, str]] = []
    seen_ips: set[str] = set()

    primary_ip = probe_primary_ip()
    results.extend(get_orchestrator().get_local_ips(primary_ip))

    for _, ip in results:
        seen_ips.add(ip)

    # Fallback if primary wasn't in interface lists
    if primary_ip and primary_ip not in seen_ips:
        seen_ips.add(primary_ip)
        results.insert(0, ("Principal", primary_ip))

    # Generic fallback
    if not results:
        results.extend(get_windows_ips(primary_ip))
        for _, ip in results:
            seen_ips.add(ip)

    if not results:
        results.append(("Localhost", "127.0.0.1"))

    return results


class UDPAudioReceiver:
    """
    Listens for UDP packets on `port` (default 5005).
    Features:
    - Protocol handshakes:
        * BINDCURSE_DISCOVER -> BINDCURSE_HERE|<hostname>|<os>|<port>
        * BINDCURSE_HELLO    -> BINDCURSE_ACK|<hostname>|<os>
        * BINDCURSE_PING     -> BINDCURSE_PONG|<seq>
        * BINDCURSE_BYE      -> Graceful disconnect
    - Audio reception:
        * BCPM header: b'BCPM' + uint32_LE seq + raw PCM (16-bit 48kHz mono)
        * Raw PCM fallback (without BCPM header)
    - Real-time device tracking, packet loss detection, and audio level metering.
    """

    def __init__(
        self,
        port: int = DEFAULT_UDP_PORT,
        on_audio_chunk: Callable[[bytes, tuple[str, int]], None] | None = None,
        on_activity_changed: Callable[[], None] | None = None,
    ) -> None:
        self.port = port
        self.on_audio_chunk = on_audio_chunk
        self.on_activity_changed = on_activity_changed
        self.running = False
        self.compute_levels = True
        self._sock: socket.socket | None = None
        self._thread: threading.Thread | None = None
        self._lock = threading.Lock()

        self._devices: dict[str, DeviceInfo] = {}
        self._blocked_ips: set[str] = set()
        self.total_packets = 0
        self.total_bytes = 0
        self.current_rms = 0.0
        self.current_peak = 0.0
        self.last_packet_time = 0.0
        self._last_packet_mono = 0.0
        self.last_error: str | None = None

        self.host_name = platform.node() or "BindCurse Host"
        self.os_name = f"{platform.system()} {platform.release()}"

    def _notify_activity_changed(self) -> None:
        cb = self.on_activity_changed
        if cb is not None:
            try:
                cb()
            except Exception:
                pass

    def start(self) -> None:
        if self.running:
            return
        self.last_error = None
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
            except OSError:
                pass
            try:
                sock.setsockopt(
                    socket.SOL_SOCKET, socket.SO_RCVBUF, DEFAULT_BUFFER_SIZE
                )
            except OSError:
                pass
            sock.bind(("0.0.0.0", self.port))
            self._sock = sock
        except OSError as exc:
            self.last_error = f"No se pudo abrir UDP :{self.port} ({exc})"
            raise

        self.running = True
        self._thread = threading.Thread(
            target=self._recv_loop, name="UDPAudioReceiver", daemon=True
        )
        self._thread.start()

    def stop(self) -> None:
        self.running = False
        sock = self._sock
        if sock is not None:
            # Send a 1-byte loopback datagram so blocking recvfrom_into wakes immediately
            # on both Linux and Windows before closing the socket.
            try:
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as wake:
                    wake.sendto(b"\x00", ("127.0.0.1", self.port))
            except OSError:
                pass
            try:
                sock.close()
            except OSError:
                pass
            self._sock = None
        if self._thread is not None and self._thread.is_alive():
            self._thread.join(timeout=1.0)
        self._thread = None

    def get_active_device_count(self) -> int:
        """O(N) active device counter without cloning or sorting DeviceInfo objects."""
        now_mono = time.monotonic()
        with self._lock:
            count = 0
            for dev in self._devices.values():
                if (
                    not dev.blocked
                    and dev.session_state != "DESCONECTADO"
                    and (now_mono - dev._last_seen_mono) < 2.5
                ):
                    count += 1
            return count

    def get_devices_snapshot(self) -> list[DeviceInfo]:
        now_mono = time.monotonic()
        with self._lock:
            snapshot: list[DeviceInfo] = []
            for dev in self._devices.values():
                elapsed = now_mono - dev._window_start
                if elapsed >= 1.0:
                    dev.kbps = (dev._window_bytes * 8.0) / (elapsed * 1000.0)
                    dev.pps = dev._window_packets / elapsed
                    dev._window_bytes = 0
                    dev._window_packets = 0
                    dev._window_start = now_mono
                if now_mono - dev._last_seen_mono > 0.25:
                    dev.rms_level *= 0.6
                    dev.peak_level *= 0.6
                snapshot.append(
                    DeviceInfo(
                        ip=dev.ip,
                        port=dev.port,
                        client_name=dev.client_name,
                        session_state=dev.session_state,
                        first_seen=dev.first_seen,
                        last_seen=dev.last_seen,
                        packets=dev.packets,
                        lost_packets=dev.lost_packets,
                        expected_seq=dev.expected_seq,
                        bytes_received=dev.bytes_received,
                        kbps=dev.kbps,
                        pps=dev.pps,
                        rms_level=dev.rms_level,
                        peak_level=dev.peak_level,
                        blocked=dev.blocked,
                        _last_seen_mono=dev._last_seen_mono,
                    )
                )
            if now_mono - self._last_packet_mono > 0.15:
                self.current_rms *= 0.7
                self.current_peak *= 0.7
            return sorted(snapshot, key=lambda d: d.last_seen, reverse=True)

    def toggle_block_ip(self, ip: str) -> bool:
        changed = False
        result = False
        with self._lock:
            dev = self._devices.get(ip)
            if dev is not None:
                dev.blocked = not dev.blocked
                if dev.blocked:
                    self._blocked_ips.add(ip)
                else:
                    self._blocked_ips.discard(ip)
                result = dev.blocked
                changed = True
        if changed:
            self._notify_activity_changed()
        return result

    def clear_inactive_devices(self) -> int:
        now_mono = time.monotonic()
        removed = 0
        with self._lock:
            to_delete = [
                ip
                for ip, d in self._devices.items()
                if (now_mono - d._last_seen_mono) >= 2.0
                or d.session_state == "DESCONECTADO"
            ]
            for ip in to_delete:
                del self._devices[ip]
                self._blocked_ips.discard(ip)
                removed += 1
        if removed:
            self._notify_activity_changed()
        return removed

    def _handle_protocol_command(
        self,
        data: bytes,
        addr: tuple[str, int],
        now: float,
        now_mono: float,
        sock: socket.socket,
    ) -> None:
        """Processes BINDCURSE_ control commands and sends corresponding handshakes."""
        try:
            text = data.decode("utf-8", errors="ignore").strip()
            parts = text.split("|")
            cmd = parts[0]
            ip, port = addr

            # 1. Discovery: BINDCURSE_DISCOVER
            if cmd == "BINDCURSE_DISCOVER":
                resp = f"BINDCURSE_HERE|{self.host_name}|{self.os_name}|{self.port}"
                sock.sendto(resp.encode("utf-8"), addr)

            # 2. Handshake: BINDCURSE_HELLO|<ver>|<sr>|<bits>|<ch>|<clientName>
            elif cmd == "BINDCURSE_HELLO":
                client_name = parts[5] if len(parts) > 5 else "Cliente"
                with self._lock:
                    dev = self._devices.get(ip)
                    if dev is None:
                        dev = DeviceInfo(
                            ip=ip,
                            port=port,
                            client_name=client_name,
                            session_state="ENLAZADO",
                            first_seen=now,
                            last_seen=now,
                            _window_start=now_mono,
                            _last_seen_mono=now_mono,
                        )
                        self._devices[ip] = dev
                    else:
                        dev.port = port
                        dev.client_name = client_name
                        dev.session_state = "ENLAZADO"
                        dev.last_seen = now
                        dev._last_seen_mono = now_mono
                        dev.expected_seq = 0

                resp = f"BINDCURSE_ACK|{self.host_name}|{self.os_name}"
                sock.sendto(resp.encode("utf-8"), addr)
                self._notify_activity_changed()

            # 3. Latency Ping: BINDCURSE_PING|<seq>
            elif cmd == "BINDCURSE_PING":
                seq = parts[1] if len(parts) > 1 else "0"
                resp = f"BINDCURSE_PONG|{seq}"
                sock.sendto(resp.encode("utf-8"), addr)
                with self._lock:
                    dev = self._devices.get(ip)
                    if dev is not None:
                        dev.last_seen = now
                        dev._last_seen_mono = now_mono

            # 4. Disconnect: BINDCURSE_BYE
            elif cmd == "BINDCURSE_BYE":
                changed = False
                with self._lock:
                    dev = self._devices.get(ip)
                    if dev is not None:
                        dev.session_state = "DESCONECTADO"
                        dev.last_seen = now
                        dev._last_seen_mono = now_mono
                        changed = True
                if changed:
                    self._notify_activity_changed()

        except Exception:
            pass

    def _recv_loop(self) -> None:
        sock = self._sock
        if sock is None:
            return

        buf = bytearray(_RECV_BUF_SIZE)
        view = memoryview(buf)
        prefix_len = len(PROTOCOL_PREFIX)

        while self.running:
            try:
                nbytes, addr = sock.recvfrom_into(buf)
            except OSError:
                if self.running:
                    time.sleep(0.05)
                break

            if not self.running or nbytes <= 0:
                continue

            now = time.time()
            now_mono = time.monotonic()
            ip, port = addr[0], addr[1]

            # 1. Handle Protocol Control Packets (Handshakes, Discovery, Ping)
            if nbytes >= prefix_len and buf[:prefix_len] == PROTOCOL_PREFIX:
                self._handle_protocol_command(
                    bytes(view[:nbytes]), addr, now, now_mono, sock
                )
                continue

            # 2. Extract PCM Audio payload (BCPM Header vs Raw Stream) without copying
            if nbytes >= AUDIO_HEADER_SIZE and buf[:4] == AUDIO_MAGIC:
                seq = _SEQ_STRUCT.unpack_from(buf, 4)[0]
                pcm_start = AUDIO_HEADER_SIZE
                has_seq = True
            else:
                seq = 0
                pcm_start = 0
                has_seq = False

            # Ensure 16-bit alignment (2 bytes per sample)
            valid_len = (nbytes - pcm_start) & ~1
            if valid_len <= 0:
                continue

            pcm_view = view[pcm_start : pcm_start + valid_len]

            # Audio levels calculation in C (audioop) if GUI is active and IP is not blocked
            rms = 0.0
            peak = 0.0
            if self.compute_levels and ip not in self._blocked_ips:
                pcm_native: bytes | memoryview = (
                    pcm_view
                    if sys.byteorder == "little"
                    else audioop.byteswap(pcm_view, 2)
                )
                peak = audioop.max(pcm_native, 2) / 32768.0
                rms = audioop.rms(pcm_native, 2) / 32768.0

            became_active = False
            with self._lock:
                dev = self._devices.get(ip)
                if dev is None:
                    dev = DeviceInfo(
                        ip=ip,
                        port=port,
                        first_seen=now,
                        last_seen=now,
                        _window_start=now_mono,
                        _last_seen_mono=now_mono,
                    )
                    self._devices[ip] = dev
                    became_active = True
                else:
                    was_active = (
                        dev.session_state == "TRANSMITIENDO"
                        and (now_mono - dev._last_seen_mono) < 2.5
                    )
                    dev.port = port
                    dev.last_seen = now
                    dev._last_seen_mono = now_mono
                    if not was_active:
                        became_active = True

                if dev.blocked:
                    continue

                # Track sequence and packet loss
                if has_seq:
                    if dev.expected_seq != 0 and seq != dev.expected_seq:
                        if seq > dev.expected_seq:
                            lost = seq - dev.expected_seq
                            dev.lost_packets += lost
                    dev.expected_seq = (seq + 1) & 0xFFFFFFFF

                dev.session_state = "TRANSMITIENDO"
                dev.packets += 1
                dev.bytes_received += valid_len
                dev._window_bytes += valid_len
                dev._window_packets += 1

                if self.compute_levels:
                    dev.rms_level = min(1.0, rms)
                    dev.peak_level = min(1.0, peak)
                    self.current_rms = min(1.0, rms)
                    self.current_peak = min(1.0, peak)

                elapsed = now_mono - dev._window_start
                if elapsed >= 0.5:
                    dev.kbps = (dev._window_bytes * 8.0) / (elapsed * 1000.0)
                    dev.pps = dev._window_packets / elapsed
                    dev._window_bytes = 0
                    dev._window_packets = 0
                    dev._window_start = now_mono

                self.total_packets += 1
                self.total_bytes += valid_len
                self.last_packet_time = now
                self._last_packet_mono = now_mono

            if became_active:
                self._notify_activity_changed()

            if self.on_audio_chunk is not None:
                try:
                    self.on_audio_chunk(bytes(pcm_view), (ip, port))
                except Exception:
                    pass
