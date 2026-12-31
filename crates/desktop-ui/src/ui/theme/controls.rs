//! Input, scrollable, pick-list, menu, popover, tooltip, and card styles.

use std::time::Duration;

use iced::overlay::menu;
use iced::widget::{
    Space, container, pick_list, progress_bar, scrollable, slider, text, text_input, tooltip,
};
use iced::{Border, Color, Element, Length, Shadow, Theme, Vector};

use super::Palette;

pub fn card_style(p: Palette) -> container::Style {
    container::Style {
        background: Some(p.card_bg.into()),
        border: Border {
            color: p.border_subtle,
            width: 1.0,
            radius: 18.0.into(),
        },
        shadow: Shadow {
            color: p.shadow_color,
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        ..Default::default()
    }
}

pub fn pill_badge_style(bg: Color, border_color: Color, text_color: Color) -> container::Style {
    container::Style {
        background: Some(bg.into()),
        text_color: Some(text_color),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

pub fn input_style(p: Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_theme, status| {
        let disabled = matches!(status, text_input::Status::Disabled);
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: if disabled {
                p.track_bg
            } else {
                p.card_elevated_bg
            }
            .into(),
            border: Border {
                color: if disabled {
                    p.border_subtle.scale_alpha(0.45)
                } else if focused {
                    p.accent
                } else {
                    p.border_subtle
                },
                width: if focused { 1.5 } else { 1.0 },
                radius: 11.0.into(),
            },
            icon: p.text_muted,
            placeholder: p.text_muted,
            value: if disabled {
                Color {
                    a: 0.45,
                    ..p.text_muted
                }
            } else {
                p.text_primary
            },
            selection: p.accent_soft,
        }
    }
}

pub fn slider_style(p: Palette) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_theme, status| slider::Style {
        rail: slider::Rail {
            backgrounds: (p.accent.into(), p.track_bg.into()),
            width: 4.0,
            border: Border {
                radius: 2.0.into(),
                ..Default::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.0 },
            background: Color::WHITE.into(),
            border_width: 1.5,
            border_color: match status {
                slider::Status::Active => p.border_strong,
                slider::Status::Hovered | slider::Status::Dragged => p.accent,
            },
        },
    }
}

pub fn meter_style(p: Palette, color: Color) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_theme| progress_bar::Style {
        background: p.track_bg.into(),
        bar: color.into(),
        border: Border {
            radius: 2.0.into(),
            ..Default::default()
        },
    }
}

pub fn scrollable_style(p: Palette) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style {
    move |theme, status| {
        let mut style = scrollable::default(theme, status);
        let hovered = matches!(
            status,
            scrollable::Status::Hovered {
                is_vertical_scrollbar_hovered: true,
                ..
            } | scrollable::Status::Dragged {
                is_vertical_scrollbar_dragged: true,
                ..
            }
        );

        let scroller_color = if hovered {
            p.text_muted
        } else {
            p.border_strong
        };

        style.vertical_rail = scrollable::Rail {
            background: None,
            border: Border::default(),
            scroller: scrollable::Scroller {
                background: scroller_color.into(),
                border: Border {
                    radius: 999.0.into(),
                    ..Default::default()
                },
            },
        };
        style
    }
}

/// Wraps a widget with a compact high-contrast hover tooltip.
pub fn with_tooltip<'a, M: 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    tip: &'a str,
) -> Element<'a, M> {
    tooltip(
        content,
        container(text(tip).size(11).color(Color::WHITE))
            .padding([4, 8])
            .style(move |_| container::Style {
                background: Some(Color::from_rgba8(0x16, 0x18, 0x1E, 0.94).into()),
                border: Border {
                    color: p.border_strong,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Shadow {
                    color: p.shadow_color,
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 10.0,
                },
                ..Default::default()
            }),
        tooltip::Position::Bottom,
    )
    .delay(Duration::from_millis(650))
    .gap(6.0)
    .into()
}

pub fn pick_list_style(p: Palette) -> impl Fn(&Theme, pick_list::Status) -> pick_list::Style {
    move |_theme, status| {
        let active = matches!(
            status,
            pick_list::Status::Hovered | pick_list::Status::Opened { .. }
        );
        pick_list::Style {
            text_color: p.text_primary,
            placeholder_color: p.text_muted,
            handle_color: p.text_secondary,
            background: p.card_elevated_bg.into(),
            border: Border {
                color: if active { p.accent } else { p.border_subtle },
                width: 1.0,
                radius: 10.0.into(),
            },
        }
    }
}

pub fn menu_style(p: Palette) -> impl Fn(&Theme) -> menu::Style {
    move |_theme| menu::Style {
        background: p.card_elevated_bg.into(),
        border: Border {
            color: p.border_strong,
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: p.text_primary,
        selected_text_color: p.on_accent,
        selected_background: p.accent.into(),
        shadow: Shadow {
            color: p.shadow_color,
            offset: Vector::new(0.0, 8.0),
            blur_radius: 18.0,
        },
    }
}

/// Elevated floating popover/menu card style.
pub fn popover_style(p: Palette, radius: f32) -> container::Style {
    container::Style {
        background: Some(p.card_elevated_bg.into()),
        border: Border {
            color: p.border_strong,
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: p.shadow_color,
            offset: Vector::new(0.0, 10.0),
            blur_radius: 24.0,
        },
        ..Default::default()
    }
}

/// Circular status dot widget.
pub fn status_dot<'a, M: 'a>(size: f32, color: Color) -> Element<'a, M> {
    container(Space::new().width(size).height(size))
        .style(move |_| container::Style {
            background: Some(color.into()),
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// Thin vertical scrollable with a 4px macOS-style scrollbar. With `spacing` the content gets
/// narrower when the scrollbar appears; without it the content leaves room for the scrollbar.
pub fn thin_scrollable<'a, M: 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    height: Length,
    spacing: f32,
) -> Element<'a, M> {
    let mut scrollbar = scrollable::Scrollbar::new().width(4).scroller_width(4);
    if spacing > 0.0 {
        scrollbar = scrollbar.spacing(spacing);
    }
    scrollable(content)
        .height(height)
        .direction(scrollable::Direction::Vertical(scrollbar))
        .style(scrollable_style(p))
        .into()
}
