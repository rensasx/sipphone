//! Button, keypad, action tile, and segmented tab styles.

use iced::widget::button;
use iced::{Border, Color, Shadow, Theme, Vector};

use super::Palette;
use crate::ui::anim;

/// Text and icon color shared by disabled buttons.
pub fn disabled_text(p: Palette) -> Color {
    Color {
        a: 0.42,
        ..p.text_muted
    }
}

pub fn nav_button_style(
    p: Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let disabled = matches!(status, button::Status::Disabled);
        let bg = if disabled {
            if active {
                p.track_bg.scale_alpha(0.5)
            } else {
                Color::TRANSPARENT
            }
        } else if active {
            p.accent_soft
        } else if matches!(status, button::Status::Hovered) {
            p.track_bg
        } else {
            Color::TRANSPARENT
        };

        let text_color = if disabled {
            disabled_text(p)
        } else if active {
            p.accent_text
        } else if matches!(status, button::Status::Hovered) {
            p.text_primary
        } else {
            p.text_secondary
        };

        button::Style {
            background: Some(bg.into()),
            text_color,
            border: Border {
                color: if disabled && active {
                    p.border_subtle.scale_alpha(0.35)
                } else if active {
                    Color {
                        a: 0.35,
                        ..p.accent
                    }
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn action_tile_style(
    p: Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            p.accent_soft
        } else if hovered {
            p.card_elevated_bg
        } else {
            p.track_bg
        };

        button::Style {
            background: Some(bg.into()),
            text_color: if active {
                p.accent_text
            } else {
                p.text_primary
            },
            border: Border {
                color: if active {
                    Color {
                        a: 0.55,
                        ..p.accent
                    }
                } else if hovered {
                    p.border_strong
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: 13.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn keypad_button_style_animated(
    p: Palette,
    flash: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let k = if pressed { 1.0 } else { flash };

        let rest_bg = if hovered {
            Color {
                a: 0.99,
                ..p.card_elevated_bg
            }
        } else {
            p.card_elevated_bg
        };
        let bg = anim::lerp_color(rest_bg, p.accent_soft, k);
        let border_col = anim::lerp_color(
            if hovered {
                p.border_strong
            } else {
                p.border_subtle
            },
            p.accent,
            k,
        );
        let text_col = anim::lerp_color(p.text_primary, p.accent_text, k);

        button::Style {
            background: Some(bg.into()),
            text_color: text_col,
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 14.0.into(),
            },
            shadow: Shadow {
                color: p.shadow_color,
                offset: Vector::new(0.0, 2.0),
                blur_radius: 6.0,
            },
            ..Default::default()
        }
    }
}

/// `ink` is what is written on the fill `base`.
pub fn solid_button_style(
    base: Color,
    ink: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let disabled = matches!(status, button::Status::Disabled);
        let bg = match status {
            button::Status::Hovered => Color { a: 0.88, ..base },
            button::Status::Pressed => Color { a: 0.75, ..base },
            button::Status::Disabled => Color { a: 0.28, ..base },
            _ => base,
        };

        button::Style {
            background: Some(bg.into()),
            text_color: if disabled { ink.scale_alpha(0.55) } else { ink },
            border: Border {
                radius: 13.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn subtle_icon_button_style(
    p: Palette,
    hover_color: Color,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                if hovered {
                    p.track_bg
                } else {
                    Color::TRANSPARENT
                }
                .into(),
            ),
            text_color: if hovered { hover_color } else { p.text_muted },
            border: Border {
                radius: 8.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn segmented_tab_style(
    p: Palette,
    active: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        let faint = Color {
            a: 0.45,
            ..p.card_elevated_bg
        };
        let bg = if active && !disabled {
            Some(p.card_elevated_bg.into())
        } else if active || hovered {
            Some(faint.into())
        } else {
            None
        };

        button::Style {
            background: bg,
            text_color: if disabled {
                disabled_text(p)
            } else if active {
                p.text_primary
            } else {
                p.text_secondary
            },
            border: Border {
                color: if active {
                    p.border_subtle
                } else {
                    Color::TRANSPARENT
                },
                width: 1.0,
                radius: 9.0.into(),
            },
            shadow: if active && !disabled {
                Shadow {
                    color: p.shadow_color,
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 6.0,
                }
            } else {
                Shadow::default()
            },
            ..Default::default()
        }
    }
}
