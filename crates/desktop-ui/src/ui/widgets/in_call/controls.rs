//! Action tiles for the In-Call screen.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};

use crate::screen::ScreenAction;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};

pub(super) fn action_tile<'a>(
    p: Palette,
    kind: IconKind,
    label: &'a str,
    active: bool,
    action: impl Into<Option<ScreenAction>>,
) -> Element<'a, ScreenAction> {
    let action = action.into();
    let color = if action.is_none() {
        theme::disabled_text(p)
    } else if active {
        p.accent_text
    } else {
        p.text_primary
    };
    button(
        container(
            column![
                icons::icon(kind, 16.0, color),
                text(label).size(10).color(color),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([10, 4])
    .on_press_maybe(action)
    .style(theme::action_tile_style(p, active))
    .into()
}

/// A wide button that answers or ends the call.
pub(super) fn call_button<'a>(
    icon: IconKind,
    label: &'a str,
    color: Color,
    action: ScreenAction,
) -> Element<'a, ScreenAction> {
    let content = row![
        icons::icon(icon, 15.0, Color::WHITE),
        text(label).size(15).color(Color::WHITE),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    button(
        container(content)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([13, 16])
    .on_press(action)
    .style(theme::solid_button_style(color, Color::WHITE))
    .into()
}
