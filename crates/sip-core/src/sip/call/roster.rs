//! The engine's one record of its calls: which is current, held, muted or recorded.
//!
//! Every change goes through the [`Roster`] and is reported as `SipEvent::Calls`. A call task
//! never decides these things: it is told that something changed and reads what it should do.

mod activity;
mod conference;

pub(in crate::sip) use activity::{Activity, LineActivity};
pub(in crate::sip) use conference::Ends;

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use super::helpers::lock;
use super::{Action, Control, ReplacesInfo};
use crate::contract::EventSender;
use crate::{
    AudioChoice, CallEnd, CallEvent, CallStatus, CallsState, DoNotDisturb, LineId, RecordingSink,
    Refusal, SipEvent, UserStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Our INVITE is on its way or ringing at the far end.
    Dialing,
    /// Rings here; nobody answered it yet.
    Ringing,
    /// The user answered it; its media is being set up.
    Answering,
    Established,
}

#[derive(Debug)]
struct Entry {
    id: u64,
    phase: Phase,
    held: bool,
    muted: bool,
    /// Where the recording goes, while there is one.
    recording: Option<RecordingSink>,
    /// Part of the conference. There is at most one, and it has at least two calls.
    conference: bool,
    /// Nobody hears this participant of the conference.
    silenced: bool,
    /// This participant of the conference hears nobody.
    deafened: bool,
    /// Which numbers the call is between, once that is known.
    ends: Option<Ends>,
    /// The shell knows about the call, so it may be reported.
    announced: bool,
    /// It is never answered automatically.
    only_rings: bool,
    control: UnboundedSender<Control>,
    replaces: Option<ReplacesInfo>,
}

impl Entry {
    fn tell(&self, control: Control) {
        if self.control.send(control).is_err() {
            tracing::debug!(call_id = self.id, "call control ignored: the call is gone");
        }
    }
}

/// What a call should be doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::sip) struct Wanted {
    pub held: bool,
    /// The microphone is silent, because the user muted it or because the call is on hold.
    pub silent: bool,
    /// It hears the other calls of the conference, and they hear it.
    pub conference: bool,
    pub silenced: bool,
    pub deafened: bool,
}

#[derive(Debug)]
pub(in crate::sip) struct Roster {
    /// Ordered by when each call was last current; the latest is at the end.
    entries: Vec<Entry>,
    current: Option<u64>,
    reported: CallsState,
    /// Whether a second incoming call may ring while one is running.
    call_waiting: bool,
    /// Which incoming calls are refused.
    do_not_disturb: DoNotDisturb,
    /// When `Some`, a sole incoming call is answered automatically with these devices.
    auto_answer: Option<AudioChoice>,
    max_calls: usize,
    max_conference_calls: usize,
    /// Call tasks still at work, including those of calls that already left.
    working: usize,
    events: EventSender,
    /// What the user says about themselves.
    user_status: Option<UserStatus>,
    /// For those who tell others about us.
    activity: watch::Sender<Activity>,
}

impl Roster {
    pub fn new(max_calls: usize, max_conference_calls: usize, events: EventSender) -> Self {
        Self {
            entries: Vec::new(),
            current: None,
            reported: CallsState::default(),
            call_waiting: false,
            do_not_disturb: DoNotDisturb::default(),
            auto_answer: None,
            max_calls,
            max_conference_calls,
            working: 0,
            events,
            user_status: None,
            activity: watch::Sender::default(),
        }
    }

    pub fn set_call_waiting(&mut self, enabled: bool) {
        self.call_waiting = enabled;
    }

    pub fn set_do_not_disturb(&mut self, dnd: DoNotDisturb) {
        self.do_not_disturb = dnd;
        self.show_activity();
    }

    pub fn set_user_status(&mut self, status: Option<UserStatus>) {
        self.user_status = status;
        self.show_activity();
    }

    pub fn dnd_until(&self, line_id: LineId) -> Option<u64> {
        self.do_not_disturb.until(line_id)
    }

    pub fn activity(&self) -> watch::Receiver<Activity> {
        self.activity.subscribe()
    }

    pub fn set_auto_answer(&mut self, audio: Option<AudioChoice>) {
        self.auto_answer = audio;
    }

    /// No call task is at work any more: every call has said goodbye.
    pub fn is_idle(&self) -> bool {
        self.working == 0
    }

    /// Takes a place for a call we place; it becomes current and the previous one is held.
    pub fn claim_outgoing(&mut self, id: u64, control: UnboundedSender<Control>) -> bool {
        if self.entries.len() >= self.max_calls {
            return false;
        }
        self.add(id, Phase::Dialing, control);
        self.announce(id);
        self.focus(id);
        self.report();
        true
    }

