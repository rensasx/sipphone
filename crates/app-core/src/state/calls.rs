//! User-driven call actions: dial, answer, hang up, mute, hold, transfer, call waiting.

use super::*;
use crate::models::line_owns;

/// Ends or pauses the recording of a call; its file stays open until the call ends.
pub(super) fn stop_recording(call_id: u64) -> SipCommand {
    SipCommand::SetRecording {
        call_id,
        sink: None,
        beep: false,
    }
}

impl AppState {
    /// Handles call actions; hands back any action it does not own. What becomes of a call the
    /// engine says itself, with `SipEvent::Calls`.
    pub(super) fn apply_calls(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        let action = self.apply_beginning_and_end(action, out)?;
        let action = self.apply_running_call(action, out)?;
        self.apply_other_calls(action, out)
    }

    /// From the first ring to the end of the call on screen.
    fn apply_beginning_and_end(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::DialTarget {
                number,
                contact_name,
            } => self.begin_outgoing(number, contact_name, false, out),
            AppAction::PickupBlf {
                number,
                contact_name,
            } => {
                // A pickup asks the PBX for a call that rings elsewhere. One that rings here is
                // answered here: the phone cannot dial while it rings, and has nothing to ask for.
                if let Some(answer) = self.answer_here(&number) {
                    return self.apply_calls(answer, out);
                }
                self.begin_outgoing(number, contact_name, true, out);
            }
            AppAction::CallStarted(id) => {
                if matches!(self.call_state, CallState::Dialing { .. }) {
                    self.call_id = Some(id);
                }
            }
            AppAction::CallStartFailed(reason) => {
                if matches!(self.call_state, CallState::Dialing { .. }) {
                    self.finish_current(CallEnd::Failed(reason), out);
                }
            }
            AppAction::AcceptCall => {
                if self.call_state.is_incoming()
                    && let Some(call_id) = self.call_id
                {
                    let audio = self.audio_choice();
                    out.push(Effect::engine(SipCommand::Answer { call_id, audio }));
                }
            }
            AppAction::SilenceIncoming => {
                if let CallState::Incoming { silenced, .. } = &mut self.call_state {
                    *silenced = true;
                }
            }
            AppAction::HangupCall => {
                if let Some(call_id) = self.call_id {
                    out.push(Effect::engine(if self.call_state.is_incoming() {
                        SipCommand::Reject { call_id }
                    } else if self.joined(call_id) {
                        SipCommand::HangupConference { call_id }
                    } else {
                        SipCommand::Hangup { call_id }
                    }));
                }
                self.finish_current(CallEnd::LocalHangup, out);
            }
            other => return Some(other),
        }
        None
    }

    /// What the user does with the running call on screen, and its clock and note.
    fn apply_running_call(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::TickCall => {
                let others = self.other_calls.iter_mut().map(|call| &mut call.state);
                for secs in others
                    .chain([&mut self.call_state])
                    .filter_map(CallState::elapsed_mut)
                {
                    *secs += 1;
                }
            }
            AppAction::ActiveCallNoteChanged(val) => {
                self.active_call_note = val;
            }
            AppAction::SendDtmf(digit) => {
                self.tell_active(out, |call_id| SipCommand::SendDtmf { call_id, digit });
            }
            AppAction::ToggleMute => {
                if let CallState::Active { muted, .. } = self.call_state {
                    let muted = !muted;
                    self.tell_active(out, |call_id| SipCommand::SetMute { call_id, muted });
                }
            }
            AppAction::ToggleSpeakerphone => {
                if self.active_call().is_some()
                    && (self.speakerphone.available || self.speakerphone.active)
                {
                    let on = !self.speakerphone.active;
                    self.call_notice = None;
                    out.push(Effect::engine(SipCommand::SetSpeakerphone { on }));
                }
            }
            AppAction::ToggleHold => {
                if let CallState::Active { on_hold, .. } = self.call_state {
                    let held = !on_hold;
                    self.tell_active(out, |call_id| SipCommand::SetHold { call_id, held });
                }
            }
            AppAction::ExecuteTransfer(target) => {
                if self.active_call().is_some() && !target.trim().is_empty() {
                    self.call_notice = None;
                    self.tell_active(out, |call_id| SipCommand::Transfer { call_id, target });
                }
            }
            AppAction::CompleteTransfer(target_call_id) => {
                if self.active_call().is_some() {
                    self.call_notice = None;
                    self.tell_active(out, |call_id| SipCommand::AttendedTransfer {
                        call_id,
                        target_call_id,
                    });
                }
            }
            AppAction::ParkCall => {
                if self.active_call().is_some() {
                    self.call_notice = None;
                    self.tell_active(out, |call_id| SipCommand::Park { call_id });
                }
            }
            AppAction::StartConference => {
                self.tell_active(out, |call_id| SipCommand::Conference { call_id });
            }
            AppAction::ToggleRecording => self.toggle_recording(out),
            AppAction::StartAddCall => {
                self.tell_active(out, |call_id| SipCommand::SetHold {
                    call_id,
                    held: true,
                });
                self.start_add_call();
            }
            other => return Some(other),
        }
        None
    }

    /// The waiting call, the ones on hold and the participants of a conference.
    fn apply_other_calls(&mut self, action: AppAction, out: &mut Vec<Effect>) -> Option<AppAction> {
        match action {
            AppAction::AnswerWaiting => {
                if let Some(call_id) = self.waiting_call().map(|call| call.call_id) {
                    let audio = self.audio_choice();
                    out.push(Effect::engine(SipCommand::Answer { call_id, audio }));
                }
                self.adding_call = false;
                self.arrange_calls();
            }
            AppAction::RejectWaiting => {
                if let Some(call_id) = self.waiting_call().map(|call| call.call_id) {
                    out.push(Effect::engine(SipCommand::Reject { call_id }));
                    self.finish_call(call_id, CallEnd::LocalHangup, out);
                }
            }
            AppAction::SwitchCall(call_id) => {
                let held = false;
                out.push(Effect::engine(SipCommand::SetHold { call_id, held }));
                self.adding_call = false;
                self.arrange_calls();
            }
            AppAction::ToggleSilenced(call_id) => {
                if let Some(status) = self.call_status(call_id) {
                    let silenced = !status.silenced;
                    out.push(Effect::engine(SipCommand::SetSilenced {
                        call_id,
                        silenced,
                    }));
                }
            }
            AppAction::ToggleDeafened(call_id) => {
                if let Some(status) = self.call_status(call_id) {
                    let deafened = !status.deafened;
                    out.push(Effect::engine(SipCommand::SetDeafened {
                        call_id,
                        deafened,
                    }));
                }
            }
            AppAction::HangupParticipant(call_id) => {
                out.push(Effect::engine(SipCommand::Hangup { call_id }));
            }
            other => return Some(other),
        }
        None
    }

    /// The call on screen, once it is answered.
    pub(super) fn active_call(&self) -> Option<u64> {
        let active = matches!(self.call_state, CallState::Active { .. });
        self.call_id.filter(|_| active)
    }

    fn tell_active(&self, out: &mut Vec<Effect>, command: impl FnOnce(u64) -> SipCommand) {
        out.extend(self.active_call().map(command).map(Effect::engine));
    }

    /// Starts, pauses or resumes recording the call on screen. A call has one file, completed
    /// when the call ends. The recording of a conference belongs to the first call in it.
    fn toggle_recording(&self, out: &mut Vec<Effect>) {
        if self.active_call().is_none() {
            return;
        }
        if self.is_recording() {
            let recorded = self.recorded_calls().into_iter();
            out.extend(recorded.map(stop_recording).map(Effect::engine));
        } else {
            out.extend(self.call_to_record().map(Effect::Record));
        }
    }

    /// Rings once more while a call rings that was not silenced, on screen or behind it.
    pub(super) fn ring(&self, out: &mut Vec<Effect>) {
        let waiting = self.waiting_call();
        if self.rings_aloud() || waiting.is_some_and(|call| self.is_loud(call.line_id, &call.state))
        {
            out.push(Effect::Play(Sound::Ringtone));
        }
    }

    /// A call to this address rings in this very phone and can be answered here.
    pub fn rings_here(&self, address: &str) -> bool {
        self.answer_here(address).is_some()
    }

    /// What answers the call that rings here at this address, if one does.
    fn answer_here(&self, address: &str) -> Option<AppAction> {
        let owns = |line: Option<&SipLine>| line.is_some_and(|line| line_owns(line, address));
        if self.call_state.is_incoming() && owns(self.line_of_call()) {
            return Some(AppAction::AcceptCall);
        }
        let waiting = self.waiting_call()?;
        owns(self.line_of_entry(waiting)).then_some(AppAction::AnswerWaiting)
    }

    /// Starts an outgoing call on the selected line.
    fn begin_outgoing(
        &mut self,
        number: String,
        contact_name: Option<String>,
        pickup: bool,
        out: &mut Vec<Effect>,
    ) {
        if !matches!(self.call_state, CallState::Idle) {
            return;
        }
        let contact_name = contact_name.or_else(|| self.resolve_contact_name(&number));
        self.call_notice = None;
        self.call_id = None;
        self.call_line = self.current_line().map(|l| l.id);
        self.adding_call = false;
        self.call_state = CallState::Dialing {
            number: number.clone(),
            contact_name,
            elapsed_secs: 0,
            ringing: false,
        };
        out.push(Effect::Dial { number, pickup });
    }

    /// Opens the dialer for a second call; the current one goes on hold behind it.
    fn start_add_call(&mut self) {
        if !matches!(self.call_state, CallState::Active { .. }) {
            return;
        }
        self.send_to_back();
        self.adding_call = true;
    }

    /// Moves the call on screen behind the others.
    fn send_to_back(&mut self) {
        if let Some(call_id) = self.call_id.take() {
            self.other_calls.push(CallEntry {
                call_id,
                line_id: self.call_line.take(),
                state: std::mem::take(&mut self.call_state),
            });
        }
        self.transferring_to = None;
    }

    /// Makes the screen show what the engine last said about its calls. Safe to repeat.
    pub(super) fn arrange_calls(&mut self) {
        let on_screen = self
            .call_id
            .map(|call_id| (call_id, &mut self.call_state))
            .into_iter();
        let behind = self
            .other_calls
            .iter_mut()
            .map(|call| (call.call_id, &mut call.state));
        for (call_id, state) in on_screen.chain(behind) {
            if let CallState::Active { muted, on_hold, .. } = state
                && let Some(status) = self.engine_calls.get(call_id)
            {
                *muted = status.muted;
                *on_hold = status.held;
            }
        }

        self.adding_call &= !self.other_calls.is_empty();
        // A call that was just dialed is on its way to the engine, which knows the older ones only.
        let just_dialed = matches!(self.call_state, CallState::Dialing { .. })
            && self
                .call_id
                .is_none_or(|id| self.engine_calls.get(id).is_none());
        if self.adding_call || just_dialed || self.call_id == self.engine_calls.current {
            return;
        }
        let current = self.engine_calls.current;
        let Some(at) = self
            .other_calls
            .iter()
            .position(|call| Some(call.call_id) == current)
        else {
            return;
        };
        let next = self.other_calls.remove(at);
        self.send_to_back();
        self.call_id = Some(next.call_id);
        self.call_line = next.line_id;
        self.call_state = next.state;
    }

    pub(super) fn resolve_contact_name(&self, number: &str) -> Option<String> {
        self.contacts
            .iter()
            .find(|c| {
                c.number.eq_ignore_ascii_case(number)
                    || c.number
                        .split('@')
                        .next()
                        .is_some_and(|user| user.eq_ignore_ascii_case(number))
            })
            .map(|c| c.name.clone())
    }
}
