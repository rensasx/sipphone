//! Theme palette and reusable Iced widget styles (`buttons`, `controls`); `sky` holds the
//! colours of that accent.

mod buttons;
mod controls;
mod sky;

use iced::{Color, Theme};

use app_core::{AccentColor, QualityLevel, SurfaceOpacity};

use crate::ui::anim;

pub use buttons::{
    action_tile_style, disabled_text, keypad_button_style_animated, nav_button_style,
    segmented_tab_style, solid_button_style, subtle_icon_button_style,
};
pub use controls::{
    card_style, input_style, menu_style, meter_style, pick_list_style, pill_badge_style,
    popover_style, slider_style, status_dot, thin_scrollable, with_tooltip,
};
pub use sky::SUN;

pub fn accent_color(accent: AccentColor) -> Color {
    match accent {
        AccentColor::Azure => Color::from_rgb8(0x0A, 0x84, 0xFF),
        AccentColor::Violet => Color::from_rgb8(0x9E, 0x67, 0xFF),
        AccentColor::Emerald => Color::from_rgb8(0x30, 0xD1, 0x58),
        AccentColor::Amber => Color::from_rgb8(0xFF, 0x9F, 0x0A),
        AccentColor::Coral => Color::from_rgb8(0xFF, 0x45, 0x3A),
        AccentColor::Sky => sky::BLUE,
    }
}

/// Dark enough for white text on them and for themselves on white.
const DEEP_GREEN: Color = Color::from_rgb8(0x15, 0x80, 0x3D);
const DEEP_AMBER: Color = Color::from_rgb8(0xB4, 0x53, 0x09);
const DEEP_RED: Color = Color::from_rgb8(0xB9, 0x1C, 0x1C);

/// Written on a light fill, where white cannot be read.
const INK: Color = Color::from_rgb8(0x1C, 0x1C, 0x1E);
/// Contrast (WCAG) below which a colour cannot be read, and the one it is then given.
const LEAST_CONTRAST: f32 = 3.0;
const GOOD_CONTRAST: f32 = 4.5;
/// How finely `accent_text` looks for that colour.
const SHADE_STEPS: u8 = 20;

/// WCAG contrast ratio of two opaque colours.
fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.relative_luminance(), b.relative_luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// White, or dark on a fill too light for it.
pub fn ink_on(fill: Color) -> Color {
    if contrast(fill, Color::WHITE) >= LEAST_CONTRAST {
        Color::WHITE
    } else {
        INK
    }
}

/// `top` as it looks over the opaque `below`.
fn over(top: Color, below: Color) -> Color {
    anim::lerp_color(below, Color { a: 1.0, ..top }, top.a)
}

/// The accent as text: itself where it can be read on a card, or a darker or lighter shade, which
/// can be read on a chosen row of a see-through window too, whatever is behind that window.
fn accent_text(accent: Color, accent_soft: Color, card: Color, window: Color) -> Color {
    if contrast(accent, card) >= LEAST_CONTRAST {
        return accent;
    }
    let end = if card.relative_luminance() > 0.5 {
        Color::BLACK
    } else {
        Color::WHITE
    };
    let chosen_row = over(accent_soft, over(window, end));
    (1..=SHADE_STEPS)
        .map(|step| anim::lerp_color(accent, end, f32::from(step) / f32::from(SHADE_STEPS)))
        .find(|shade| {
            contrast(*shade, card) >= GOOD_CONTRAST
                && contrast(*shade, chosen_row) >= LEAST_CONTRAST
        })
        .unwrap_or(end)
}

/// How opaque the window, the cards and what lies over them are.
#[derive(Clone, Copy)]
struct Opacity {
    window: f32,
    card: f32,
    elevated: f32,
}

impl Opacity {
    fn new(dark: bool, opacity: SurfaceOpacity) -> Self {
        let (window, card, elevated) = match (dark, opacity) {
            (true, SurfaceOpacity::Frosted) => (0.76, 0.64, 0.84),
            (true, SurfaceOpacity::Balanced) => (0.90, 0.80, 0.92),
            (true, SurfaceOpacity::Solid) => (1.00, 0.96, 0.99),
            (false, SurfaceOpacity::Frosted) => (0.80, 0.72, 0.90),
            (false, SurfaceOpacity::Balanced) => (0.92, 0.86, 0.97),
            (false, SurfaceOpacity::Solid) => (1.00, 0.98, 1.00),
        };
        Self {
            window,
            card,
            elevated,
        }
    }
}

