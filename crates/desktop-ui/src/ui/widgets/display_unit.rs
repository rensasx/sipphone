//! Modern minimal OLED Display Unit (clean softphone readout + DND & Test Ring).

use iced::widget::{Space, column, container, mouse_area, row, text};
use iced::{Alignment, Border, Color, Element, Length, mouse};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::history::call_status;
use crate::ui::widgets::{clock, state_chip, top_bar, user_status};
use app_core::{AppAction, CallDirection};

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    // The calls behind the dialer need the room of the readout; the typed number is in the
    // field below as well.
    let middle = match super::in_call::other_calls::strip(state, s, p) {
        Some(calls) => column![calls, Space::new().height(Length::Fill)],
        None => column![
            Space::new().height(Length::Fill),
            container(readout(state, p, s))
                .width(Length::Fill)
                .align_x(Alignment::Center),
            Space::new().height(Length::Fill),
            last_call(state, p, s),
        ]
        .spacing(6),
    };
    let body = column![
        top_strip(state, p, s),
        middle.height(Length::Fill),
        footer(state, p),
    ]
    .spacing(6)
    .height(Length::Fill);

    container(body)
        .width(Length::Fill)
        .height(234)
        .padding(16)
        .style(move |_| container::Style {
            background: Some(p.card_elevated_bg.into()),
            border: Border {
                color: Color {
                    a: 0.25,
                    ..p.border_strong
                },
                width: 1.0,
                radius: 18.0.into(),
            },
            shadow: iced::Shadow {
                color: p.shadow_color,
                offset: iced::Vector::new(0.0, 6.0),
                blur_radius: 18.0,
            },
            ..Default::default()
        })
        .into()
}

/// The light and transport of the line on the left, call waiting and DND on the right.
fn top_strip<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let (line_dot, transport_label) = match state.app.current_line() {
        Some(line) => (
            top_bar::line_status_color(line, p),
            line.transport_in_use().label(),
        ),
        None => (p.text_muted, ""),
    };
    row![
        row![
            theme::status_dot(8.0, line_dot),
            text(transport_label).size(11).color(p.text_muted),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
        Space::new().width(Length::Fill),
        theme::with_tooltip(
            p,
            state_chip::view(
                p,
                s.call_waiting_short,
                state.app.call_waiting_now,
                p.success,
                Some(ScreenAction::App(AppAction::ToggleCallWaitingNow)),
            ),
            s.tip_call_waiting,
        ),
        theme::with_tooltip(
            p,
            state_chip::view(
                p,
                s.dnd.short,
                state.app.dnd,
                p.danger,
                Some(ScreenAction::App(AppAction::ToggleDnd)),
            ),
            s.dnd.tip,
        ),
    ]
    .spacing(state_chip::GAP)
    .align_y(Alignment::Center)
    .into()
}

/// The number being typed, or whose phone this is.
fn readout<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let typed = &state.screen.dial_input;
    let content = if typed.is_empty() {
        let line = state.app.current_line();
        let name = line
            .map(|l| l.display_name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(i18n::APP_NAME);
        let details = match line {
            Some(line) if state.app.show_domain_on_display => {
                format!("{}@{}", line.extension, line.domain)
            }
            Some(line) => format!(
                "{} · {} ({})",
                line.label,
                line.extension,
                line.transport_in_use().label()
            ),
            None => String::from(s.no_enabled_lines),
        };
        column![
            text(name).size(20).color(p.text_primary),
            text(details).size(12).color(p.text_muted),
            user_status::on_display(state, p, s),
        ]
    } else {
        column![
            text(typed).size(26).color(p.accent_text),
            text(s.ready_to_call).size(11).color(p.text_muted),
        ]
    };
    content.spacing(4).align_x(Alignment::Center).into()
}

/// Height of the last call. It is kept free on a line without one, so changing the line moves
/// nothing.
const LAST_CALL_HEIGHT: f32 = 28.0;

/// The last call of the chosen line and how it ended. A double click dials it again: a single one
/// would call somebody by accident.
fn last_call<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let Some(last) = state.app.last_call_on_line() else {
        return Space::new().height(LAST_CALL_HEIGHT).into();
    };
    let (status, outcome) = call_status(last, s);
    let (dir_glyph, dir_color) = match last.direction {
        CallDirection::Incoming => ("↙", p.success_text),
        CallDirection::Outgoing => ("↗", p.accent_text),
        CallDirection::Missed => ("✕", p.danger_text),
    };
    let call = container(
        row![
            container(
                text(format!("{dir_glyph} {}", last.name_or_number))
                    .size(11)
                    .color(dir_color)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
            text(status)
                .size(11)
                .color(outcome.color(p))
                .wrapping(text::Wrapping::None),
            icons::icon(IconKind::Phone, 11.0, p.accent_text),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(LAST_CALL_HEIGHT)
    .padding([6, 10]);
    let call = mouse_area(call)
        .interaction(mouse::Interaction::Pointer)
        .on_double_click(ScreenAction::App(AppAction::DialTarget {
            number: last.number.clone(),
            contact_name: Some(last.name_or_number.clone()),
        }));
    theme::with_tooltip(p, call, s.tip_last_call)
}

/// Where Do Not Disturb is on, and until when: everywhere, or on these lines, whichever line is
/// selected.
fn where_dnd_holds(state: ViewState<'_>) -> Option<String> {
    let s = i18n::strings(state.app.language);
    let with_end = |place: &str, end| match clock::until(end, s) {
        Some(until) => format!("{place} {until}"),
        None => place.to_owned(),
    };
    let place = if state.app.dnd {
        with_end(s.dnd.all_lines, state.app.dnd_until)
    } else {
        let lines = state.app.lines_in_dnd();
        let lines = lines.map(|line| with_end(&line.label, line.dnd.until));
        lines.collect::<Vec<_>>().join(", ")
    };
    (!place.is_empty()).then(|| format!("{}: {place}", s.dnd.short))
}

/// A notice or the state of the phone, and the voicemail count.
fn footer<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let (footer_text, footer_color) = match (state.app.notice_on_line(), where_dnd_holds(state)) {
        (Some(notice), _) => (notice.to_owned(), p.danger_text),
        (None, Some(place)) => (place, p.warning_text),
        (None, None) => ("Ready".to_owned(), p.text_muted),
    };
    let mwi_text = state
        .app
        .current_line()
        .and_then(|l| state.app.mwi.get(&l.id).copied())
        .filter(|(waiting, new, _)| *waiting || *new > 0)
        .map(|(_, new, _)| format!("VM: {new}"));
    // A long notice wraps in the room that is left; it never pushes the voicemail count out.
    let mut footer_row = row![
        text(footer_text)
            .size(10)
            .color(footer_color)
            .width(Length::Fill)
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(vm) = mwi_text {
        footer_row = footer_row.push(
            text(vm)
                .size(10)
                .color(p.accent_text)
                .wrapping(text::Wrapping::None),
        );
    }
    footer_row.into()
}
