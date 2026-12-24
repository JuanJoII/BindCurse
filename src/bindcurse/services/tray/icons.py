"""SVG-backed tray icon loader and rasterizer."""

from __future__ import annotations

from functools import lru_cache
from io import BytesIO
import os
from pathlib import Path
import sys
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from PIL import Image

# Logical tray icon states -> 512x512 SVG assets inside Assets/StateIcons
STATE_SVG_FILES: dict[str, str] = {
    "idle": "BindCurse_no_devices.svg",
    "streaming": "BindCurse_casting.svg",
    "muted": "BindCurse_casting_muted.svg",
    "monitoring": "BindCurse_monitoring.svg",
    "error": "BindCurse_error.svg",
}


def resolve_state_icons_dir() -> Path:
    """Locates Assets/StateIcons across env override, packaged builds, and repo checkout."""
    override = os.environ.get("BINDCURSE_ICONS_DIR", "").strip()
    candidates: list[Path] = []
    if override:
        candidates.append(Path(override))

    exe_dir = Path(sys.executable).resolve().parent
    repo_root = Path(__file__).resolve().parents[4]
    candidates.extend(
        [
            exe_dir / "Assets" / "StateIcons",
            repo_root / "Assets" / "StateIcons",
            Path.cwd() / "Assets" / "StateIcons",
        ]
    )
    for candidate in candidates:
        if candidate.is_dir():
            return candidate
    searched = ", ".join(str(p) for p in candidates)
    raise FileNotFoundError(f"StateIcons directory not found. Searched: {searched}")


def resolve_icon_path(state: str) -> Path:
    """Resolves the SVG file path for a logical tray icon state."""
    filename = STATE_SVG_FILES.get(state)
    if filename is None:
        expected = ", ".join(sorted(STATE_SVG_FILES))
        raise ValueError(
            f"Unknown tray icon state {state!r}. Expected one of: {expected}"
        )
    path = resolve_state_icons_dir() / filename
    if not path.is_file():
        raise FileNotFoundError(f"Tray icon SVG not found for state {state!r}: {path}")
    return path


@lru_cache(maxsize=32)
def _rasterize_svg_png(state: str, size: int) -> bytes:
    """Rasterizes a 512x512 state SVG directly to PNG bytes at the target square size."""
    import resvg_py

    svg_path = resolve_icon_path(state)
    return resvg_py.svg_to_bytes(
        svg_path=str(svg_path),
        width=size,
        height=size,
        skip_system_fonts=True,
    )


@lru_cache(maxsize=32)
def render_icon(
    state: str = "idle", size: int = 64, monitor: bool = False
) -> Image.Image:
    """Loads the SVG for the given state as a square RGBA PIL Image (required by pystray)."""
    from PIL import Image

    effective_state = "monitoring" if (monitor and state == "streaming") else state
    png_bytes = _rasterize_svg_png(effective_state, size)
    with Image.open(BytesIO(png_bytes)) as img:
        return img.convert("RGBA")


def to_argb32_bytes(img: Image.Image) -> bytes:
    """Converts RGBA to ARGB32 network byte order, as required by StatusNotifierItem IconPixmap."""
    from PIL import Image

    r, g, b, a = img.convert("RGBA").split()
    merged = Image.merge("RGBA", (a, r, g, b))
    raw = merged.tobytes()
    merged.close()
    return raw


@lru_cache(maxsize=32)
def render_argb32_icon(
    state: str = "idle", size: int = 48, monitor: bool = False
) -> bytes:
    """Renders and caches the final ARGB32 bytes directly."""
    img = render_icon(state, size, monitor)
    return to_argb32_bytes(img)
