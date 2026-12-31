//! What the state does with the user's actions and the engine's reports.

mod actions;
mod calls;
mod contacts;
mod dnd;
mod lines;
mod several_calls;
mod statistics;
mod status;

use super::*;
use sip_core::{CallStatus, Reach};

fn call_event(state: &mut AppState, call_id: u64, event: CallEvent) {
    state.apply(AppAction::SipEvent(SipEvent::Call { call_id, event }));
}

fn incoming(state: &mut AppState, call_id: u64) {
    let event = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: String::from("102"),
        name: None,
        diverted_from: None,
    };
    call_event(state, call_id, event);
    calls(state, Some(call_id), &[call_id]);
}

/// The engine's report: `current` and, on hold behind it, the other calls of `ids`.
fn calls(state: &mut AppState, current: Option<u64>, ids: &[u64]) {
    let calls = ids.iter().map(|&call_id| CallStatus {
        call_id,
        held: Some(call_id) != current,
        muted: false,
        recording: false,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    });
    report(state, current, calls.collect());
}

fn report(state: &mut AppState, current: Option<u64>, calls: Vec<CallStatus>) {
    state.apply(AppAction::SipEvent(SipEvent::Calls(CallsState {
        current,
        can_join: false,
        calls,
    })));
}

fn answered_incoming(state: &mut AppState) {
    incoming(state, 1);
    state.apply(AppAction::AcceptCall);
    call_event(state, 1, CallEvent::Answered);
}

fn dial(state: &mut AppState, number: &str) {
    state.apply(AppAction::DialTarget {
        number: number.to_owned(),
        contact_name: None,
    });
}

fn dialing(state: &mut AppState, call_id: u64) {
    dial(state, "1");
    state.apply(AppAction::CallStarted(call_id));
    calls(state, Some(call_id), &[call_id]);
}

fn state_with_line() -> AppState {
    let mut state = AppState::new();
    state
        .lines
        .push(SipLine::new_template(LineId::from_u128(1), 1));
    state
}

fn registration(line_id: LineId, state: RegistrationState) -> AppAction {
    AppAction::SipEvent(SipEvent::Registration { line_id, state })
}

fn state_with_contact(number: &str, blf: bool) -> AppState {
    let mut state = AppState::new();
    state.contacts.push(Contact {
        id: 7,
        name: String::from("Dev"),
        role: String::from("Test account"),
        number: number.to_owned(),
        favorite: true,
        rings_in_dnd: false,
        locked: false,
        blf_subscribe: blf,
        presence: Presence::Busy,
        presence_since: None,
        blf_note: None,
        reach: Reach::default(),
        status: None,
        own: None,
        from_pbx: false,
        listed: false,
    });
    state
}
