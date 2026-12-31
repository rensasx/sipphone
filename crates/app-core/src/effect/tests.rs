//! What follows from an action where the calls before it matter. What follows from each action by
//! itself is in `runtime/follows/`.

use super::*;
use crate::models::{BackupSelection, CallState, ExportBundle, Notice, SipLine};
use crate::state::{AppAction, AppState};
use sip_core::{CallEnd, CallEvent, CallStatus, CallsState, SipEvent};

fn status(call_id: u64, recording: bool) -> CallStatus {
    CallStatus {
        call_id,
        held: false,
        muted: false,
        recording,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    }
}

/// The engine says that `current` is on screen now, and that there are `calls`.
fn report(state: &mut AppState, current: u64, calls: &[CallStatus]) -> Vec<Effect> {
    state.apply(AppAction::SipEvent(SipEvent::Calls(CallsState {
        current: Some(current),
        can_join: false,
        calls: calls.to_vec(),
    })))
}

fn event(state: &mut AppState, call_id: u64, event: CallEvent) -> Vec<Effect> {
    state.apply(AppAction::SipEvent(SipEvent::Call { call_id, event }))
}

fn dial(state: &mut AppState, call_id: u64) -> Vec<Effect> {
    let effects = state.apply(AppAction::DialTarget {
        number: String::from("101"),
        contact_name: None,
    });
    drop(state.apply(AppAction::CallStarted(call_id)));
    effects
}

fn rings(state: &mut AppState, call_id: u64) -> Vec<Effect> {
    let incoming = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: format!("20{call_id}"),
        name: None,
        diverted_from: None,
    };
    event(state, call_id, incoming)
}

/// Call 1 is on screen and answered, call 2 rings behind it.
fn talking_and_waiting() -> AppState {
    let mut state = AppState::new();
    drop(dial(&mut state, 1));
    drop(event(&mut state, 1, CallEvent::Answered));
    drop(report(&mut state, 1, &[status(1, false)]));
    drop(rings(&mut state, 2));
    state
}

fn commands(effects: &[Effect]) -> Vec<&SipCommand> {
    let mut found = Vec::new();
    for effect in effects {
        if let Effect::Engine(command) = effect {
            found.push(&**command);
        }
    }
    found
}

fn stored(effects: &[Effect]) -> Vec<Vec<Option<u64>>> {
    let calls = |effect: &Effect| match effect {
        Effect::Run(JobKind::StoreCalls(calls)) => {
            Some(calls.iter().map(|call| call.call_id).collect())
        }
        _ => None,
    };
    effects.iter().filter_map(calls).collect()
}

fn completed(effects: &[Effect]) -> Vec<u64> {
    let call = |effect: &Effect| match effect {
        Effect::CompleteRecording(call_id) => Some(*call_id),
        _ => None,
    };
    effects.iter().filter_map(call).collect()
}

fn dials(effects: &[Effect]) -> bool {
    let dial = |effect: &Effect| matches!(effect, Effect::Dial { .. });
    effects.iter().any(dial)
}

#[test]
fn a_call_that_comes_back_on_screen_is_not_dialed_again() {
    let mut state = AppState::new();
    assert!(dials(&dial(&mut state, 1)));
    drop(report(&mut state, 1, &[status(1, false)]));
    drop(rings(&mut state, 2));
    drop(report(&mut state, 2, &[status(1, false), status(2, false)]));
    assert!(state.call_state.is_incoming());
    drop(event(
        &mut state,
        2,
        CallEvent::Ended(CallEnd::RemoteHangup),
    ));

    let back = report(&mut state, 1, &[status(1, false)]);
    assert!(matches!(state.call_state, CallState::Dialing { .. }));
    assert!(back.is_empty(), "{back:?}");
}

#[test]
fn nothing_is_dialed_while_there_is_a_call_on_screen() {
    let mut state = talking_and_waiting();
    assert!(!dials(&dial(&mut state, 3)));
}

#[test]
fn an_empty_transfer_goes_nowhere() {
    let mut state = talking_and_waiting();
    let effects = state.apply(AppAction::ExecuteTransfer(String::from("  ")));
    assert!(effects.is_empty(), "{effects:?}");
    let effects = state.apply(AppAction::ExecuteTransfer(String::from("103")));
    assert!(matches!(
        commands(&effects)[..],
        [SipCommand::Transfer { call_id: 1, target }] if target == "103"
    ));
}

