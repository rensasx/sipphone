//! What can be done with the call: the action tiles, and the panels that take their place.

use iced::Element;
use iced::widget::{column, row, text_input};

use super::controls::{action_tile, call_button};
use super::transfer;
use crate::screen::{InCallPanel, ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons::IconKind;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::dialer;
use app_core::{AppAction, CallState, SpeakerphoneState};

/// Between the tiles, also from one row to the next.
const TILE_GAP: f32 = 8.0;

/// What stands between the caller and the buttons that answer or end the call.
pub(super) fn middle<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Option<Element<'a, ScreenAction>> {
    match &state.app.call_state {
        CallState::Idle | CallState::Dialing { .. } => None,
        CallState::Incoming { silenced, .. } => {
            let silence = ScreenAction::App(AppAction::SilenceIncoming);
            let icon = IconKind::BellOff;
            Some(action_tile(p, icon, s.ctrl_silence, *silenced, silence))
        }
        CallState::Active { muted, on_hold, .. } => Some(match state.screen.in_call_panel {
            InCallPanel::Keypad => keypad(state, (*muted, *on_hold), s, p),
            InCallPanel::Transfer => transfer::panel(state, s, p),
            InCallPanel::Actions => column![
                audio_row(state, *muted, s, p),
                call_row(state, *on_hold, s, p),
                extras_row(state, s, p),
                note_field(state, s, p),
            ]
            .spacing(TILE_GAP)
            .into(),
        }),
    }
}

/// The digits, and under them the way back between the two controls a menu of a PBX needs most.
fn keypad<'a>(
    state: ViewState<'a>,
    (muted, on_hold): (bool, bool),
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let back = ScreenAction::SetInCallPanel(InCallPanel::Actions);
    let (letters, pressed) = (state.app.show_keypad_letters, state.screen.pressed_key);
    column![
        dialer::keypad_grid(p, true, letters, pressed),
        row![
            mute_tile(muted, s, p),
            action_tile(p, IconKind::Keypad, s.ctrl_hide_keypad, true, back),
            hold_tile(on_hold, s, p),
        ]
        .spacing(dialer::COMPACT_KEY_GAP),
    ]
    .spacing(TILE_GAP)
    .into()
}

fn mute_tile<'a>(muted: bool, s: &'static Strings, p: Palette) -> Element<'a, ScreenAction> {
    let (icon, label) = if muted {
        (IconKind::MicOff, s.ctrl_unmute)
    } else {
        (IconKind::Mic, s.ctrl_mute)
    };
    let toggle = ScreenAction::App(AppAction::ToggleMute);
    action_tile(p, icon, label, muted, toggle)
}

fn hold_tile<'a>(on_hold: bool, s: &'static Strings, p: Palette) -> Element<'a, ScreenAction> {
    let (icon, label) = if on_hold {
        (IconKind::Play, s.ctrl_resume)
    } else {
        (IconKind::Pause, s.ctrl_hold)
    };
    let toggle = ScreenAction::App(AppAction::ToggleHold);
    action_tile(p, icon, label, on_hold, toggle)
}

fn speaker_tile(
    speakerphone: SpeakerphoneState,
    s: &'static Strings,
    p: Palette,
) -> Element<'static, ScreenAction> {
    let action = (speakerphone.available || speakerphone.active)
        .then_some(ScreenAction::App(AppAction::ToggleSpeakerphone));
    let tooltip = if speakerphone.active {
        s.tip_speaker_off
    } else if speakerphone.available {
        s.tip_speaker_on
    } else {
        s.tip_speaker_unavailable
    };
    theme::with_tooltip(
        p,
        action_tile(
            p,
            IconKind::Speaker,
            s.ctrl_speaker,
            speakerphone.active,
            action,
        ),
        tooltip,
    )
}

fn audio_row<'a>(
    state: ViewState<'a>,
    muted: bool,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let keypad = ScreenAction::SetInCallPanel(InCallPanel::Keypad);
    let waiting = action_tile(
        p,
        IconKind::Bell,
        s.call_waiting_short,
        state.app.call_waiting_now,
        ScreenAction::App(AppAction::ToggleCallWaitingNow),
    );
    row![
        mute_tile(muted, s, p),
        action_tile(p, IconKind::Keypad, s.ctrl_keypad, false, keypad),
        speaker_tile(state.app.speakerphone, s, p),
        theme::with_tooltip(p, waiting, s.tip_call_waiting),
    ]
    .spacing(TILE_GAP)
    .into()
}

fn call_row<'a>(
    state: ViewState<'a>,
    on_hold: bool,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let in_conference = state.app.in_conference();
    // Which participant would it be?
    let transfer = (!in_conference).then_some(ScreenAction::SetInCallPanel(InCallPanel::Transfer));
    let join = ScreenAction::App(AppAction::StartConference);
    let conference = action_tile(
        p,
        IconKind::Users,
        s.ctrl_conference,
        in_conference,
        state.app.can_start_conference().then_some(join),
    );
    let add_call = ScreenAction::App(AppAction::StartAddCall);
    row![
        hold_tile(on_hold, s, p),
        action_tile(p, IconKind::Transfer, s.ctrl_transfer, false, transfer),
        action_tile(p, IconKind::Plus, s.ctrl_add_call, false, add_call),
        theme::with_tooltip(p, conference, s.tip_conference),
    ]
    .spacing(TILE_GAP)
    .into()
}

/// Recording and parking, and the statistics window for those who want it.
fn extras_row<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let recording = state.app.is_recording();
    let label = if recording {
        s.ctrl_stop_record
    } else {
        s.ctrl_record
    };
    let record = ScreenAction::App(AppAction::ToggleRecording);
    let park = ScreenAction::App(AppAction::ParkCall);
    let park = (!state.app.in_conference()).then_some(park);
    let tiles = row![
        action_tile(p, IconKind::Record, label, recording, record),
        action_tile(p, IconKind::Clock, s.ctrl_park, false, park),
    ]
    .spacing(TILE_GAP);
    if !state.app.offers_statistics() {
        return tiles.into();
    }
    tiles
        .push(action_tile(
            p,
            IconKind::Activity,
            s.ctrl_statistics,
            state.app.shows_statistics(),
            ScreenAction::App(AppAction::ToggleStatistics),
        ))
        .into()
}

fn note_field<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    text_input(s.call_note_placeholder, &state.app.active_call_note)
        .on_input(|value| ScreenAction::App(AppAction::ActiveCallNoteChanged(value)))
        .padding([7, 10])
        .size(11)
        .style(theme::input_style(p))
        .into()
}

/// Answer and decline while it rings, hang up otherwise.
pub(super) fn bottom<'a>(
    state: ViewState<'a>,
    s: &'static Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let end = |label| {
        let hang_up = ScreenAction::App(AppAction::HangupCall);
        call_button(IconKind::PhoneOff, label, p.danger, hang_up)
    };
    if !matches!(state.app.call_state, CallState::Incoming { .. }) {
        return end(s.hangup_btn);
    }
    let accept = ScreenAction::App(AppAction::AcceptCall);
    row![
        call_button(IconKind::Phone, s.accept_btn, p.success, accept),
        end(s.decline_btn),
    ]
    .spacing(10)
    .into()
}
