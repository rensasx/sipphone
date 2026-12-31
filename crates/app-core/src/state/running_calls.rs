//! What the calls of the engine come to on screen: which waits, which are joined, which are recorded.

use super::*;

impl AppState {
    /// The waiting call, if one is currently ringing beside the call on screen.
    pub fn waiting_call(&self) -> Option<&CallEntry> {
        self.other_calls.iter().find(|c| c.state.is_incoming())
    }

    /// Calls currently on hold behind the call on screen.
    pub fn held_calls(&self) -> impl Iterator<Item = &CallEntry> {
        self.other_calls.iter().filter(|c| !c.state.is_incoming())
    }

    /// Everybody in the conference, in the order they were called; empty without one.
    pub fn participants(&self) -> impl Iterator<Item = Participant<'_>> {
        let joined = self.engine_calls.calls.iter().filter(|c| c.conference);
        joined.filter_map(|status| {
            let (state, line) = if self.call_id == Some(status.call_id) {
                (&self.call_state, self.line_of_call())
            } else {
                let mut others = self.other_calls.iter();
                let call = others.find(|call| call.call_id == status.call_id)?;
                (&call.state, self.line_of_entry(call))
            };
            Some(Participant {
                call_id: status.call_id,
                state,
                line,
                silenced: status.silenced,
                deafened: status.deafened,
                organizer: status.organizer,
            })
        })
    }

    /// What the engine last said about a call.
    pub(crate) fn call_status(&self, call_id: u64) -> Option<&CallStatus> {
        self.engine_calls.get(call_id)
    }

    pub(super) fn joined(&self, call_id: u64) -> bool {
        self.call_status(call_id).is_some_and(|c| c.conference)
    }

    /// The call on screen is a conference.
    pub fn in_conference(&self) -> bool {
        self.call_id.is_some_and(|call_id| self.joined(call_id))
    }

    /// There are calls on hold that a conference with the call on screen would take in.
    pub fn can_start_conference(&self) -> bool {
        self.engine_calls.can_join && self.call_id == self.engine_calls.current
    }

    /// The call that was on screen before the dialer was opened for another one.
    pub fn call_to_return_to(&self) -> Option<u64> {
        let current = self.engine_calls.current?;
        let idle = matches!(self.call_state, CallState::Idle);
        let held = self.held_calls().any(|call| call.call_id == current);
        (idle && held).then_some(current)
    }

    /// The calls on hold by themselves, not as a part of the conference.
    pub fn held_alone(&self) -> impl Iterator<Item = &CallEntry> {
        self.held_calls().filter(|call| !self.joined(call.call_id))
    }

    /// The call on screen, or everybody in the conference on screen, the first one first.
    pub(super) fn calls_on_screen(&self) -> impl Iterator<Item = &CallStatus> {
        let together = self.in_conference();
        let calls = self.engine_calls.calls.iter();
        calls
            .filter(move |call| (together && call.conference) || self.call_id == Some(call.call_id))
    }

    /// The call a new recording belongs to: in a conference the first one of it.
    pub(crate) fn call_to_record(&self) -> Option<u64> {
        let first = self.calls_on_screen().next().map(|call| call.call_id);
        first.or(self.call_id)
    }

    /// The calls on screen that are being recorded.
    pub(crate) fn recorded_calls(&self) -> Vec<u64> {
        let recorded = self.calls_on_screen().filter(|call| call.recording);
        recorded.map(|call| call.call_id).collect()
    }

    /// True while the call, or the conference, on screen is being recorded.
    pub fn is_recording(&self) -> bool {
        self.calls_on_screen().any(|call| call.recording)
    }

    /// True while a call, on screen or behind it, has a running clock.
    pub fn has_running_call(&self) -> bool {
        !matches!(
            self.call_state,
            CallState::Idle | CallState::Incoming { .. }
        ) || self.held_calls().next().is_some()
    }

    /// The call on screen has just ended and the engine is about to say which one follows.
    pub fn is_between_calls(&self) -> bool {
        matches!(self.call_state, CallState::Idle)
            && !self.adding_call
            && !self.other_calls.is_empty()
    }
}
