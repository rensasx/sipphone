//! iPhone Dynamic Island-style floating window of an active or dialing call.

use std::borrow::Cow;

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Border, Color, Element, Length};

use super::super::avatar;
use super::card;
use crate::screen::ViewState;
use crate::ui::anim;
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use app_core::{CallState, format_duration};

/// What the window shows of the call.
struct Shown<'a> {
    title: &'a str,
    subtitle: Cow<'a, str>,
    status: String,
    color: Color,
    is_active: bool,
    muted: bool,
    on_hold: bool,
    recording: bool,
}

impl<'a> Shown<'a> {
    fn of(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Self {
        let line_label = state.app.line_of_call().map_or("", |l| l.label.as_str());
        let names = |number: &'a str, name: &'a Option<String>| match name {
            Some(name) => (name.as_str(), number),
            None => (number, line_label),
        };
        let nothing = Self {
            title: "",
            subtitle: "".into(),
            status: String::new(),
            color: p.text_muted,
            is_active: false,
            muted: false,
            on_hold: false,
            recording: false,
        };
        match &state.app.call_state {
            CallState::Dialing {
                number,
                contact_name,
                ringing,
                ..
            } => {
                let (title, subtitle) = names(number, contact_name);
                let status = if *ringing {
                    s.ringing_label
                } else {
                    s.dialing_label
                };
                Self {
                    title,
                    subtitle: subtitle.into(),
                    status: status.to_owned(),
                    color: p.warning_text,
                    ..nothing
                }
            }
            CallState::Active {
                number,
                contact_name,
                elapsed_secs,
                muted,
                on_hold,
                ..
            } => {
                let (title, subtitle) = names(number, contact_name);
                let time = format_duration(*elapsed_secs);
                let (status, color) = if *on_hold {
                    (format!("{} · {time}", s.on_hold_label), p.warning_text)
                } else {
                    (time, p.success_text)
                };
                Self {
                    title,
                    subtitle: subtitle.into(),
                    status,
                    color,
                    is_active: true,
                    muted: *muted,
                    on_hold: *on_hold,
                    recording: state.app.is_recording(),
                }
            }
            _ => nothing,
        }
    }
}

pub fn mini_call_view<'a, M: Clone + 'a>(
    state: ViewState<'a>,
    p: Palette,
    on_toggle_mute: M,
    on_toggle_hold: M,
    on_toggle_record: M,
    on_hangup: M,
    on_expand: M,
) -> Element<'a, M> {
    let s = i18n::strings(state.app.language);
    let mut shown = Shown::of(state, p, s);
    if state.app.in_conference() {
        let names: Vec<_> = state.app.participants().map(|w| w.state.title()).collect();
        shown.title = s.ctrl_conference;
        shown.subtitle = names.join(", ").into();
    }
    let active = shown.is_active;
    let (mute_icon, mute_label) = if shown.muted {
        (IconKind::MicOff, s.ctrl_unmute)
    } else {
        (IconKind::Mic, s.ctrl_mute)
    };
    let (hold_icon, hold_label) = if shown.on_hold {
        (IconKind::Play, s.ctrl_resume)
    } else {
        (IconKind::Pause, s.ctrl_hold)
    };
    let record_label = if shown.recording {
        s.ctrl_stop_record
    } else {
        s.ctrl_record
    };
    let mute_color = shown.muted.then_some(p.warning);
    let hold_color = shown.on_hold.then_some(p.warning);
    let record_color = shown.recording.then_some(p.danger);
    let record = active.then_some(on_toggle_record);
    let controls = row![
        mini_action_tile(
            p,
            mute_icon,
            mute_label,
            mute_color,
            active.then_some(on_toggle_mute)
        ),
        mini_action_tile(
            p,
            hold_icon,
            hold_label,
            hold_color,
            active.then_some(on_toggle_hold)
        ),
        mini_action_tile(p, IconKind::Record, record_label, record_color, record),
        hangup_tile(p, s, on_hangup),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let content = column![header(state, shown, p, on_expand), controls].spacing(14);
    card(p, content, [16, 18], 24.0)
}

/// Who the call is with and how it stands; a press opens the main window.
fn header<'a, M: Clone + 'a>(
    state: ViewState<'a>,
    shown: Shown<'a>,
    p: Palette,
    on_expand: M,
) -> Element<'a, M> {
    let pulse = if shown.is_active {
        0.5
    } else {
        anim::pulse_wave(state.screen.anim_epoch, 1.3)
    };
    let size = avatar::Size {
        diameter: 46.0,
        letter: 19.0,
        ring: 2.5,
    };
    let ring = Color {
        a: 0.25 + pulse * 0.45,
        ..shown.color
    };
    let mut caller = column![text(shown.title).size(17).color(p.text_primary)].spacing(2);
    if !shown.subtitle.is_empty() {
        caller = caller.push(text(shown.subtitle).size(12).color(p.text_muted));
    }
    button(
        row![
            avatar::view(p, shown.title, size, ring),
            caller,
            Space::new().width(Length::Fill),
            status_pill(shown.status, shown.color)
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding(0)
    .width(Length::Fill)
    .on_press(on_expand)
    .style(|_, _| button::Style {
        background: None,
        ..Default::default()
    })
    .into()
}

fn status_pill<'a, M: 'a>(status: String, color: Color) -> Element<'a, M> {
    container(
        row![
            theme::status_dot(8.0, color),
            text(status).size(13).color(color),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([5, 12])
    .style(move |_| {
        let (fill, edge) = (Color { a: 0.16, ..color }, Color { a: 0.40, ..color });
        theme::pill_badge_style(fill, edge, color)
    })
    .into()
}

fn hangup_tile<'a, M: Clone + 'a>(p: Palette, s: &'static Strings, on_hangup: M) -> Element<'a, M> {
    button(
        container(
            column![
                icons::icon(IconKind::PhoneOff, 18.0, Color::WHITE),
                text(s.hangup_btn).size(11).color(Color::WHITE),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([11, 6])
    .on_press(on_hangup)
    .style(move |_, status| {
        let bg = match status {
            button::Status::Hovered => Color {
                a: 0.88,
                ..p.danger
            },
            button::Status::Pressed => Color {
                a: 0.74,
                ..p.danger
            },
            _ => p.danger,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: Color::WHITE,
            border: Border {
                radius: 14.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
    .into()
}

/// A tile; `lit` is its colour while the thing it does is on.
fn mini_action_tile<'a, M: Clone + 'a>(
    p: Palette,
    kind: IconKind,
    label: &'a str,
    lit: Option<Color>,
    msg: Option<M>,
) -> Element<'a, M> {
    let fg = if msg.is_none() {
        p.text_muted
    } else if let Some(fill) = lit {
        theme::ink_on(fill)
    } else {
        p.text_primary
    };
    let base_bg = lit.unwrap_or(p.track_bg);

    button(
        container(
            column![icons::icon(kind, 18.0, fg), text(label).size(11).color(fg),]
                .spacing(4)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([11, 6])
    .on_press_maybe(msg)
    .style(move |_, status| {
        let bg = match status {
            button::Status::Disabled => p.track_bg.scale_alpha(0.35),
            button::Status::Hovered => Color { a: 0.85, ..base_bg },
            button::Status::Pressed => Color { a: 0.72, ..base_bg },
            _ => base_bg,
        };
        button::Style {
            background: Some(bg.into()),
            text_color: fg,
            border: Border {
                radius: 14.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
    .into()
}
