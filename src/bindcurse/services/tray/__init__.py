from __future__ import annotations

from typing import Any

from bindcurse.core import get_orchestrator
from bindcurse.services.tray.base import TrayCallbacks, TrayIcon, TrayState


def create_tray(callbacks: TrayCallbacks) -> TrayIcon:
    return get_orchestrator().create_tray(callbacks)


def __getattr__(name: str) -> Any:
    if name in ("render_argb32_icon", "render_icon", "to_argb32_bytes"):
        from bindcurse.services.tray import icons

        value = getattr(icons, name)
        globals()[name] = value
        return value
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


__all__ = [
    "TrayCallbacks",
    "TrayIcon",
    "TrayState",
    "create_tray",
    "render_argb32_icon",
    "render_icon",
    "to_argb32_bytes",
]
