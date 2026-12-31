//! Who is in the conference: each participant can be silenced, deafened or hung up on.

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Border, Element, Length};

use super::other_calls::{name_and_number, with_line};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, Participant, format_duration};

/// The participants, in the place where the caller of an ordinary call is.
pub(super) fn view<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let list = state.app.participants();
    let list = column(list.map(|who| participant(who, s, p))).spacing(4);
    column![
        text(s.ctrl_conference).size(14).color(p.text_primary),
        scrollable(list).height(Length::Fill),
    ]
    .spacing(4)
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .into()
}

fn participant<'a>(
    who: Participant<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let small = |icon, color, action: Option<AppAction>| {
        let ink = theme::ink_on(color);
        button(icons::icon(icon, 14.0, ink))
            .padding([6, 10])
            .on_press_maybe(action.map(ScreenAction::App))
            .style(theme::solid_button_style(color, ink))
    };
    let (icon, color, tip) = if who.silenced {
        (IconKind::MicOff, p.danger, s.tip_hear_participant)
    } else {
        (IconKind::Mic, p.accent, s.tip_silence_participant)
    };
    let silence = small(icon, color, Some(AppAction::ToggleSilenced(who.call_id)));
    let (icon, color, hearing_tip) = if who.organizer {
        (IconKind::Speaker, p.accent, s.tip_organizer_hears)
    } else if who.deafened {
        (IconKind::SpeakerOff, p.danger, s.tip_undeafen_participant)
    } else {
        (IconKind::Speaker, p.accent, s.tip_deafen_participant)
    };
    let deafen = (!who.organizer).then_some(AppAction::ToggleDeafened(who.call_id));
    let deafen = small(icon, color, deafen);
    let end = AppAction::HangupParticipant(who.call_id);
    let end = small(IconKind::PhoneOff, p.danger, Some(end));
    let line = if who.organizer {
        with_line(s.organizer_label, who.line)
    } else {
        who.line.map_or_else(String::new, |line| line.label.clone())
    };
    let names = column![
        text(name_and_number(who.state))
            .size(12)
            .color(p.text_primary)
            .wrapping(text::Wrapping::None),
        text(line)
            .size(9)
            .color(p.text_muted)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(1)
    .width(Length::Fill);
    let time = format_duration(who.state.elapsed_secs());
    container(
        row![
            container(names).clip(true),
            text(time).size(11).color(p.text_muted),
            theme::with_tooltip(p, silence, tip),
            theme::with_tooltip(p, deafen, hearing_tip),
            theme::with_tooltip(p, end, s.tip_end_participant),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([5, 10])
    .style(move |_| container::Style {
        background: Some(p.track_bg.into()),
        border: Border {
            radius: 12.0.into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .into()
}