    /// Takes a place for a call that arrived; beside another call only with call waiting on. It is
    /// reported once [`Place::announced`] says that the shell knows about it.
    pub fn claim_incoming(
        &mut self,
        id: u64,
        (line_id, caller): (LineId, &str),
        control: UnboundedSender<Control>,
    ) -> Result<(), Refusal> {
        if self.do_not_disturb.refuses(line_id, caller) {
            return Err(Refusal::DoNotDisturb);
        }
        if self.entries.len() >= self.max_calls || !(self.entries.is_empty() || self.call_waiting) {
            return Err(Refusal::Busy);
        }
        self.add(id, Phase::Ringing, control);
        if self.current.is_none() {
            self.current = Some(id);
        }
        Ok(())
    }

    /// Carries out what the user asked for.
    pub fn apply(&mut self, id: u64, action: Action) {
        let Some(entry) = self.entry(id) else {
            tracing::debug!(call_id = id, "call action ignored: the call is gone");
            return;
        };
        match action {
            Action::Answer(audio) => self.answer_ringing(id, audio, false),
            Action::HangUp => {
                entry.tell(Control::Hangup);
                // The user is done with it now, however long its goodbye takes.
                self.leave(id);
            }
            Action::Hold(true) => {
                for member in self.group(id) {
                    self.hold(member, true);
                }
            }
            Action::Hold(false) => {
                if entry.phase != Phase::Ringing {
                    self.focus(id);
                }
            }
            Action::Mute(muted) => {
                for member in self.group(id) {
                    self.change(member, |entry| entry.muted = muted);
                }
            }
            Action::Conference => self.join(id),
            Action::Silence(silenced) => self.silence(id, silenced),
            Action::Deafen(deafened) => self.deafen(id, deafened),
            Action::HangUpConference => self.hang_up_group(id),
            Action::Record { sink, beep } => {
                if entry.phase == Phase::Established {
                    entry.recording = sink.clone();
                    entry.tell(Control::Record { sink, beep });
                }
            }
            Action::Tell(control) => entry.tell(control),
        }
        self.report();
    }

    /// The call is up. `replaces` lets another call be transferred to it.
    pub fn established(&mut self, id: u64, replaces: Option<ReplacesInfo>) {
        if let Some(entry) = self.entry(id) {
            entry.phase = Phase::Established;
            entry.replaces = replaces;
        }
        // Now it can be joined with the calls on hold.
        self.report();
    }

    pub fn replaces(&self, id: u64) -> Option<ReplacesInfo> {
        let entry = self.entries.iter().find(|entry| entry.id == id)?;
        entry.replaces.clone()
    }

    /// What `id` should be doing; `None` when it is no longer here and only has to end.
    pub fn wanted(&self, id: u64) -> Option<Wanted> {
        let entry = self.entries.iter().find(|entry| entry.id == id)?;
        Some(Wanted {
            held: entry.held,
            silent: entry.muted || entry.held,
            conference: entry.conference && !entry.held,
            silenced: entry.silenced || self.is_echo(entry),
            deafened: entry.deafened,
        })
    }

    /// Asks every call to end but keeps their places until they have; the engine shuts down.
    pub fn end_all(&self) {
        for entry in &self.entries {
            entry.tell(Control::Hangup);
        }
    }

    /// Asks every call to check whether `line` now reaches its server from another address.
    pub fn relocate(&self, line: LineId) {
        for entry in &self.entries {
            entry.tell(Control::Relocate(line));
        }
    }

    /// Takes a call out. If it was current, the call that was current before it resumes; with
    /// none, the longest ringing one becomes current.
    pub fn leave(&mut self, id: u64) {
        let Some(at) = self.entries.iter().position(|entry| entry.id == id) else {
            return;
        };
        let left = self.entries.remove(at);
        let rest = self.leave_conference(&left);
        if self.current == Some(id) {
            self.current = None;
            let resumed = self.entries.iter().rfind(|e| e.phase != Phase::Ringing);
            if let Some(&next) = rest.last().filter(|_| left.conference) {
                // The conference goes on as it was, on hold or not.
                if left.held {
                    self.current = Some(next);
                } else {
                    self.focus(next);
                }
            } else if let Some(next) = resumed.map(|entry| entry.id) {
                self.focus(next);
            } else {
                self.current = self.entries.iter().map(|entry| entry.id).min();
            }
        }
        self.report();
    }

    /// The call is never answered automatically: nothing proves that the PBX has sent it.
    pub fn only_ring(&mut self, id: u64) {
        if let Some(entry) = self.entry(id) {
            entry.only_rings = true;
        }
    }

