#!/usr/bin/env python3
"""
Tests de validación de iconos SVG de bandeja y restricción de monitoreo:
1. Resolución de Assets/StateIcons y rasterización exacta 24/48/64px (RGBA + ARGB32) sin fallbacks.
2. Prioridad de estados en TrayState (error > muted > monitoring solo con dispositivo activo > streaming > idle).
3. Bloqueo completo de monitoreo en VirtualMicApp cuando no hay dispositivos transmitiendo.
"""

from __future__ import annotations

import os
import socket
import struct
import tempfile
import time
from unittest.mock import patch

from bindcurse.core.config import AUDIO_MAGIC, UserSettings
from bindcurse.gui.app import VirtualMicApp
from bindcurse.services.tray.base import TrayState
from bindcurse.services.tray.icons import (
    STATE_SVG_FILES,
    render_argb32_icon,
    render_icon,
    resolve_icon_path,
    resolve_state_icons_dir,
)


def test_svg_assets_and_rendering() -> None:
    print("=" * 60)
    print(" TEST: Carga y rasterización SVG de iconos de bandeja")
    print("=" * 60)

    icons_dir = resolve_state_icons_dir()
    assert icons_dir.is_dir(), f"Directorio StateIcons no encontrado: {icons_dir}"

    expected_states = {"idle", "streaming", "muted", "monitoring", "error"}
    assert set(STATE_SVG_FILES) == expected_states

    for state in sorted(expected_states):
        svg_path = resolve_icon_path(state)
        assert svg_path.is_file(), f"Falta SVG para {state}: {svg_path}"
        for size in (24, 48, 64):
            img = render_icon(state, size)
            assert img.size == (size, size), f"{state}@{size}: tamaño inesperado {img.size}"
            assert img.mode == "RGBA", f"{state}@{size}: modo inesperado {img.mode}"
            assert img.getbbox() is not None, f"{state}@{size}: imagen completamente transparente"

            argb = render_argb32_icon(state, size)
            assert len(argb) == size * size * 4
            assert any(argb), f"{state}@{size}: buffer ARGB32 vacío"

    # Compatibilidad: render_icon("streaming", 64, monitor=True) coincide con "monitoring"
    mon_direct = render_icon("monitoring", 64)
    mon_via_flag = render_icon("streaming", 64, monitor=True)
    stream_only = render_icon("streaming", 64, monitor=False)
    assert mon_direct.tobytes() == mon_via_flag.tobytes()
    assert mon_direct.tobytes() != stream_only.tobytes()

    # Sin fallbacks silenciosos ante estados desconocidos o directorio faltante
    try:
        resolve_icon_path("nonexistent_state")
        raise AssertionError("Debió lanzar ValueError para estado desconocido")
    except ValueError:
        pass

    prev_override = os.environ.get("BINDCURSE_ICONS_DIR")
    try:
        with tempfile.TemporaryDirectory() as empty_dir:
            os.environ["BINDCURSE_ICONS_DIR"] = empty_dir
            try:
                resolve_icon_path("idle")
                raise AssertionError("Debió lanzar FileNotFoundError si falta el SVG")
            except FileNotFoundError:
                pass
    finally:
        if prev_override is None:
            os.environ.pop("BINDCURSE_ICONS_DIR", None)
        else:
            os.environ["BINDCURSE_ICONS_DIR"] = prev_override

    print("[✓] Los 5 SVGs rasterizan con dimensiones exactas, alfa válido y sin fallbacks.\n")


