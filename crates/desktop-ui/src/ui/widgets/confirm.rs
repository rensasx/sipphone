//! The question before something is changed that cannot be taken back: what it is, and Yes or No.

use iced::widget::{button, row, text};
use iced::{Alignment, Element};

use crate::screen::{HistoryDelete, ScreenAction};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};

pub fn answers<'a>(
    p: Palette,
    s: &'static Strings,
    yes: ScreenAction,
    no: ScreenAction,
) -> Element<'a, ScreenAction> {
    let answer = |label, action: ScreenAction, color| {
        let face = button(text(label).size(13))
            .padding([8, 14])
            .on_press(action.clone())
            .style(theme::subtle_icon_button_style(p, color));
        keys::button(p, face, Some(action))
    };
    row![
        answer(s.delete.yes, yes, p.danger),
        answer(s.delete.no, no, p.accent),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// What a deletion from the history would do, as a question.
pub fn history_question(delete: HistoryDelete, s: &Strings) -> String {
    let (question, days) = match delete {
        HistoryDelete::All => return s.delete.all.to_owned(),
        HistoryDelete::OlderThan(days) => (s.delete.older, Some(days)),
        HistoryDelete::Keep(period) => (s.delete.keep_shorter, period.days()),
    };
    question.replace("{days}", &days.unwrap_or_default().to_string())
}