    fn answer_ringing(&mut self, id: u64, audio: AudioChoice, beep: bool) {
        if let Some(entry) = self.entry(id)
            && entry.phase == Phase::Ringing
        {
            entry.phase = Phase::Answering;
            entry.tell(Control::Answer { audio, beep });
            self.focus(id);
        }
    }

    fn announce(&mut self, id: u64) {
        let sole = self.entries.len() == 1;
        if let Some(entry) = self.entry(id) {
            entry.announced = true;
            if sole
                && entry.phase == Phase::Ringing
                && !entry.only_rings
                && let Some(audio) = self.auto_answer.clone()
            {
                self.answer_ringing(id, audio, true);
            }
        }
    }

    fn add(&mut self, id: u64, phase: Phase, control: UnboundedSender<Control>) {
        self.working += 1;
        self.entries.push(Entry {
            id,
            phase,
            held: false,
            muted: false,
            recording: None,
            conference: false,
            silenced: false,
            deafened: false,
            ends: None,
            announced: false,
            only_rings: false,
            control,
            replaces: None,
        });
    }

    fn entry(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    /// Changes a call and has it look at what it should be doing now.
    fn change(&mut self, id: u64, change: impl FnOnce(&mut Entry)) {
        if let Some(entry) = self.entry(id) {
            change(entry);
            entry.tell(Control::Sync);
        }
    }

    /// Makes `id` the current call. Only it and the others in its conference are not on hold.
    fn focus(&mut self, id: u64) {
        let group = self.group(id);
        let all: Vec<u64> = self.entries.iter().map(|entry| entry.id).collect();
        for call in all {
            self.hold(call, !group.contains(&call));
        }
        self.current = Some(id);
        if let Some(at) = self.entries.iter().position(|entry| entry.id == id) {
            let entry = self.entries.remove(at);
            self.entries.push(entry);
        }
    }

    /// A call that only rings has no media to hold.
    fn hold(&mut self, id: u64, held: bool) {
        if let Some(entry) = self.entry(id)
            && entry.phase != Phase::Ringing
            && entry.held != held
        {
            entry.held = held;
            entry.tell(Control::Sync);
        }
    }

    fn report(&mut self) {
        self.show_activity();
        let mut calls: Vec<CallStatus> = self
            .entries
            .iter()
            .filter(|entry| entry.announced)
            .map(|entry| CallStatus {
                call_id: entry.id,
                held: entry.held,
                muted: entry.muted,
                recording: entry.recording.is_some(),
                conference: entry.conference,
                silenced: if self.is_organizer(entry) {
                    entry.muted
                } else {
                    entry.silenced
                },
                deafened: entry.deafened,
                organizer: self.is_organizer(entry),
            })
            .collect();
        calls.sort_unstable_by_key(|call| call.call_id);
        let now = CallsState {
            current: self
                .current
                .filter(|id| calls.iter().any(|call| call.call_id == *id)),
            can_join: self.current.is_some_and(|id| !self.joinable(id).is_empty()),
            calls,
        };
        if now != self.reported {
            self.reported = now.clone();
            if self.events.send(SipEvent::Calls(now)).is_err() {
                tracing::debug!("SIP event receiver is closed");
            }
        }
    }
}

/// A call's place in the roster until dropped. It also makes sure that a call the shell knows
/// about ends with exactly one `Ended`, even if its task panics.
pub(in crate::sip) struct Place {
    roster: Arc<Mutex<Roster>>,
    events: EventSender,
    id: u64,
    announced: bool,
}

impl Place {
    pub fn new(roster: Arc<Mutex<Roster>>, events: EventSender, id: u64) -> Self {
        Self {
            roster,
            events,
            id,
            announced: false,
        }
    }

    /// The shell knows about the call from now on, so it has to hear how it ended.
    pub fn announced(&mut self) {
        self.announced = true;
        let mut roster = lock(&self.roster);
        roster.announce(self.id);
        roster.report();
    }

    /// Reports how the call ended and gives the place back.
    pub fn end(mut self, end: CallEnd) {
        self.report_end(end);
    }

    fn report_end(&mut self, end: CallEnd) {
        self.announced = false;
        let ended = SipEvent::Call {
            call_id: self.id,
            event: CallEvent::Ended(end),
        };
        if self.events.send(ended).is_err() {
            tracing::debug!("SIP event receiver is closed");
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if self.announced {
            tracing::error!(call_id = self.id, "a call stopped without an end");
            self.report_end(CallEnd::Failed(String::from("internal error")));
        }
        let mut roster = lock(&self.roster);
        roster.leave(self.id);
        roster.working = roster.working.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests;
