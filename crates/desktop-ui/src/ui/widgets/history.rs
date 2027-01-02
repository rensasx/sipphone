//! Call History log with direction filters, call notes, save-to-contacts, and redial.

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length};

use crate::screen::{HistoryDelete, ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::clock::local_time;
use crate::ui::widgets::confirm;
use app_core::{
    AppAction, CallDirection, CallLogEntry, Callback, FollowUp, HistoryFilter, format_duration,
};

/// Local date and time shown for a call.
const CALL_TIME_FORMAT: &str = "%Y-%m-%d %H:%M";
/// Local time of a callback on the day of the missed call.
const CALLBACK_TIME_FORMAT: &str = "%H:%M";

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let filters = row![
        filter_pill(
            p,
            s.filter_all,
            HistoryFilter::All,
            state.screen.history_filter
        ),
        filter_pill(
            p,
            s.filter_missed,
            HistoryFilter::Missed,
            state.screen.history_filter
        ),
        filter_pill(
            p,
            s.filter_unreturned,
            HistoryFilter::Unreturned,
            state.screen.history_filter
        ),
        filter_pill(
            p,
            s.filter_outgoing,
            HistoryFilter::Outgoing,
            state.screen.history_filter
        ),
        filter_pill(
            p,
            s.filter_incoming,
            HistoryFilter::Incoming,
            state.screen.history_filter
        ),
    ]
    .spacing(6);

    let header = column![
        row![
            text(s.history_title).size(16).color(p.text_primary),
            Space::new().width(Length::Fill),
            button(text(s.menu_clear).size(11))
                .padding([4, 9])
                .on_press(ScreenAction::AskHistoryDelete(HistoryDelete::All))
                .style(theme::subtle_icon_button_style(p, p.danger)),
        ]
        .align_y(Alignment::Center),
        filters,
    ]
    .spacing(10);

    let entries = state.filtered_history();
    let list_el: Element<'a, ScreenAction> =
        if state.screen.pending_delete == Some(HistoryDelete::All) {
            clear_question(p, s)
        } else if entries.is_empty() {
            container(text(s.history_empty).size(13).color(p.text_muted))
                .width(Length::Fill)
                .padding([28, 12])
                .align_x(Alignment::Center)
                .into()
        } else {
            let mut col = column![].spacing(8);
            for (entry, callback) in entries {
                let mut row_el = iced::widget::mouse_area(history_row(
                    entry,
                    callback,
                    p,
                    s,
                    state.is_transferring(),
                    state.app.playing_recording_id == Some(entry.id),
                ));
                if state.is_transferring() {
                    row_el = row_el.on_double_click(ScreenAction::App(AppAction::ExecuteTransfer(
                        entry.number.clone(),
                    )));
                }
                col = col.push(row_el);
            }
            theme::thin_scrollable(p, col, Length::Fill, 6.0)
        };

    container(column![header, list_el].spacing(12))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(14)
        .style(move |_| theme::card_style(p))
        .into()
}

/// The question before the whole history goes, in the place of the list.
fn clear_question<'a>(p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let yes = ScreenAction::ConfirmHistoryDelete;
    column![
        text(s.delete.all).size(13).color(p.text_primary),
        text(s.delete.is_final).size(12).color(p.warning_text),
        confirm::answers(p, s, yes, ScreenAction::CancelHistoryDelete),
    ]
    .spacing(10)
    .width(Length::Fill)
    .padding([28, 12])
    .align_x(Alignment::Center)
    .into()
}

fn filter_pill<'a>(
    p: Palette,
    label: &'a str,
    filter: HistoryFilter,
    current: HistoryFilter,
) -> Element<'a, ScreenAction> {
    button(text(label).size(11))
        .padding([5, 10])
        .on_press(ScreenAction::SetHistoryFilter(filter))
        .style(theme::nav_button_style(p, filter == current))
        .into()
}

/// When the call began.
fn call_started(entry: &CallLogEntry) -> String {
    local_time(entry.started_epoch())
        .map(|at| at.format(CALL_TIME_FORMAT).to_string())
        .unwrap_or_default()
}

/// What followed a missed call and when, with the date only if it was another day.
fn callback_text(entry: &CallLogEntry, callback: Callback, s: &Strings) -> String {
    let label = match callback.follow_up {
        FollowUp::CalledBack => s.called_back,
        FollowUp::NoAnswer => s.called_back_no_answer,
        FollowUp::CalledAgain => s.called_again,
    };
    let missed_on = local_time(entry.started_epoch()).map(|at| at.date_naive());
    let Some(at) = local_time(callback.at) else {
        return label.to_owned();
    };
    let format = if Some(at.date_naive()) == missed_on {
        CALLBACK_TIME_FORMAT
    } else {
        CALL_TIME_FORMAT
    };
    format!("↩ {label} · {}", at.format(format))
}

