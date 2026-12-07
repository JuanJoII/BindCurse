from __future__ import annotations

from typing import Any

__all__ = [
    "VirtualMicApp",
    "find_system_font",
    "format_bytes",
    "setup_theme_and_fonts",
    "create_danger_button_theme",
]

_LAZY_EXPORTS: dict[str, tuple[str, str]] = {
    "VirtualMicApp": ("bindcurse.gui.app", "VirtualMicApp"),
    "find_system_font": ("bindcurse.gui.helpers", "find_system_font"),
    "format_bytes": ("bindcurse.gui.helpers", "format_bytes"),
    "setup_theme_and_fonts": ("bindcurse.gui.theme", "setup_theme_and_fonts"),
    "create_danger_button_theme": ("bindcurse.gui.theme", "create_danger_button_theme"),
}


def __getattr__(name: str) -> Any:
    target = _LAZY_EXPORTS.get(name)
    if target is not None:
        from importlib import import_module

        mod = import_module(target[0])
        value = getattr(mod, target[1])
        globals()[name] = value
        return value
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
