//! "Do you want to close the app?", over the phone until it is answered.

use iced::widget::{column, container, opaque, stack, text};
use iced::{Alignment, Color, Element, Length};

use super::confirm;
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n;
use crate::ui::theme::Palette;

/// How much of the phone behind the question is dimmed.
const SHADE: f32 = 0.55;

pub fn over<'a>(
    content: Element<'a, ScreenAction>,
    view: ViewState<'a>,
    p: Palette,
) -> Element<'a, ScreenAction> {
    if !view.screen.asking_quit {
        return content;
    }
    let s = i18n::strings(view.app.language);
    let question = column![
        text(s.quit_question).size(14).color(p.text_primary),
        confirm::answers(p, s, ScreenAction::QuitApp, ScreenAction::CancelQuit),
    ]
    .spacing(14)
    .align_x(Alignment::Center);
    let card = container(question)
        .padding(18)
        .style(move |_| container::Style {
            background: Some(p.window_bg.into()),
            border: iced::Border {
                color: p.text_primary,
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        });
    let shade = container(card)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .style(|_| container::Style {
            background: Some(
                Color {
                    a: SHADE,
                    ..Color::BLACK
                }
                .into(),
            ),
            ..Default::default()
        });
    stack![content, opaque(shade)].into()
}
