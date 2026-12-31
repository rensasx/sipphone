//! A compact toggle chip: a dot that lights up when the state is on, then the label.

use iced::widget::{button, container, row, text};
use iced::{Alignment, Color, Element, Length};

use crate::screen::ScreenAction;
use crate::ui::theme::{self, Palette};

/// Wide enough for the longest label, so toggling never moves a neighbour.
const WIDTH: f32 = 74.0;
pub const GAP: f32 = 6.0;
const DOT_SIZE: f32 = 6.0;

/// Every chip is equally wide. Without an action it is disabled.
pub fn view<'a>(
    p: Palette,
    label: &'static str,
    on: bool,
    on_color: Color,
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    let dot = if on { on_color } else { p.text_muted };
    let label_color = if on && action.is_some() {
        p.text_primary
    } else {
        p.text_muted
    };
    button(
        container(
            row![
                theme::status_dot(DOT_SIZE, dot),
                text(label).size(10).color(label_color),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(WIDTH)
    .padding([3, 4])
    .on_press_maybe(action)
    .style(theme::nav_button_style(p, on))
    .into()
}