def test_tray_state_priority() -> None:
    print("=" * 60)
    print(" TEST: Prioridad de estados en TrayState")
    print("=" * 60)

    def _state(
        *,
        mic_ready: bool = True,
        muted: bool = False,
        monitor: bool = False,
        active_devices: int = 0,
    ) -> TrayState:
        return TrayState(
            mic_ready=mic_ready,
            muted=muted,
            monitor=monitor,
            active_devices=active_devices,
            ip="127.0.0.1",
            port=5005,
        )

    assert _state(mic_ready=False, muted=True, monitor=True, active_devices=2).icon_state == "error"
    assert _state(mic_ready=True, muted=True, monitor=True, active_devices=1).icon_state == "muted"
    assert _state(mic_ready=True, muted=True, monitor=False, active_devices=0).icon_state == "muted"
    assert _state(mic_ready=True, muted=False, monitor=True, active_devices=1).icon_state == "monitoring"
    assert "Monitor ON" in _state(mic_ready=True, muted=False, monitor=True, active_devices=1).tooltip

    # Sin dispositivos activos, monitoring NO se muestra aunque monitor=True
    idle_mon = _state(mic_ready=True, muted=False, monitor=True, active_devices=0)
    assert idle_mon.icon_state == "idle"
    assert "Monitor ON" not in idle_mon.tooltip

    assert _state(mic_ready=True, muted=False, monitor=False, active_devices=1).icon_state == "streaming"
    assert _state(mic_ready=True, muted=False, monitor=False, active_devices=0).icon_state == "idle"

    print("[✓] Prioridad error > muted > monitoring (con activo) > streaming > idle validada.\n")


def test_daemon_monitor_gating() -> None:
    print("=" * 60)
    print(" TEST: Bloqueo de monitoreo sin dispositivos activos en VirtualMicApp")
    print("=" * 60)

    port = 5993
    app = VirtualMicApp(udp_port=port)
    app.audio.virtual_mic_ready = True
    app.audio.mic_muted = False

    def _stub_set_monitor(enabled: bool) -> None:
        app.audio.monitor_enabled = bool(enabled)

    app.audio.set_monitor_enabled = _stub_set_monitor  # type: ignore[method-assign]
    app.receiver.start()
    try:
        # Evitar modificar config.json real del usuario durante el test
        with patch.object(UserSettings, "save", lambda *_args, **_kwargs: None):
            # 1. Sin dispositivos activos: el monitoreo permanece bloqueado
            assert app.get_tray_state().icon_state == "idle"
            resp = app._handle_ipc_command("SET_MONITOR|1")
            assert resp["monitor_enabled"] is False
            resp = app._handle_ipc_command("TOGGLE_MONITOR")
            assert resp["monitor_enabled"] is False
            assert app.get_tray_state().icon_state == "idle"

            # 2. Al conectar y transmitir desde un dispositivo: permite activar monitoreo
            pcm = struct.pack("<8h", *([8192, -8192] * 4))
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
                sock.sendto(b"BINDCURSE_HELLO|1|48000|16|1|TrayTestPhone", ("127.0.0.1", port))
                time.sleep(0.05)
                sock.sendto(AUDIO_MAGIC + struct.pack("<I", 0) + pcm, ("127.0.0.1", port))
                time.sleep(0.05)

                assert app.get_tray_state().icon_state == "streaming"
                status = app._handle_ipc_command("STATUS")
                assert status["active_devices"] == 1

                resp = app._handle_ipc_command("SET_MONITOR|1")
                assert resp["monitor_enabled"] is True
                assert app.get_tray_state().icon_state == "monitoring"

                # 3. Al desconectar el dispositivo: monitoreo se apaga automáticamente
                sock.sendto(b"BINDCURSE_BYE", ("127.0.0.1", port))
                time.sleep(0.08)

                assert app.audio.monitor_enabled is False
                assert app.get_tray_state().icon_state == "idle"
                status_after = app._handle_ipc_command("STATUS")
                assert status_after["active_devices"] == 0
                assert status_after["monitor_enabled"] is False
    finally:
        app.receiver.stop()
        app.audio.shutdown()

    print("[✓] Bloqueo y auto-desactivación de monitoreo validados.\n")


if __name__ == "__main__":
    test_svg_assets_and_rendering()
    test_tray_state_priority()
    test_daemon_monitor_gating()