/// Design tokens of a theme on its light or dark side.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub window_bg: Color,
    pub card_bg: Color,
    pub card_elevated_bg: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    /// Fills, borders and marks; what is written in this colour takes `accent_text`.
    pub accent: Color,
    pub accent_text: Color,
    /// What is written on a fill of the accent colour.
    pub on_accent: Color,
    pub accent_soft: Color,
    /// The fill of a button that starts a call, and what is written on it.
    pub dial: Color,
    pub on_dial: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    /// The three above as text: readable on a card in both themes.
    pub success_text: Color,
    pub warning_text: Color,
    pub danger_text: Color,
    pub track_bg: Color,
    pub shadow_color: Color,
}

impl Palette {
    pub fn from_config(dark: bool, accent: AccentColor, opacity: SurfaceOpacity) -> Self {
        let opacity = Opacity::new(dark, opacity);
        match accent {
            AccentColor::Sky => sky::palette(dark, opacity),
            _ => Self::glass(dark, accent_color(accent), opacity),
        }
    }

    fn glass(dark: bool, accent: Color, opacity: Opacity) -> Self {
        let accent_soft = accent.scale_alpha(0.18);
        let on_accent = ink_on(accent);

        if dark {
            let window_bg = Color::from_rgba8(0x10, 0x12, 0x18, opacity.window);
            Self {
                window_bg,
                card_bg: Color::from_rgba8(0x1F, 0x23, 0x2E, opacity.card),
                card_elevated_bg: Color::from_rgba8(0x2A, 0x2F, 0x3D, opacity.elevated),
                border_subtle: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.08),
                border_strong: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.18),
                text_primary: Color::from_rgb8(0xF5, 0xF6, 0xFA),
                text_secondary: Color::from_rgb8(0xB4, 0xBA, 0xC8),
                text_muted: Color::from_rgb8(0x7A, 0x82, 0x94),
                accent,
                accent_text: accent_text(
                    accent,
                    accent_soft,
                    Color::from_rgb8(0x1F, 0x23, 0x2E),
                    window_bg,
                ),
                on_accent,
                accent_soft,
                dial: Color::from_rgb8(0x30, 0xD1, 0x58),
                on_dial: Color::WHITE,
                success: Color::from_rgb8(0x30, 0xD1, 0x58),
                warning: Color::from_rgb8(0xFF, 0x9F, 0x0A),
                danger: Color::from_rgb8(0xFF, 0x45, 0x3A),
                success_text: Color::from_rgb8(0x30, 0xD1, 0x58),
                warning_text: Color::from_rgb8(0xFF, 0x9F, 0x0A),
                danger_text: Color::from_rgb8(0xFF, 0x6B, 0x62),
                track_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.08),
                shadow_color: Color::from_rgba8(0x00, 0x00, 0x00, 0.38),
            }
        } else {
            let window_bg = Color::from_rgba8(0xF2, 0xF4, 0xF8, opacity.window);
            Self {
                window_bg,
                card_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, opacity.card),
                card_elevated_bg: Color::from_rgba8(0xFF, 0xFF, 0xFF, opacity.elevated),
                border_subtle: Color::from_rgba8(0x00, 0x00, 0x00, 0.07),
                border_strong: Color::from_rgba8(0x00, 0x00, 0x00, 0.14),
                text_primary: Color::from_rgb8(0x16, 0x18, 0x1D),
                text_secondary: Color::from_rgb8(0x4E, 0x55, 0x65),
                text_muted: Color::from_rgb8(0x88, 0x90, 0xA0),
                accent,
                accent_text: accent_text(accent, accent_soft, Color::WHITE, window_bg),
                on_accent,
                accent_soft,
                dial: Color::from_rgb8(0x28, 0xCD, 0x41),
                on_dial: Color::WHITE,
                success: Color::from_rgb8(0x28, 0xCD, 0x41),
                warning: Color::from_rgb8(0xFF, 0x95, 0x00),
                danger: Color::from_rgb8(0xFF, 0x3B, 0x30),
                success_text: DEEP_GREEN,
                warning_text: DEEP_AMBER,
                danger_text: DEEP_RED,
                track_bg: Color::from_rgba8(0x00, 0x00, 0x00, 0.07),
                shadow_color: Color::from_rgba8(0x10, 0x18, 0x28, 0.09),
            }
        }
    }
}

