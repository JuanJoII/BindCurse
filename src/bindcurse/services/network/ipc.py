from __future__ import annotations

import json
import socket
import threading
from typing import Any, Dict


def _encode_ipc_command(command: str) -> bytes:
    parts = command.strip().split("|", 1)
    normalized = parts[0].strip().upper()
    if len(parts) > 1:
        normalized = f"{normalized}|{parts[1].strip()}"
    return (normalized + "\n").encode("utf-8")


class IPCClient:
    """
    Persistent keep-alive local TCP IPC client (newline-delimited JSON).
    Avoids creating a new TCP connection and TIME_WAIT socket on every poll/command.
    Automatically reconnects once if the server closed an idle socket.
    """

    def __init__(self, control_port: int, timeout: float = 0.8) -> None:
        self.control_port = control_port
        self.timeout = timeout
        self._sock: socket.socket | None = None
        self._recv_buf = bytearray()
        self._lock = threading.Lock()

    def _connect_locked(self) -> socket.socket:
        sock = socket.create_connection(
            ("127.0.0.1", self.control_port), timeout=self.timeout
        )
        sock.settimeout(self.timeout)
        try:
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        except OSError:
            pass
        self._sock = sock
        self._recv_buf.clear()
        return sock

    def _close_locked(self) -> None:
        sock = self._sock
        self._sock = None
        self._recv_buf.clear()
        if sock is not None:
            try:
                sock.close()
            except OSError:
                pass

    def _read_line_locked(self, sock: socket.socket) -> bytes:
        while True:
            nl = self._recv_buf.find(b"\n")
            if nl != -1:
                line = bytes(self._recv_buf[:nl])
                del self._recv_buf[: nl + 1]
                return line
            chunk = sock.recv(8192)
            if not chunk:
                if self._recv_buf:
                    line = bytes(self._recv_buf)
                    self._recv_buf.clear()
                    return line
                raise ConnectionResetError("IPC server closed connection")
            self._recv_buf.extend(chunk)

    def send(self, command: str) -> Dict[str, Any] | None:
        payload = _encode_ipc_command(command)
        with self._lock:
            for attempt in range(2):
                sock = self._sock
                try:
                    if sock is None:
                        sock = self._connect_locked()
                    sock.sendall(payload)
                    raw_line = self._read_line_locked(sock)
                    raw = raw_line.decode("utf-8", errors="replace").strip()
                    if raw:
                        return json.loads(raw)
                    return {"ok": True}
                except OSError:
                    self._close_locked()
                    if attempt == 0:
                        continue
                    return None
                except Exception:
                    return {"ok": True}
        return None

    def close(self) -> None:
        with self._lock:
            self._close_locked()


def send_ipc_command(control_port: int, command: str) -> Dict[str, Any] | None:
    """
    Sends a one-shot control command ('SHOW', 'HIDE', 'STOP', 'STATUS', 'TOGGLE_MONITOR',
    'TOGGLE_MUTE', etc.) to an already running VirtualMicApp instance on 127.0.0.1:control_port.
    Returns parsed JSON response if an instance is running, or None if not running.
    """
    try:
        payload = _encode_ipc_command(command)
        with socket.create_connection(("127.0.0.1", control_port), timeout=0.6) as sock:
            try:
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            except OSError:
                pass
            sock.sendall(payload)
            chunks: list[bytes] = []
            while True:
                buf = sock.recv(8192)
                if not buf:
                    break
                chunks.append(buf)
                if b"\n" in buf:
                    break
            raw = b"".join(chunks).decode("utf-8", errors="replace").strip()
            if raw:
                return json.loads(raw)
            return {"ok": True}
    except OSError:
        return None
    except Exception:
        return {"ok": True}
