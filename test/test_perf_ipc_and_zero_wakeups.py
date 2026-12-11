#!/usr/bin/env python3
"""
Tests de optimización del núcleo (0 wakeups en reposo, IPC persistente y tray event-driven):
1. Canal IPC persistente (IPCClient + servidor selectors): reutiliza un único socket TCP y reconecta ante cierre.
2. Apagado instantáneo sin timeouts en VirtualMicEngine, UDPAudioReceiver y VirtualMicIPC.
3. Conteo O(1) de dispositivos activos (get_active_device_count) y callback on_activity_changed.
"""

import socket
import struct
import threading
import time

from bindcurse.core.config import AUDIO_MAGIC
from bindcurse.gui.app import VirtualMicApp
from bindcurse.services.audio.engine import VirtualMicEngine
from bindcurse.services.network.ipc import IPCClient, send_ipc_command
from bindcurse.services.network.udp_receiver import UDPAudioReceiver


def test_instant_zero_wakeup_shutdown() -> None:
    print("=" * 60)
    print(" TEST: Cierre instantáneo sin timeouts (0 wakeups en reposo)")
    print("=" * 60)

    # 1. Audio worker blocking get() unblocks immediately via sentinel
    engine = VirtualMicEngine()
    t0 = time.monotonic()
    engine.shutdown()
    dt_audio = time.monotonic() - t0
    print(f"  [1] VirtualMicEngine.shutdown(): {dt_audio * 1000:.1f} ms")
    assert not engine._worker_thread.is_alive(), "El hilo de audio debería haber terminado"
    assert dt_audio < 0.3, f"Cierre de audio demasiado lento: {dt_audio:.3f}s"

    # 2. UDP receiver blocking recvfrom_into() unblocks immediately via loopback wake
    rx = UDPAudioReceiver(port=5992)
    rx.start()
    time.sleep(0.03)
    t0 = time.monotonic()
    rx.stop()
    dt_udp = time.monotonic() - t0
    print(f"  [2] UDPAudioReceiver.stop(): {dt_udp * 1000:.1f} ms")
    assert rx._thread is None
    assert dt_udp < 0.3, f"Cierre de UDP demasiado lento: {dt_udp:.3f}s"

    print("[✓] Cierre instantáneo sin polling validado.\n")


def test_udp_active_count_and_activity_events() -> None:
    print("=" * 60)
    print(" TEST: get_active_device_count() O(1) y eventos on_activity_changed")
    print("=" * 60)

    events = 0
    evt_lock = threading.Lock()
    chunks: list[bytes] = []

    def _on_activity() -> None:
        nonlocal events
        with evt_lock:
            events += 1

    port = 5994
    rx = UDPAudioReceiver(
        port=port,
        on_audio_chunk=lambda pcm, _addr: chunks.append(pcm),
        on_activity_changed=_on_activity,
    )
    rx.start()
    try:
        assert rx.get_active_device_count() == 0

        pcm = struct.pack("<4h", 8192, -8192, 16384, -16384)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.sendto(b"BINDCURSE_HELLO|1|48000|16|1|EventPhone", ("127.0.0.1", port))
            time.sleep(0.05)
            assert rx.get_active_device_count() == 1
            assert events >= 1

            s.sendto(AUDIO_MAGIC + struct.pack("<I", 0) + pcm, ("127.0.0.1", port))
            time.sleep(0.05)
            assert len(chunks) == 1
            assert chunks[0] == pcm
            assert rx.get_active_device_count() == 1

            # Bloquear debe bajar activos a 0 y disparar evento
            prev_events = events
            assert rx.toggle_block_ip("127.0.0.1") is True
            assert rx.get_active_device_count() == 0
            assert events > prev_events

            # Desbloquear + BYE debe bajar activos a 0 y disparar evento
            assert rx.toggle_block_ip("127.0.0.1") is False
            assert rx.get_active_device_count() == 1
            prev_events = events
            s.sendto(b"BINDCURSE_BYE", ("127.0.0.1", port))
            time.sleep(0.05)
            assert rx.get_active_device_count() == 0
            assert events > prev_events
    finally:
        rx.stop()

    print("[✓] Conteo activo y notificaciones de actividad validados.\n")


def test_persistent_ipc_keepalive() -> None:
    print("=" * 60)
    print(" TEST: Canal IPC persistente (keep-alive) y servidor selectors")
    print("=" * 60)

    port = 5996
    control_port = port + 1
    app = VirtualMicApp(udp_port=port)
    app._start_ipc_server()

    client = IPCClient(control_port=control_port, timeout=0.8)
    try:
        r1 = client.send("STATUS")
        assert r1 is not None and r1.get("ok") is True
        assert client._sock is not None
        first_fd = client._sock.fileno()

        # 20 peticiones consecutivas deben reutilizar exactamente el mismo socket TCP
        for i in range(20):
            resp = client.send("STATUS" if i % 2 == 0 else "CLEAR_INACTIVE")
            assert resp is not None and resp.get("ok") is True
            assert client._sock is not None and client._sock.fileno() == first_fd, (
                "IPCClient no reutilizó la conexión TCP persistente"
            )

        # Verificar compatibilidad simultánea con send_ipc_command (one-shot CLI)
        cli_resp = send_ipc_command(control_port, "STATUS")
        assert cli_resp is not None and cli_resp.get("ok") is True

        # Verificar reconexión automática tras cerrar el socket cliente
        client.close()
        r_after = client.send("STATUS")
        assert r_after is not None and r_after.get("ok") is True
    finally:
        client.close()
        t0 = time.monotonic()
        app._stop_ipc_server()
        dt_ipc = time.monotonic() - t0
        app.audio.shutdown()
        print(f"  VirtualMicIPC._stop_ipc_server(): {dt_ipc * 1000:.1f} ms")
        assert dt_ipc < 0.3, f"Cierre de servidor IPC demasiado lento: {dt_ipc:.3f}s"

    print("[✓] IPC keep-alive, compatibilidad CLI y cierre selectors validados.\n")


if __name__ == "__main__":
    test_instant_zero_wakeup_shutdown()
    test_udp_active_count_and_activity_events()
    test_persistent_ipc_keepalive()