/// The colour of a measured quality level, for text and small marks.
pub fn quality_color(p: Palette, level: QualityLevel) -> Color {
    match level {
        QualityLevel::Good => p.success_text,
        QualityLevel::Fair => p.warning_text,
        QualityLevel::Poor => p.danger_text,
    }
}

/// The fill of a badge about a quality level; its text is white in both themes.
pub fn quality_fill(level: QualityLevel) -> Color {
    match level {
        QualityLevel::Good => DEEP_GREEN,
        QualityLevel::Fair => DEEP_AMBER,
        QualityLevel::Poor => DEEP_RED,
    }
}

pub fn iced_theme(dark: bool) -> Theme {
    if dark { Theme::Dark } else { Theme::Light }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(accent: AccentColor, dark: bool) -> Palette {
        Palette::from_config(dark, accent, SurfaceOpacity::Solid)
    }

    fn opaque(color: Color) -> Color {
        Color { a: 1.0, ..color }
    }

    #[test]
    fn quality_colours_are_readable_in_both_themes() {
        const READABLE: f32 = 4.5;
        for level in [QualityLevel::Good, QualityLevel::Fair, QualityLevel::Poor] {
            assert!(contrast(quality_fill(level), Color::WHITE) >= READABLE);
            for accent in AccentColor::ALL {
                for dark in [false, true] {
                    let p = solid(accent, dark);
                    let ratio = contrast(quality_color(p, level), opaque(p.card_bg));
                    assert!(
                        ratio >= READABLE,
                        "{level:?}, {accent:?}, dark {dark}: {ratio}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_accent_can_be_read_by_day_and_by_night() {
        for accent in AccentColor::ALL {
            for dark in [false, true] {
                let p = solid(accent, dark);
                for (name, color, background) in [
                    ("primary", p.text_primary, p.card_bg),
                    ("secondary", p.text_secondary, p.card_bg),
                    ("muted", p.text_muted, p.card_bg),
                    ("accent", p.accent_text, p.card_bg),
                    ("success", p.success_text, p.card_bg),
                    ("warning", p.warning_text, p.card_bg),
                    ("danger", p.danger_text, p.card_bg),
                    ("on accent", p.on_accent, p.accent),
                    ("on warning", ink_on(p.warning), p.warning),
                ] {
                    let ratio = contrast(color, opaque(background));
                    assert!(
                        ratio >= LEAST_CONTRAST,
                        "{name}, {accent:?}, dark {dark}: {ratio}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_accent_that_can_be_read_is_left_as_it_is() {
        let blue = solid(AccentColor::Azure, false);
        assert_eq!(blue.accent_text, blue.accent);
        assert_eq!(blue.on_accent, Color::WHITE);
        let orange = solid(AccentColor::Amber, false);
        assert_ne!(orange.accent_text, orange.accent);
        assert_ne!(orange.on_accent, Color::WHITE);
    }

    #[test]
    fn the_call_button_of_the_sky_can_be_read() {
        for dark in [false, true] {
            let p = solid(AccentColor::Sky, dark);
            assert!(contrast(p.on_dial, p.dial) >= GOOD_CONTRAST);
        }
    }

    #[test]
    fn an_accent_can_be_read_on_a_chosen_row_of_a_see_through_window() {
        for accent in [AccentColor::Emerald, AccentColor::Amber] {
            let p = Palette::from_config(false, accent, SurfaceOpacity::Frosted);
            let row = over(p.accent_soft, over(p.window_bg, Color::BLACK));
            assert!(contrast(p.accent_text, row) >= LEAST_CONTRAST, "{accent:?}");
        }
    }
}