/// What became of the call, in the active language, and whether that is a good, neutral or bad
/// outcome.
pub(super) fn call_status(entry: &CallLogEntry, s: &Strings) -> (&'static str, Outcome) {
    match (entry.sip_status_code, entry.direction) {
        (200, _) => (s.call_status_answered, Outcome::Good),
        (486, _) => (s.call_status_busy, Outcome::Bad),
        (480, _) => (s.call_status_not_disturbed, Outcome::Neutral),
        (603, _) => (s.call_status_declined, Outcome::Bad),
        (487, CallDirection::Missed) => (s.call_status_missed, Outcome::Bad),
        // An incoming call that was cancelled and yet not missed: another phone took it.
        (487, CallDirection::Incoming) => (s.call_status_elsewhere, Outcome::Neutral),
        (487, _) => (s.call_status_cancelled, Outcome::Neutral),
        _ => (s.call_status_failed, Outcome::Bad),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Good,
    Neutral,
    Bad,
}

impl Outcome {
    pub(super) fn color(self, p: Palette) -> iced::Color {
        match self {
            Self::Good => p.success_text,
            Self::Neutral => p.text_muted,
            Self::Bad => p.danger_text,
        }
    }
}

/// One call: which way it went and how it ended on the left, what can be done with it on the right.
fn history_row<'a>(
    entry: &'a CallLogEntry,
    callback: Option<Callback>,
    p: Palette,
    s: &'static Strings,
    transferring: bool,
    is_playing: bool,
) -> Element<'a, ScreenAction> {
    let (dir_glyph, dir_color) = match entry.direction {
        CallDirection::Incoming => ("↙", p.success_text),
        CallDirection::Outgoing => ("↗", p.accent_text),
        CallDirection::Missed if callback.is_some_and(Callback::is_settled) => ("✕", p.text_muted),
        CallDirection::Missed => ("✕", p.danger_text),
    };
    let actions = row![
        text(dir_glyph).size(15).color(dir_color),
        call_info(entry, callback, p, s),
        call_actions(entry, p, s, transferring, is_playing),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    container(actions)
        .width(Length::Fill)
        .padding([9, 12])
        .style(move |_| iced::widget::container::Style {
            background: Some(p.track_bg.into()),
            border: iced::Border {
                radius: 12.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// Who it was, when and how it ended, what followed a missed call, the technical line, and the
/// note. Red is left for the missed calls that still have to be returned.
fn call_info<'a>(
    entry: &'a CallLogEntry,
    callback: Option<Callback>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let (status_label, outcome) = call_status(entry, s);
    let status_color = if callback.is_some_and(Callback::is_settled) {
        p.text_muted
    } else {
        outcome.color(p)
    };
    let mut info_col = column![
        text(&entry.name_or_number).size(13).color(p.text_primary),
        row![
            text(status_label).size(11).color(status_color),
            text(format!(
                "· {} · {}",
                call_started(entry),
                format_duration(entry.duration_secs)
            ))
            .size(11)
            .color(p.text_muted),
        ]
        .spacing(5),
    ]
    .spacing(2);

    if let Some(callback) = callback {
        let color = if callback.is_settled() {
            p.success_text
        } else {
            p.warning_text
        };
        info_col = info_col.push(
            text(callback_text(entry, callback, s))
                .size(11)
                .color(color),
        );
    }
    info_col = info_col.push(text(technical_line(entry)).size(9).color(p.text_muted));
    if let Some(note) = &entry.note {
        info_col = info_col.push(text(note).size(10).color(p.accent_text));
    }
    // It takes the room the buttons leave and wraps, so that they stand in one line in every row.
    info_col.width(Length::Fill).into()
}

/// The line, the codec, the transport and the measured quality; what is not known is left out.
fn technical_line(entry: &CallLogEntry) -> String {
    let jitter = if entry.jitter_ms > 0.0 || entry.packet_loss_pct > 0.0 {
        format!("{:.1} ms · {:.1}%", entry.jitter_ms, entry.packet_loss_pct)
    } else {
        String::new()
    };
    let round_trip = if entry.rtt_ms > 0.0 {
        format!("RTT {:.0} ms", entry.rtt_ms)
    } else {
        String::new()
    };
    [
        &entry.line_label,
        &entry.codec,
        &entry.transport,
        &jitter,
        &round_trip,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .map(String::as_str)
    .collect::<Vec<_>>()
    .join(" · ")
}

/// The recording if there is one, save as a contact, call or transfer, and delete.
fn call_actions<'a>(
    entry: &'a CallLogEntry,
    p: Palette,
    s: &'static Strings,
    transferring: bool,
    is_playing: bool,
) -> Element<'a, ScreenAction> {
    let handset = if transferring {
        ScreenAction::App(AppAction::ExecuteTransfer(entry.number.clone()))
    } else {
        ScreenAction::App(AppAction::DialTarget {
            number: entry.number.clone(),
            contact_name: Some(entry.name_or_number.clone()),
        })
    };
    let mut actions = row![].spacing(8).align_y(Alignment::Center);
    if entry.recording_exists
        && let Some(path) = &entry.recording_path
    {
        let (label, act) = if is_playing {
            (
                s.btn_stop_recording,
                ScreenAction::App(AppAction::StopRecordingPlayback),
            )
        } else {
            (
                s.btn_play_recording,
                ScreenAction::App(AppAction::PlayRecording(entry.id, path.clone())),
            )
        };
        actions = actions.push(
            button(text(label).size(10))
                .padding([4, 8])
                .on_press(act)
                .style(theme::action_tile_style(p, is_playing)),
        );
    }
    actions
        .push(
            button(text("+").size(13))
                .padding([5, 8])
                .on_press(ScreenAction::App(AppAction::SaveHistoryContact(
                    entry.number.clone(),
                )))
                .style(theme::subtle_icon_button_style(p, p.accent_text)),
        )
        .push(
            button(icons::icon(IconKind::Phone, 13.0, p.accent_text))
                .padding([6, 9])
                .on_press(handset)
                .style(theme::action_tile_style(p, false)),
        )
        .push(
            button(text("×").size(14))
                .padding([5, 7])
                .on_press(ScreenAction::App(AppAction::DeleteHistoryEntry(entry.id)))
                .style(theme::subtle_icon_button_style(p, p.danger)),
        )
        .into()
}

#[cfg(test)]
mod tests;
