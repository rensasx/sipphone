//! Who the call is with: the line and call state on top, then the name, the timer and the quality.

use iced::widget::{Space, column, container, responsive, row, text};
use iced::{Alignment, Color, Element, Length};

use super::{avatar, call_quality, participants};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::anim;
use crate::ui::i18n::Strings;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::top_bar;
use app_core::{CallState, CallStatsMode, format_duration};

const ZONE_GAP: f32 = 4.0;
const STATUS_HEIGHT: f32 = 22.0;
const PICTURE_GAP: f32 = 8.0;
/// Room for the name, the number, the timer, the news and the quality line.
const WORDS_HEIGHT: f32 = 80.0 + STATUS_HEIGHT + call_quality::ROW_HEIGHT + 2.0 * ZONE_GAP;
const PICTURE: avatar::Size = avatar::Size {
    diameter: 66.0,
    letter: 26.0,
    ring: 3.5,
};
/// Beside the detailed measurements.
const SMALL_PICTURE: avatar::Size = avatar::Size {
    diameter: 36.0,
    letter: 16.0,
    ring: 2.5,
};

/// What the call state means on screen.
struct Caller<'a> {
    status: &'static str,
    color: Color,
    title: &'a str,
    number: &'a str,
    timer: Option<String>,
}

impl<'a> Caller<'a> {
    fn of(state: &'a CallState, p: Palette, s: &'static Strings) -> Self {
        let (status, color, name, number, timer) = match state {
            CallState::Dialing {
                number,
                contact_name,
                ringing,
                ..
            } => {
                let status = if *ringing {
                    s.ringing_label
                } else {
                    s.dialing_label
                };
                (status, p.warning_text, contact_name, number, None)
            }
            CallState::Incoming {
                number,
                contact_name,
                silenced,
                ..
            } => {
                let (status, color) = if *silenced {
                    (s.ringer_silenced, p.warning_text)
                } else {
                    (s.incoming_call_label, p.accent_text)
                };
                (status, color, contact_name, number, None)
            }
            CallState::Active {
                number,
                contact_name,
                elapsed_secs,
                on_hold,
                ..
            } => {
                let (status, color) = if *on_hold {
                    (s.on_hold_label, p.warning_text)
                } else {
                    (s.active_call_label, p.success_text)
                };
                let timer = Some(format_duration(*elapsed_secs));
                (status, color, contact_name, number, timer)
            }
            CallState::Idle => {
                return Self {
                    status: "",
                    color: p.text_muted,
                    title: "",
                    number: "",
                    timer: None,
                };
            }
        };
        Self {
            status,
            color,
            title: name.as_deref().unwrap_or(number),
            number,
            timer,
        }
    }
}

/// The line on the left, the state of the call on the right.
pub(super) fn top_row<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let (line_dot, line_text) = match state.app.line_of_call() {
        Some(line) => (
            top_bar::line_status_color(line, p),
            format!("{} · {}", line.label, line.extension),
        ),
        None => (p.text_muted, s.no_sip_line.to_owned()),
    };
    let Caller { status, color, .. } = Caller::of(&state.app.call_state, p, s);
    row![
        row![
            theme::status_dot(7.0, line_dot),
            text(line_text).size(11).color(p.text_secondary),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        Space::new().width(Length::Fill),
        container(text(status).size(10).color(color))
            .padding([3, 9])
            .style(move |_| {
                let (fill, edge) = (Color { a: 0.16, ..color }, Color { a: 0.40, ..color });
                theme::pill_badge_style(fill, edge, color)
            }),
    ]
    .align_y(Alignment::Center)
    .into()
}

/// The caller, what is going on, and the quality of the call, in whatever room the controls leave.
/// The words matter most: the measurements give way first, then the picture.
pub(super) fn zone<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    responsive(move |room| within(room.height, state, s, p)).into()
}

fn within<'a>(
    room: f32,
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let is_detailed = state.app.call_stats == CallStatsMode::Detailed;
    // The same picture in every state of the call, so the answer moves nothing.
    let picture = if is_detailed { SMALL_PICTURE } else { PICTURE };
    let mut left = room - WORDS_HEIGHT;
    // A conference shows its participants in the place of the picture.
    let in_conference = state.app.in_conference();
    let has_picture = !in_conference && left >= picture.diameter + PICTURE_GAP;
    if has_picture {
        left -= picture.diameter + PICTURE_GAP;
    }
    let header = if in_conference {
        participants::view(state, s, p)
    } else {
        header(state, has_picture.then_some(picture), s, p)
    };
    let status = match status_text(state, s) {
        Some(info) => text(info).size(11).color(p.accent_text),
        None => text(" ").size(11).color(Color::TRANSPARENT),
    };
    let status_slot = container(status)
        .height(STATUS_HEIGHT)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let mut zone = column![header, status_slot, call_quality::view(state, p, s)]
        .spacing(ZONE_GAP)
        .align_x(Alignment::Center);
    if is_detailed && left >= call_quality::DETAILS_HEIGHT + ZONE_GAP {
        zone = zone.push(call_quality::details(state, p, s));
    }
    container(zone)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .clip(true)
        .into()
}

/// The picture, the name, the number and the timer.
fn header<'a>(
    state: ViewState<'a>,
    size: Option<avatar::Size>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let caller = Caller::of(&state.app.call_state, p, s);
    // The timer owns its line from the first ring, so it appearing at the answer moves nothing.
    let timer = match caller.timer {
        Some(timer) => text(timer).size(20).color(caller.color),
        None => text(" ").size(20).color(Color::TRANSPARENT),
    };
    let words = column![
        text(caller.title).size(21).color(p.text_primary),
        text(caller.number).size(12).color(p.text_muted),
        container(timer).height(28).align_y(Alignment::Center),
    ]
    .spacing(3)
    .align_x(Alignment::Center);
    let Some(size) = size else {
        return words.into();
    };
    column![picture(state, caller.title, size, p), words]
        .spacing(PICTURE_GAP)
        .align_x(Alignment::Center)
        .into()
}

/// The avatar; its ring pulses until the call is answered.
fn picture<'a>(
    state: ViewState<'a>,
    title: &str,
    size: avatar::Size,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let pulse = if matches!(
        state.app.call_state,
        CallState::Incoming { .. } | CallState::Dialing { .. }
    ) {
        anim::pulse_wave(state.screen.anim_epoch, 1.3)
    } else {
        0.4
    };
    let ring = Color {
        a: 0.20 + pulse * 0.45,
        ..p.accent
    };
    avatar::view(p, title, size, ring)
}

/// The one line of news about the call: a transfer, typed digits, a notice or who forwarded it.
fn status_text(state: ViewState<'_>, s: &'static Strings) -> Option<String> {
    if let Some((target, code)) = &state.app.transferring_to {
        return Some(match code {
            Some(c) => format!("{} {target}… ({c})", s.transferring_to),
            None => format!("{} {target}…", s.transferring_to),
        });
    }
    if !state.screen.dtmf_log.is_empty() {
        return Some(format!("DTMF: {}", state.screen.dtmf_log));
    }
    let forwarded = match &state.app.call_state {
        CallState::Incoming {
            diverted_from: Some(from),
            ..
        } => Some(format!("{} {from}", s.forwarded_from)),
        _ => None,
    };
    let notice = state.app.call_notice.as_ref();
    notice.map(|notice| notice.text.clone()).or(forwarded)
}
