//! Settings → Calls: how calls come in, are recorded and how their quality is shown.

use std::borrow::Cow;

use iced::widget::row;
use iced::{Alignment, Element};

use super::DESKTOP;
use super::rows::{self, Choice, Label};
use super::statuses;
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::{APP_NAME, Strings};
use crate::ui::theme::Palette;
use app_core::{AppAction, CallStatsMode, DndAtStart, MEDIA_TIMEOUT_CHOICES, Seconds};

pub(super) fn calls_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    vec![
        incoming(state, p, s),
        do_not_disturb(state, p, s),
        statuses::group(state, p, s),
        recording(state, p, s),
        quality(state, p, s),
    ]
}

fn incoming<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    rows::group(
        p,
        s.section_answering,
        vec![
            rows::switch(
                p,
                Label::new(p, s.toggle_call_waiting).note(p, s.desc_call_waiting),
                state.app.call_waiting,
                ScreenAction::App(AppAction::ToggleCallWaiting),
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_auto_answer),
                state.app.audio_codecs.auto_answer,
                ScreenAction::App(AppAction::ToggleAutoAnswer),
            ),
            rows::pick(
                Label::new(p, s.field_media_timeout).note(p, s.desc_media_timeout),
                rows::picker(
                    p,
                    &MEDIA_TIMEOUT_CHOICES[..],
                    Seconds(state.app.media_timeout_secs),
                    |value| ScreenAction::App(AppAction::SetMediaTimeout(value.0)),
                ),
            ),
        ],
    )
}

fn do_not_disturb<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let starts = DndAtStart::ALL.map(|at_start| {
        let name = match at_start {
            DndAtStart::Off => s.dnd.off,
            DndAtStart::On => s.dnd.on,
            DndAtStart::AsLeft => s.dnd.as_left,
        };
        Choice::new(at_start, name)
    });
    rows::group(
        p,
        s.dnd.section,
        vec![
            rows::row_of(
                Label::new(p, s.dnd.at_start).note(p, s.dnd.desc_at_start),
                rows::segments(p, state.app.dnd_at_start, starts, |at_start| {
                    Some(ScreenAction::App(AppAction::SetDndAtStart(at_start)))
                }),
            ),
            rows::pick(
                Label::new(p, s.dnd.minutes).note(p, s.dnd.desc_minutes),
                rows::length_picker(p, state.app.dnd_minutes, s, |minutes| {
                    ScreenAction::App(AppAction::SetDndMinutes(minutes))
                }),
            ),
        ],
    )
}

fn recording<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let chosen = !state.app.recording_dir.is_empty();
    let folder: Cow<'a, str> = if chosen {
        state.app.recording_dir.as_str().into()
    } else if state.app.default_recording_dir.is_empty() {
        s.recording_dir_default.replace("{app}", APP_NAME).into()
    } else {
        state.app.default_recording_dir.as_str().into()
    };
    let buttons = row![
        rows::tile(
            p,
            s.btn_browse,
            DESKTOP.then_some(ScreenAction::BrowseRecordingDir)
        ),
        rows::tile(
            p,
            s.btn_clear,
            chosen.then_some(ScreenAction::App(AppAction::ClearRecordingDir))
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    rows::group(
        p,
        s.section_recording,
        vec![
            rows::row_of(
                Label::new(p, s.field_recording_dir).note(p, folder),
                buttons,
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_recording_beep),
                state.app.recording_beep,
                ScreenAction::App(AppAction::ToggleRecordingBeep),
            ),
        ],
    )
}

fn quality<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let modes = CallStatsMode::ALL.map(|mode| {
        let name = match mode {
            CallStatsMode::Off => s.call_stats_off,
            CallStatsMode::Compact => s.call_stats_compact,
            CallStatsMode::Detailed => s.call_stats_detailed,
        };
        Choice::new(mode, name)
    });
    rows::group(
        p,
        s.section_quality,
        vec![
            rows::row_of(
                Label::new(p, s.call_stats_title),
                rows::segments(p, state.app.call_stats, modes, |mode| {
                    Some(ScreenAction::App(AppAction::SetCallStats(mode)))
                }),
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_expert_mode).note(p, s.desc_expert_mode),
                state.app.offers_statistics(),
                DESKTOP.then_some(ScreenAction::App(AppAction::ToggleExpertMode)),
            ),
        ],
    )
}
