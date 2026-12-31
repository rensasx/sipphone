//! What the engine reports about calls, and how a finished call is filed in the history.

use super::*;
use crate::models::{Callback, callbacks};

/// Jitter in milliseconds and loss in percent.
pub(super) fn summarize(quality: MediaQuality) -> (f64, f64) {
    let expected = quality.received + quality.lost;
    let loss = if expected == 0 {
        0.0
    } else {
        quality.lost as f64 * 100.0 / expected as f64
    };
    (quality.jitter_us as f64 / 1000.0, loss)
}

/// Who the call was with and which way it went; `None` when there was no call.
fn other_side(state: CallState) -> Option<(String, Option<String>, CallDirection)> {
    match state {
        CallState::Idle => None,
        CallState::Dialing {
            number,
            contact_name,
            ..
        } => Some((number, contact_name, CallDirection::Outgoing)),
        CallState::Incoming {
            number,
            contact_name,
            ..
        } => Some((number, contact_name, CallDirection::Missed)),
        CallState::Active {
            number,
            contact_name,
            direction,
            ..
        } => Some((number, contact_name, direction)),
    }
}

/// How a call came to its end.
#[derive(Debug, PartialEq, Eq)]
enum Finish {
    Ended(CallEnd),
    /// It never rang here.
    Refused(Refusal),
}

/// The status and reason for the history, and what the user should be told.
fn outcome(
    finish: Finish,
    answered: bool,
    direction: CallDirection,
) -> (u16, String, Option<String>) {
    let end = match finish {
        Finish::Ended(end) => end,
        Finish::Refused(Refusal::DoNotDisturb) => return (480, "Do Not Disturb".into(), None),
        Finish::Refused(Refusal::Busy) => return (486, "Busy Here".into(), None),
    };
    let (code, reason, notice) = match end {
        CallEnd::LocalHangup | CallEnd::RemoteHangup if answered => (200, "Normal Clearing", None),
        CallEnd::LocalHangup if direction == CallDirection::Missed => (603, "Declined", None),
        CallEnd::LocalHangup => (487, "Cancelled", None),
        CallEnd::RemoteHangup => (487, "Remote ended before answer", None),
        CallEnd::Missed => (487, "Missed", None),
        CallEnd::AnsweredElsewhere => (487, "Answered elsewhere", None),
        CallEnd::Busy => (486, "Busy Here", Some("Busy")),
        CallEnd::Declined => (603, "Declined", Some("Declined by the other side")),
        CallEnd::Failed(why) => {
            let notice = format!("Call failed: {why}");
            return (500, format!("Failed: {why}"), Some(notice));
        }
    };
    (code, reason.to_owned(), notice.map(str::to_owned))
}

/// One job writes all calls that ended at once, so that they keep their order.
fn store_call(entry: CallLogEntry, out: &mut Vec<Effect>) {
    let to_store = out.iter_mut().find_map(|effect| match effect {
        Effect::Run(JobKind::StoreCalls(calls)) => Some(calls),
        _ => None,
    });
    match to_store {
        Some(calls) => calls.push(entry),
        None => out.push(Effect::Run(JobKind::StoreCalls(vec![entry]))),
    }
}

impl AppState {
    pub(super) fn on_call_event(&mut self, call_id: u64, event: CallEvent, out: &mut Vec<Effect>) {
        if let CallEvent::Incoming {
            line_id,
            number,
            name,
            diverted_from,
        } = event
        {
            let contact_name = self.resolve_contact_name(&number).or(name);
            let state = CallState::Incoming {
                number,
                contact_name,
                diverted_from,
                silenced: false,
            };
            self.on_incoming(call_id, line_id, state, out);
            return;
        }
        if let CallEvent::Identity { number, name } = event {
            let name = self.resolve_contact_name(&number).or(name);
            if let Some(state) = self.call_mut(call_id) {
                state.set_other_side(number, name);
            }
            return;
        }
        let on_screen = self.call_id == Some(call_id);
        let Some(state) = self.call_mut(call_id) else {
            tracing::debug!(call_id, "event of a call that is already over");
            return;
        };
        match event {
            CallEvent::Incoming { .. }
            | CallEvent::Identity { .. }
            | CallEvent::LocalRingback(_) => {}
            CallEvent::Ringing => {
                if let CallState::Dialing { ringing, .. } = state {
                    *ringing = true;
                }
            }
            CallEvent::Answered => {
                let (number, contact_name, direction) = match std::mem::take(state) {
                    CallState::Dialing {
                        number,
                        contact_name,
                        ..
                    } => (number, contact_name, CallDirection::Outgoing),
                    CallState::Incoming {
                        number,
                        contact_name,
                        ..
                    } => (number, contact_name, CallDirection::Incoming),
                    other => {
                        *state = other;
                        return;
                    }
                };
                *state = CallState::Active {
                    number,
                    contact_name,
                    direction,
                    elapsed_secs: 0,
                    muted: false,
                    on_hold: false,
                };
                self.arrange_calls();
            }
            CallEvent::Codec(codec) => {
                self.call_codecs.insert(call_id, codec);
            }
            CallEvent::Encrypted(keys) => {
                self.encrypted_calls.insert(call_id, keys);
            }
            CallEvent::Quality(quality) => {
                self.rtp_quality.insert(call_id, quality);
            }
            CallEvent::Statistics(statistics) => {
                // The reports come for every call; only those with a window are shown.
                if let Some(shown) = self.statistics.get_mut(&call_id) {
                    *shown = Some(*statistics);
                }
            }
            CallEvent::TransferProgress { target, status } => {
                if on_screen {
                    self.transferring_to = Some((self.transfer_title(target), status));
                }
            }
            CallEvent::Notice(note) => {
                if on_screen && note.starts_with("transfer") {
                    self.transferring_to = None;
                }
                let line_id = self.line_id_of_call(call_id);
                self.call_notice = Some(CallNotice {
                    line_id,
                    text: note,
                });
            }
            CallEvent::Ended(end) => self.finish_call(call_id, end, out),
        }
    }

