#!/usr/bin/env python3
"""
Tests de validación de DSP de audio (audioop-lts en C) y aislamiento de lazy imports:
1. Escalado PCM s16le con saturación/clipping, ganancia 0, buffers vacíos y longitud impar.
2. Medición RMS y Peak en UDPAudioReceiver con paquetes BCPM y omisión para IPs bloqueadas.
3. Verificación de lazy imports: importar el demonio no carga dearpygui, numpy, PIL, resvg_py ni gui.theme/helpers.
"""

import socket
import struct
import sys
import time

from bindcurse.core.config import AUDIO_MAGIC, UserSettings
from bindcurse.gui.app import VirtualMicApp  # noqa: F401
from bindcurse.services.audio.engine import _scale_pcm_s16le
from bindcurse.services.network.udp_receiver import DeviceInfo, UDPAudioReceiver
from bindcurse.services.tray.base import TrayCallbacks, TrayState


def test_lazy_imports_and_slots() -> None:
    print("=" * 60)
    print(" TEST: Aislamiento de lazy imports y __slots__ (Python 3.14+)")
    print("=" * 60)

    assert sys.version_info >= (3, 14), f"Se esperaba Python >= 3.14, actual: {sys.version}"

    forbidden = [
        "numpy",
        "dearpygui",
        "PIL",
        "resvg_py",
        "bindcurse.gui.window",
        "bindcurse.gui.theme",
        "bindcurse.gui.helpers",
        "bindcurse.services.tray.icons",
    ]
    for mod in forbidden:
        assert mod not in sys.modules, f"Módulo {mod!r} no debería cargarse al importar el demonio"

    for cls in (UserSettings, DeviceInfo, TrayState, TrayCallbacks):
        assert "__slots__" in cls.__dict__, f"{cls.__name__} debe definir __slots__"

    print("[✓] Lazy imports aislados y dataclasses con slots verificados.\n")


def test_scale_pcm_s16le() -> None:
    print("=" * 60)
    print(" TEST: Escalado PCM s16le con audioop (C)")
    print("=" * 60)

    assert _scale_pcm_s16le(b"", 1.5) == b""
    assert _scale_pcm_s16le(b"\x01", 1.5) == b""

    raw = struct.pack("<4h", 10000, -10000, 30000, -30000)

    # Ganancia 2x con clipping a [-32768, 32767]
    scaled_2x = struct.unpack("<4h", _scale_pcm_s16le(raw, 2.0))
    assert scaled_2x == (20000, -20000, 32767, -32768), f"Resultado inesperado: {scaled_2x}"

    # Ganancia 0.5x
    scaled_half = struct.unpack("<4h", _scale_pcm_s16le(raw, 0.5))
    assert scaled_half == (5000, -5000, 15000, -15000), f"Resultado inesperado: {scaled_half}"

    # Ganancia 0.0
    scaled_zero = struct.unpack("<4h", _scale_pcm_s16le(raw, 0.0))
    assert scaled_zero == (0, 0, 0, 0), f"Resultado inesperado: {scaled_zero}"

    # Longitud impar (1 byte extra truncado limpiamente)
    scaled_odd = struct.unpack("<4h", _scale_pcm_s16le(raw + b"\xff", 2.0))
    assert scaled_odd == (20000, -20000, 32767, -32768)

    print("[✓] Escalado PCM y saturación en C validados.\n")


def test_udp_receiver_metering_and_blocking() -> None:
    print("=" * 60)
    print(" TEST: Medición VU (RMS/Peak) y bloqueo en UDPAudioReceiver")
    print("=" * 60)

    received: list[bytes] = []
    port = 5998
    rx = UDPAudioReceiver(port=port, on_audio_chunk=lambda pcm, _addr: received.append(pcm))
    rx.start()
    try:
        pcm = struct.pack("<8h", *([16384, -16384] * 4))
        pkt = AUDIO_MAGIC + struct.pack("<I", 0) + pcm

        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.sendto(b"BINDCURSE_HELLO|1|48000|16|1|UnitTestPhone", ("127.0.0.1", port))
            time.sleep(0.05)
            s.sendto(pkt, ("127.0.0.1", port))
            time.sleep(0.08)

            assert len(received) == 1, f"Se esperaba 1 chunk recibido, hay {len(received)}"
            assert abs(rx.current_peak - 0.5) < 1e-3, f"Peak esperado ~0.5, obtenido {rx.current_peak}"
            assert abs(rx.current_rms - 0.5) < 1e-3, f"RMS esperado ~0.5, obtenido {rx.current_rms}"

            # Bloquear IP y comprobar que no reenvía audio ni incrementa paquetes
            blocked = rx.toggle_block_ip("127.0.0.1")
            assert blocked is True
            s.sendto(AUDIO_MAGIC + struct.pack("<I", 1) + pcm, ("127.0.0.1", port))
            time.sleep(0.08)
            assert len(received) == 1, "No debe reenviar audio de una IP bloqueada"
    finally:
        rx.stop()

    print("[✓] Medición VU con audioop y bloqueo de IP validados.\n")


if __name__ == "__main__":
    test_lazy_imports_and_slots()
    test_scale_pcm_s16le()
    test_udp_receiver_metering_and_blocking()
