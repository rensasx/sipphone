//! Modern iOS/macOS-style pill toggle switch widget.

use iced::widget::{Space, button, container, row};
use iced::{Alignment, Border, Color, Element, Length};

use crate::screen::ScreenAction;
use crate::ui::keys;
use crate::ui::theme::Palette;

/// Switch dimensions: track width, track height, thumb diameter, inner padding.
#[derive(Clone, Copy)]
struct SwitchSize {
    width: f32,
    height: f32,
    thumb: f32,
    padding: f32,
}

const REGULAR: SwitchSize = SwitchSize {
    width: 38.0,
    height: 22.0,
    thumb: 16.0,
    padding: 3.0,
};

/// For dense lists such as the top-bar line menu.
const COMPACT: SwitchSize = SwitchSize {
    width: 28.0,
    height: 16.0,
    thumb: 12.0,
    padding: 2.0,
};

pub fn switch<'a>(p: Palette, enabled: bool, action: ScreenAction) -> Element<'a, ScreenAction> {
    switch_optional(p, enabled, Some(action))
}

/// A smaller switch for dense lists.
pub fn compact_switch<'a>(
    p: Palette,
    enabled: bool,
    action: ScreenAction,
) -> Element<'a, ScreenAction> {
    pill(p, enabled, Some(action), COMPACT)
}

pub fn switch_optional<'a>(
    p: Palette,
    enabled: bool,
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    pill(p, enabled, action, REGULAR)
}

fn pill<'a>(
    p: Palette,
    enabled: bool,
    action: Option<ScreenAction>,
    size: SwitchSize,
) -> Element<'a, ScreenAction> {
    let interactive = action.is_some();
    let track_bg = if !interactive {
        p.track_bg.scale_alpha(0.45)
    } else if enabled {
        p.accent
    } else {
        p.track_bg
    };
    let track_border = if !interactive {
        p.border_subtle.scale_alpha(0.45)
    } else if enabled {
        p.accent
    } else {
        p.border_strong
    };

    let thumb = container(Space::new().width(size.thumb).height(size.thumb)).style(move |_| {
        container::Style {
            background: Some(
                if interactive {
                    Color::WHITE
                } else {
                    Color {
                        a: 0.65,
                        ..Color::WHITE
                    }
                }
                .into(),
            ),
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            shadow: iced::Shadow {
                color: p.shadow_color,
                offset: iced::Vector::new(0.0, 1.0),
                blur_radius: 3.0,
            },
            ..Default::default()
        }
    });

    let pill_track = if enabled {
        row![Space::new().width(Length::Fill), thumb]
    } else {
        row![thumb, Space::new().width(Length::Fill)]
    };

    let mut btn = button(
        container(pill_track.align_y(Alignment::Center))
            .width(size.width)
            .height(size.height)
            .padding(size.padding)
            .style(move |_| container::Style {
                background: Some(track_bg.into()),
                border: Border {
                    color: track_border,
                    width: 1.0,
                    radius: 999.0.into(),
                },
                ..Default::default()
            }),
    )
    .padding(0)
    .style(|_, _| button::Style {
        background: None,
        ..Default::default()
    });
    if let Some(act) = action.clone() {
        btn = btn.on_press(act);
    }
    keys::switch(p, btn, action)
}
