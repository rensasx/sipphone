//! The calls beside the running one: the call on hold and the call that is waiting.

use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Border, Color, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, CallEntry, CallState, SipLine, format_duration};

/// Room for three banners; more of them scroll.
const STRIP_HEIGHT: f32 = 140.0;

/// What a call is doing and the line it runs on.
pub(super) fn with_line(label: &str, line: Option<&SipLine>) -> String {
    match line {
        Some(line) => format!("{label} · {}", line.label),
        None => label.to_owned(),
    }
}

/// The caller's name with the number beside it, or the number alone.
pub(super) fn name_and_number(call: &CallState) -> String {
    match call.number_beside_title() {
        Some(number) => format!("{} · {number}", call.title()),
        None => call.title().to_owned(),
    }
}

/// Banners for a waiting call and any held calls, the one to return to first; `None` when there
/// are none.
pub fn strip<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Option<Element<'a, ScreenAction>> {
    if state.app.other_calls.is_empty() {
        return None;
    }
    let mut strip = column![].spacing(6);
    let mut held_banners = Vec::new();
    let transfer = match state.app.call_state {
        CallState::Active { .. } if state.app.in_conference() => Transfer::Unavailable,
        CallState::Active { .. } => Transfer::Offered,
        _ => Transfer::Absent,
    };
    if let Some(waiting) = state.app.waiting_call() {
        strip = strip.push(waiting_banner(waiting, state, s, p));
    }
    let back = state.app.call_to_return_to();
    // A conference behind the call on screen is one thing to switch to, not several calls.
    if !state.app.in_conference()
        && let Some(first) = state.app.participants().next()
    {
        let names: Vec<_> = state.app.participants().map(|w| w.state.title()).collect();
        let current = state.app.participants().find(|w| Some(w.call_id) == back);
        held_banners.push(held_banner(
            Held {
                call_id: current.unwrap_or(first).call_id,
                is_back: current.is_some(),
                label: format!("{} · {}", s.on_hold_label, s.ctrl_conference),
                name: names.join(", "),
                secs: first.state.elapsed_secs(),
                transfer: Transfer::Unavailable,
            },
            s,
            p,
        ));
    }
    for held in state.app.held_alone() {
        let is_back = Some(held.call_id) == back;
        let banner = held_banner(
            Held {
                call_id: held.call_id,
                is_back,
                label: with_line(s.on_hold_label, state.app.line_of_entry(held)),
                name: name_and_number(&held.state),
                secs: held.state.elapsed_secs(),
                transfer,
            },
            s,
            p,
        );
        if is_back {
            held_banners.insert(0, banner);
        } else {
            held_banners.push(banner);
        }
    }
    let strip = strip.extend(held_banners);
    Some(container(scrollable(strip)).max_height(STRIP_HEIGHT).into())
}

/// Joining a call on hold with the one on screen, which leaves us out.
#[derive(Clone, Copy, PartialEq)]
enum Transfer {
    Offered,
    /// A conference is not one call that could be passed on.
    Unavailable,
    /// The call on screen is not answered yet.
    Absent,
}

/// What a banner shows of a call, or of the conference, on hold.
struct Held {
    call_id: u64,
    /// The dialer was opened from this call.
    is_back: bool,
    label: String,
    name: String,
    secs: u64,
    transfer: Transfer,
}

/// A call on hold: switch to it, or join it with the running one.
fn held_banner<'a>(held: Held, s: &'static Strings, p: Palette) -> Element<'a, ScreenAction> {
    let switch = |label| {
        button(text(label).size(10))
            .padding([5, 10])
            .on_press(ScreenAction::App(AppAction::SwitchCall(held.call_id)))
    };
    let switch = if held.is_back {
        switch(s.ctrl_return).style(theme::solid_button_style(p.accent, p.on_accent))
    } else {
        switch(s.ctrl_switch).style(theme::action_tile_style(p, false))
    };
    let mut line = row![
        theme::status_dot(7.0, p.warning),
        column![
            text(held.label)
                .size(9)
                .color(p.warning_text)
                .wrapping(iced::widget::text::Wrapping::None),
            text(held.name)
                .size(12)
                .color(p.text_primary)
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(1)
        .width(Length::Fill),
        text(format_duration(held.secs))
            .size(11)
            .color(p.text_muted),
        switch,
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if held.transfer != Transfer::Absent {
        let transfer = ScreenAction::App(AppAction::CompleteTransfer(held.call_id));
        line = line.push(
            button(text(s.ctrl_complete_transfer).size(10))
                .padding([5, 10])
                .on_press_maybe((held.transfer == Transfer::Offered).then_some(transfer))
                .style(theme::solid_button_style(p.accent, p.on_accent)),
        );
    }
    container(line)
        .width(Length::Fill)
        .padding([7, 10])
        .style(move |_| container::Style {
            background: Some(p.track_bg.into()),
            border: Border {
                color: Color {
                    a: 0.45,
                    ..p.warning
                },
                width: 1.0,
                radius: 12.0.into(),
            },
            ..Default::default()
        })
        .into()
}

/// A call that rings beside the running one: decline or answer it.
fn waiting_banner<'a>(
    waiting: &'a CallEntry,
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let name = name_and_number(&waiting.state);
    let round = |icon: IconKind, color: Color, action: ScreenAction| {
        button(icons::icon(icon, 15.0, Color::WHITE))
            .padding([9, 14])
            .on_press(action)
            .style(theme::solid_button_style(color, Color::WHITE))
    };
    container(
        row![
            column![
                text(with_line(
                    s.waiting_call_label,
                    state.app.line_of_entry(waiting)
                ))
                .size(10)
                .color(p.accent_text)
                .wrapping(iced::widget::text::Wrapping::None),
                text(name).size(13).color(p.text_primary),
            ]
            .spacing(2),
            Space::new().width(Length::Fill),
            round(
                IconKind::PhoneOff,
                p.danger,
                ScreenAction::App(AppAction::RejectWaiting)
            ),
            round(
                IconKind::Phone,
                p.success,
                ScreenAction::App(AppAction::AnswerWaiting)
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 12])
    .style(move |_| container::Style {
        background: Some(p.track_bg.into()),
        border: Border {
            color: p.accent,
            width: 1.0,
            radius: 12.0.into(),
        },
        ..Default::default()
    })
    .into()
}