    /// A call that the engine has refused goes to the history as missed: the user may call back.
    pub(super) fn on_refused(
        &mut self,
        line_id: LineId,
        (number, name): (String, Option<String>),
        diverted_from: Option<String>,
        why: Refusal,
        out: &mut Vec<Effect>,
    ) {
        let state = CallState::Incoming {
            contact_name: self.resolve_contact_name(&number).or(name),
            number,
            diverted_from,
            silenced: true,
        };
        self.file_call(None, Some(line_id), state, Finish::Refused(why), None, out);
    }

    /// A new call rings behind the others until the engine says that it is the current one.
    fn on_incoming(
        &mut self,
        call_id: u64,
        line_id: LineId,
        state: CallState,
        out: &mut Vec<Effect>,
    ) {
        self.other_calls.push(CallEntry {
            call_id,
            line_id: Some(line_id),
            state,
        });
        self.arrange_calls();
        self.ring(out);
    }

    /// How the target of a transfer is shown: a call by the name or number it is with.
    fn transfer_title(&self, target: TransferTarget) -> String {
        match target {
            TransferTarget::Number(number) => number,
            TransferTarget::Call(call_id) => {
                let call = self.other_calls.iter().find(|c| c.call_id == call_id);
                match (call, &self.transferring_to) {
                    (Some(call), _) => call.state.title().to_owned(),
                    // It may be gone before the last report: what was shown stays.
                    (None, Some((shown, _))) => shown.clone(),
                    (None, None) => String::new(),
                }
            }
        }
    }

    fn line_id_of_call(&self, call_id: u64) -> Option<LineId> {
        if self.call_id == Some(call_id) {
            return self.call_line;
        }
        let call = self.other_calls.iter().find(|call| call.call_id == call_id);
        call.and_then(|call| call.line_id)
    }

    fn call_mut(&mut self, call_id: u64) -> Option<&mut CallState> {
        if self.call_id == Some(call_id) {
            return Some(&mut self.call_state);
        }
        self.other_calls
            .iter_mut()
            .find(|call| call.call_id == call_id)
            .map(|call| &mut call.state)
    }

    /// The engine is gone: nothing it reported is true any more.
    pub(super) fn on_engine_stopped(&mut self, reason: &str, out: &mut Vec<Effect>) {
        for line in self.lines.iter_mut().filter(|line| line.enabled) {
            line.status = LineStatus::Offline;
            line.registration_error = Some(reason.to_owned());
            line.found_transport = None;
        }
        self.engine_calls = CallsState::default();
        let end = CallEnd::Failed(reason.to_owned());
        while let Some(call_id) = self.other_calls.first().map(|call| call.call_id) {
            self.finish_call(call_id, end.clone(), out);
        }
        if !matches!(self.call_state, CallState::Idle) {
            self.finish_current(end, out);
        }
    }

    /// Ends call `call_id`, on screen or behind it, and files it in the history.
    pub(super) fn finish_call(&mut self, call_id: u64, end: CallEnd, out: &mut Vec<Effect>) {
        if self.call_id == Some(call_id) {
            self.finish_current(end, out);
        } else if let Some(at) = self
            .other_calls
            .iter()
            .position(|call| call.call_id == call_id)
        {
            let call = self.other_calls.remove(at);
            let finish = Finish::Ended(end);
            self.file_call(Some(call_id), call.line_id, call.state, finish, None, out);
            self.arrange_calls();
        }
    }