/// However a call ends, its recording is complete and it is written into the history.
#[test]
fn every_end_of_a_call_completes_its_recording_and_stores_it() {
    let ends = [
        (AppAction::HangupCall, vec![1]),
        (AppAction::RejectWaiting, vec![2]),
        (
            AppAction::SipEvent(SipEvent::Call {
                call_id: 1,
                event: CallEvent::Ended(CallEnd::RemoteHangup),
            }),
            vec![1],
        ),
        (
            AppAction::SipEvent(SipEvent::Call {
                call_id: 2,
                event: CallEvent::Ended(CallEnd::Missed),
            }),
            vec![2],
        ),
        (
            AppAction::SipEvent(SipEvent::Stopped {
                reason: String::from("gone"),
            }),
            vec![2, 1],
        ),
    ];
    for (end, calls) in ends {
        let effects = talking_and_waiting().apply(end.clone());
        assert_eq!(completed(&effects), calls, "{end:?}");
        // One job for all of them: two could write the calls in the other order.
        let expected: Vec<_> = calls.into_iter().map(Some).collect();
        assert_eq!(stored(&effects), [expected], "{end:?}");
    }
}

/// The file may be complete before the call has its row in `calls.db`.
#[test]
fn the_row_of_a_call_gets_the_recording_that_was_there_first() {
    let mut state = talking_and_waiting();
    drop(state.apply(AppAction::HangupCall));
    let local_id = state.history[0].id;
    drop(state.apply(AppAction::RecordingSaved {
        call_id: 1,
        path: String::from("/tmp/1.wav"),
    }));
    let effects = state.apply(AppAction::CallStored {
        local_id,
        stored_id: 77,
    });
    assert!(
        matches!(
            &effects[..],
            [
                Effect::Run(JobKind::StoreRecordingPath { stored_id: 77, path }),
                Effect::Run(JobKind::MeasureCallsDb),
            ] if path == "/tmp/1.wav"
        ),
        "{effects:?}"
    );
}

#[test]
fn a_recording_is_paused_without_completing_its_file() {
    let mut state = talking_and_waiting();
    let effects = state.apply(AppAction::ToggleRecording);
    assert!(
        matches!(effects[..], [Effect::Record(1)]),
        "{effects:?}: the engine says when it runs"
    );
    drop(report(&mut state, 1, &[status(1, true), status(2, false)]));
    let effects = state.apply(AppAction::ToggleRecording);
    assert!(completed(&effects).is_empty());
    assert!(matches!(
        commands(&effects)[..],
        [SipCommand::SetRecording {
            call_id: 1,
            sink: None,
            ..
        }]
    ));
}

#[test]
fn nothing_rings_while_the_user_does_not_want_to_be_disturbed() {
    let mut state = AppState::new();
    drop(state.apply(AppAction::ToggleDnd));
    assert!(rings(&mut state, 1).is_empty());
    drop(state.apply(AppAction::ToggleDnd));
    let effects = state.apply(AppAction::Ring);
    assert!(matches!(effects[..], [Effect::Play(Sound::Ringtone)]));
}

#[test]
fn an_import_registers_the_lines_of_the_backup_and_names_the_ones_before() {
    let line = |id: u128| SipLine::new_template(LineId::from_u128(id), 1);
    let mut state = AppState::new();
    state.lines = vec![line(1), line(2)];
    let bundle = ExportBundle {
        lines: Some(vec![line(3)]),
        ..ExportBundle::default()
    };
    let effects = state.apply(AppAction::BundleImported {
        bundle: Box::new(bundle),
        selection: BackupSelection::default(),
    });
    let before = effects.iter().find_map(|effect| match effect {
        Effect::RegisterAll { previous } => Some(previous.clone()),
        _ => None,
    });
    assert_eq!(
        before,
        Some(vec![LineId::from_u128(1), LineId::from_u128(2)])
    );
    // Said before the engine is told: a failure there replaces it.
    assert!(matches!(
        state.settings_notice,
        Some(Notice::BackupImported)
    ));
}
