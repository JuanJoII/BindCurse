//! Official BindCurse color palette & GPUI-Kit theme tokens.
//!
//! Brand colors:
//! - Principal: `#29c1cc`
//! - Acentos:   `#f2cb30`
//! - Luz:       `#a9cdcf`
//! - Sombras:   `#0f484d`

use std::borrow::Cow;

use gpui_kit::component::theme::{Colorize as _, Theme};
use gpui_kit::{App, Hsla, Pixels, px, rgb};

pub const FONT_DISPLAY: &str = "Squada One";
pub const FONT_BODY: &str = "Victor Mono";

/// Strict typographic hierarchy calibrated for `Squada One` (condensed display)
/// paired with `Victor Mono` (tall monospace) so titles and subtitles are
/// always visibly larger than body text and metadata.
pub const SIZE_APP_TITLE: Pixels = px(30.0);
pub const SIZE_HERO: Pixels = px(26.0);
pub const SIZE_SECTION_TITLE: Pixels = px(20.0);
pub const SIZE_SUBTITLE: Pixels = px(15.5);
pub const SIZE_BODY: Pixels = px(12.5);
pub const SIZE_CAPTION: Pixels = px(11.0);

const SQUADA_ONE_TTF: &[u8] = include_bytes!("../../Assets/Fonts/SquadaOne-Regular.ttf");
const VICTOR_MONO_TTF: &[u8] = include_bytes!("../../Assets/Fonts/VictorMono-Regular.ttf");

/// Registers the bundled BindCurse fonts (`Squada One` for titles/subtitles and
/// `Victor Mono` for body text) into GPUI's text system from embedded bytes.
pub fn register_fonts(cx: &mut App) {
    let _ = cx.text_system().add_fonts(vec![
        Cow::Borrowed(SQUADA_ONE_TTF),
        Cow::Borrowed(VICTOR_MONO_TTF),
    ]);
}

pub const PRIMARY_HEX: u32 = 0x29c1cc;
pub const ACCENT_HEX: u32 = 0xf2cb30;
pub const LIGHT_HEX: u32 = 0xa9cdcf;
pub const SHADOW_HEX: u32 = 0x0f484d;

/// Deep obsidian-teal backdrop harmonized with `SHADOW_HEX` (`#0f484d`).
pub const BACKDROP_HEX: u32 = 0x06191b;
/// Translucent card surface derived from `SHADOW_HEX` (`#0f484d`).
pub const SURFACE_HEX: u32 = 0x092427;
/// High-contrast body ink tinted with `LIGHT_HEX` (`#a9cdcf`).
pub const INK_HEX: u32 = 0xeaf5f6;

#[inline]
pub const fn hex_to_srgb_f32(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
    ]
}

/// OKLab color ramp for the reactive background shader (`FIELD`):
/// Shadow (`#0f484d`) -> Principal (`#29c1cc`) -> Light (`#a9cdcf`) -> Accent (`#f2cb30`).
pub const FIELD_RAMP_SRGB: [[f32; 3]; 4] = [
    hex_to_srgb_f32(SHADOW_HEX),
    hex_to_srgb_f32(PRIMARY_HEX),
    hex_to_srgb_f32(LIGHT_HEX),
    hex_to_srgb_f32(ACCENT_HEX),
];

pub const FIELD_BACKDROP_SRGB: [f32; 3] = hex_to_srgb_f32(BACKDROP_HEX);

#[inline]
pub fn hsla_from_hex(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Applies the official BindCurse brand palette to GPUI-Kit's global dark theme
/// via `Theme::update`, keeping `colors`, `tokens`, and Base projections in sync.
pub fn apply_bindcurse_theme(cx: &mut App) {
    let primary = hsla_from_hex(PRIMARY_HEX);
    let accent = hsla_from_hex(ACCENT_HEX);
    let light = hsla_from_hex(LIGHT_HEX);
    let shadow = hsla_from_hex(SHADOW_HEX);
    let backdrop = hsla_from_hex(BACKDROP_HEX);
    let surface = hsla_from_hex(SURFACE_HEX);
    let ink = hsla_from_hex(INK_HEX);

    let primary_hover = primary.lighten(0.08);
    let primary_active = primary.darken(0.08);
    let shadow_hover = shadow.lighten(0.12);
    let shadow_active = shadow.darken(0.12);
    let border = light.opacity(0.22);

    Theme::update(cx, |theme| {
        theme.font_family = FONT_BODY.into();
        theme.mono_font_family = FONT_BODY.into();
        theme.font_size = SIZE_BODY;

        let c = &mut theme.colors;

        // Core surfaces & typography
        c.background = backdrop;
        c.foreground = ink;
        c.group_box = surface;
        c.group_box_foreground = ink;
        c.popover = surface;
        c.popover_foreground = ink;
        c.muted = shadow.darken(0.25);
        c.muted_foreground = light;
        c.border = border;
        c.input = light.opacity(0.28);
        c.ring = primary;
        c.caret = primary;
        c.selection = primary.opacity(0.28);

        // Primary interactive controls (checkboxes, sliders, VU progress, primary buttons)
        c.primary = primary;
        c.primary_hover = primary_hover;
        c.primary_active = primary_active;
        c.primary_foreground = backdrop;
        c.button_primary = primary;
        c.button_primary_hover = primary_hover;
        c.button_primary_active = primary_active;
        c.button_primary_foreground = backdrop;

        c.progress_bar = primary;
        c.slider_bar = primary;
        c.slider_thumb = light;
        c.switch = shadow;
        c.switch_thumb = light;

        // Secondary & default buttons (shadow-teal with misty light ink)
        c.secondary = shadow.darken(0.15);
        c.secondary_hover = shadow_hover;
        c.secondary_active = shadow_active;
        c.secondary_foreground = ink;
        c.button = shadow.darken(0.18);
        c.button_hover = shadow_hover;
        c.button_active = shadow_active;
        c.button_foreground = ink;
        c.button_secondary = shadow.darken(0.18);
        c.button_secondary_hover = shadow_hover;
        c.button_secondary_active = shadow_active;
        c.button_secondary_foreground = ink;

        // Lists, dropdowns & table surfaces
        c.list = surface;
        c.list_head = shadow.darken(0.18);
        c.list_even = shadow.opacity(0.18);
        c.list_hover = shadow.opacity(0.55);
        c.list_active = primary.opacity(0.22);
        c.list_active_border = primary;
        c.list_highlight_foreground = accent;
        c.accent = shadow.opacity(0.65);
        c.accent_foreground = ink;

        // Scrollbars
        c.scrollbar = backdrop.opacity(0.35);
        c.scrollbar_thumb = light.opacity(0.35);
        c.scrollbar_thumb_hover = primary.opacity(0.75);

        // Semantic brand mappings
        c.warning = accent;
        c.warning_hover = accent.lighten(0.08);
        c.warning_active = accent.darken(0.08);
        c.warning_foreground = backdrop;
        c.info = primary;
        c.info_hover = primary_hover;
        c.info_active = primary_active;
        c.info_foreground = backdrop;
        c.link = primary;
        c.link_hover = light;
        c.link_active = accent;
        c.cyan = primary;
        c.cyan_light = light;
        c.yellow = accent;
    });
}