    /// Ends the call on screen, files it in the history and remembers why if it went wrong.
    /// The engine says which call follows.
    pub(super) fn finish_current(&mut self, end: CallEnd, out: &mut Vec<Effect>) {
        let (call_id, line_id) = (self.call_id.take(), self.call_line.take());
        let state = std::mem::take(&mut self.call_state);
        self.transferring_to = None;
        if matches!(state, CallState::Idle) {
            return;
        }
        let note = std::mem::take(&mut self.active_call_note);
        self.call_notice = self
            .file_call(call_id, line_id, state, Finish::Ended(end), Some(note), out)
            .map(|text| CallNotice { line_id, text });
        self.arrange_calls();
    }

    /// Files a call that is over; returns what the user should be told about its end.
    fn file_call(
        &mut self,
        call_id: Option<u64>,
        line_id: Option<LineId>,
        state: CallState,
        finish: Finish,
        note: Option<String>,
        out: &mut Vec<Effect>,
    ) -> Option<String> {
        if let Some(call_id) = call_id {
            self.statistics.remove(&call_id);
            out.push(Effect::CompleteRecording(call_id));
        }
        let duration_secs = match state {
            CallState::Active { elapsed_secs, .. } => Some(elapsed_secs),
            _ => None,
        };
        let (number, contact_name, mut direction) = other_side(state)?;
        if finish == Finish::Ended(CallEnd::AnsweredElsewhere) {
            // Somebody took it, so nobody has to call back.
            direction = CallDirection::Incoming;
        }
        let (sip_status_code, hangup_reason, notice) =
            outcome(finish, duration_secs.is_some(), direction);

        let codec = call_id.and_then(|id| self.call_codecs.remove(&id));
        let encryption = call_id.and_then(|id| self.encrypted_calls.remove(&id));
        let quality = call_id.and_then(|id| self.rtp_quality.remove(&id));
        let (jitter, loss) = quality.map_or((0.0, 0.0), summarize);
        let rtt_ms = quality
            .and_then(|quality| quality.round_trip_us)
            .map_or(0.0, |us| us as f32 / 1000.0);
        let call_line = line_id.and_then(|id| self.lines.iter().find(|l| l.id == id));
        let (line_id, line_label, sip_server, transport) =
            match call_line.or_else(|| self.current_line()) {
                Some(line) => (
                    Some(line.id),
                    line.label.clone(),
                    line.sip_server.clone(),
                    String::from(line.transport_in_use().label()),
                ),
                None => (
                    None,
                    String::from("No Line"),
                    String::new(),
                    String::from("UDP"),
                ),
            };
        let entry = CallLogEntry {
            id: self.next_history_id,
            call_id,
            name_or_number: contact_name.unwrap_or_else(|| number.clone()),
            number,
            direction,
            duration_secs: duration_secs.unwrap_or(0),
            created_epoch: now_epoch_secs(),
            line_id,
            line_label,
            sip_server,
            transport,
            srtp_used: String::from(encryption.map_or("Off", KeyExchange::label)),
            codec: codec.map_or_else(String::new, |codec| String::from(codec.label())),
            sip_status_code,
            hangup_reason,
            jitter_ms: jitter as f32,
            packet_loss_pct: loss as f32,
            rtt_ms,
            // Set by `RecordingSaved` once the file is complete.
            recorded: false,
            recording_exists: false,
            recording_path: None,
            note: note
                .map(|note| note.trim().to_owned())
                .filter(|note| !note.is_empty()),
        };
        store_call(entry.clone(), out);
        self.history.insert(0, entry);
        self.next_history_id += 1;
        notice
    }

    /// The last call of the chosen line.
    pub fn last_call_on_line(&self) -> Option<&CallLogEntry> {
        let line_id = self.current_line()?.id;
        self.history
            .iter()
            .find(|entry| entry.line_id == Some(line_id))
    }

    /// What the last call left to be told, unless it was a call of another line than the chosen one.
    pub fn notice_on_line(&self) -> Option<&str> {
        let notice = self.call_notice.as_ref()?;
        let elsewhere = notice
            .line_id
            .zip(self.current_line())
            .is_some_and(|(line_id, chosen)| line_id != chosen.id);
        (!elsewhere).then_some(notice.text.as_str())
    }

    /// The calls that pass `filter`, the missed ones with their follow-up.
    pub fn history_matching(
        &self,
        filter: HistoryFilter,
    ) -> Vec<(&CallLogEntry, Option<Callback>)> {
        let callbacks = callbacks(&self.history);
        self.history
            .iter()
            .map(|entry| (entry, callbacks.get(&entry.id).copied()))
            .filter(|(entry, callback)| match filter {
                HistoryFilter::All => true,
                HistoryFilter::Missed => entry.direction == CallDirection::Missed,
                HistoryFilter::Unreturned => {
                    entry.direction == CallDirection::Missed
                        && !callback.is_some_and(Callback::is_settled)
                }
                HistoryFilter::Outgoing => entry.direction == CallDirection::Outgoing,
                HistoryFilter::Incoming => entry.direction == CallDirection::Incoming,
            })
            .collect()
    }
}
