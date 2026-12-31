//! Dedicated iOS/Android-style In-Call screen with pulsing avatar, SVG actions, and pinned End Call.

use iced::widget::{column, container};
use iced::{Alignment, Element, Length};

use crate::screen::{InCallPanel, ScreenAction, ViewState};
use crate::ui::i18n;
use crate::ui::theme::{self, Palette};

mod actions;
mod avatar;
mod call_quality;
mod caller;
mod controls;
pub mod floating;
mod levels;
pub(super) mod other_calls;
mod participants;
mod transfer;

/// The controls always keep their size; the caller's area takes the room that is left.
pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let mut screen = column![caller::top_row(state, s, p), caller::zone(state, s, p)]
        .spacing(10)
        .align_x(Alignment::Center)
        .height(Length::Fill);
    // The keypad and the transfer panel need the room themselves.
    if state.screen.in_call_panel == InCallPanel::Actions {
        screen = screen.push(levels::view(state, p, s));
    }
    if let Some(strip) = other_calls::strip(state, s, p) {
        screen = screen.push(strip);
    }
    if let Some(middle) = actions::middle(state, s, p) {
        screen = screen.push(middle);
    }
    container(screen.push(actions::bottom(state, s, p)))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(16)
        .style(move |_| theme::card_style(p))
        .into()
}
