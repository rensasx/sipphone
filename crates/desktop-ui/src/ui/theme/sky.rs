//! The colours of the `Sky` accent: white cards on a light sky by day, navy by night, blue accents
//! and yellow for starting a call.

use iced::Color;

use super::{DEEP_AMBER, DEEP_GREEN, DEEP_RED, Opacity, Palette};

/// The swatch of this accent.
pub(super) const BLUE: Color = Color::from_rgb8(0x4D, 0xA3, 0xFF);
pub const SUN: Color = Color::from_rgb8(0xF5, 0xD3, 0x27);
/// Deeper than the sky, so that it can be read on white and white on it.
const DAY_ACCENT: Color = Color::from_rgb8(0x0F, 0x6F, 0xD0);
const NIGHT_ACCENT: Color = Color::from_rgb8(0x3D, 0x94, 0xF5);
const INK: Color = Color::from_rgb8(0x33, 0x33, 0x33);
const CYAN: Color = Color::from_rgb8(0x7D, 0xE3, 0xFB);

pub(super) fn palette(dark: bool, opacity: Opacity) -> Palette {
    if dark { night(opacity) } else { day(opacity) }
}

fn day(opacity: Opacity) -> Palette {
    Palette {
        window_bg: Color::from_rgba8(0xE3, 0xF3, 0xFF, opacity.window),
        card_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, opacity.card),
        card_elevated_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, opacity.elevated),
        border_subtle: Color::from_rgba8(0x4D, 0xA3, 0xFF, 0.22),
        border_strong: Color::from_rgba8(0x4D, 0xA3, 0xFF, 0.48),
        text_primary: INK,
        text_secondary: Color::from_rgb8(0x50, 0x60, 0x70),
        text_muted: Color::from_rgb8(0x6B, 0x7F, 0x96),
        accent: DAY_ACCENT,
        accent_text: DAY_ACCENT,
        on_accent: Color::WHITE,
        accent_soft: CYAN.scale_alpha(0.38),
        dial: SUN,
        on_dial: INK,
        success: Color::from_rgb8(0x28, 0xCD, 0x41),
        warning: Color::from_rgb8(0xFF, 0x95, 0x00),
        danger: Color::from_rgb8(0xFF, 0x3B, 0x30),
        success_text: DEEP_GREEN,
        warning_text: DEEP_AMBER,
        danger_text: DEEP_RED,
        track_bg: Color::from_rgba8(0x4D, 0xA3, 0xFF, 0.14),
        shadow_color: Color::from_rgba8(0x1B, 0x5E, 0xA8, 0.12),
    }
}

fn night(opacity: Opacity) -> Palette {
    Palette {
        window_bg: Color::from_rgba8(0x0A, 0x18, 0x2E, opacity.window),
        card_bg: Color::from_rgba8(0x11, 0x27, 0x47, opacity.card),
        card_elevated_bg: Color::from_rgba8(0x19, 0x35, 0x5D, opacity.elevated),
        border_subtle: Color::from_rgba8(0x7D, 0xC4, 0xFF, 0.14),
        border_strong: Color::from_rgba8(0x7D, 0xC4, 0xFF, 0.32),
        text_primary: Color::from_rgb8(0xF2, 0xF8, 0xFF),
        text_secondary: Color::from_rgb8(0xB5, 0xCC, 0xE6),
        text_muted: Color::from_rgb8(0x84, 0xA0, 0xC2),
        accent: NIGHT_ACCENT,
        accent_text: NIGHT_ACCENT,
        on_accent: Color::WHITE,
        accent_soft: CYAN.scale_alpha(0.16),
        dial: SUN,
        on_dial: INK,
        success: Color::from_rgb8(0x30, 0xD1, 0x58),
        warning: Color::from_rgb8(0xFF, 0x9F, 0x0A),
        danger: Color::from_rgb8(0xFF, 0x45, 0x3A),
        success_text: Color::from_rgb8(0x30, 0xD1, 0x58),
        warning_text: Color::from_rgb8(0xFF, 0x9F, 0x0A),
        danger_text: Color::from_rgb8(0xFF, 0x7A, 0x72),
        track_bg: Color::from_rgba8(0x7D, 0xC4, 0xFF, 0.12),
        shadow_color: Color::from_rgba8(0x00, 0x08, 0x18, 0.42),
    }
}
