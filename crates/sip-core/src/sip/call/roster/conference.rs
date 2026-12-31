//! The calls of a conference, which the roster treats as one.

use super::{Entry, Phase, Roster};
use crate::LineId;
use crate::sip::call::Control;

/// The numbers a call is between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sip) struct Ends {
    pub line_id: LineId,
    /// The user part of our line.
    pub own: String,
    /// The number of the far end.
    pub far: String,
    /// The server of our line: the same number elsewhere is somebody else.
    pub server: String,
    pub outgoing: bool,
}

impl Ends {
    /// Both are the same call, which goes from this phone through the server back to it.
    fn is_other_end_of(&self, other: &Self) -> bool {
        self.outgoing != other.outgoing
            && self.server == other.server
            && self.own == other.far
            && self.far == other.own
    }
}

impl Roster {
    pub fn set_ends(&mut self, id: u64, ends: Ends) {
        self.change(id, |entry| entry.ends = Some(ends));
        self.report();
    }

    /// The call goes on with somebody else.
    pub fn set_far_end(&mut self, id: u64, number: &str) {
        if let Some(ends) = self.entry(id).and_then(|entry| entry.ends.as_mut()) {
            number.clone_into(&mut ends.far);
            self.sync_participants();
            self.report();
        }
    }

    /// The far end is the user, who called one line of this phone from another.
    pub(super) fn is_organizer(&self, entry: &Entry) -> bool {
        let first = self.entries.iter().filter(|e| e.conference);
        let first = first.min_by_key(|e| e.id).and_then(|e| e.ends.as_ref());
        let (Some(first), Some(ends)) = (first, &entry.ends) else {
            return false;
        };
        entry.conference && ends.far == first.own && ends.server == first.server
    }

    /// Both ends of this call are in the conference: all that comes from it is what this phone
    /// sent into it, and mixed in again it would go round for ever.
    pub(super) fn is_echo(&self, entry: &Entry) -> bool {
        let Some(ends) = entry.ends.as_ref().filter(|_| entry.conference) else {
            return false;
        };
        let others = self.entries.iter().filter(|other| other.conference);
        let mut others = others.filter_map(|other| other.ends.as_ref());
        others.any(|other| ends.is_other_end_of(other))
    }

    pub(super) fn silence(&mut self, id: u64, silenced: bool) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id && e.conference) else {
            return;
        };
        if self.is_organizer(entry) {
            for member in self.group(id) {
                self.change(member, |entry| entry.muted = silenced);
            }
        } else {
            self.change(id, |entry| entry.silenced = silenced);
        }
    }

    pub(super) fn deafen(&mut self, id: u64, deafened: bool) {
        let entry = self.entries.iter().find(|e| e.id == id && e.conference);
        if entry.is_some_and(|entry| !self.is_organizer(entry)) {
            self.change(id, |entry| entry.deafened = deafened);
        }
    }

    /// What one participant should do depends on who the others are.
    fn sync_participants(&self) {
        for entry in self.entries.iter().filter(|entry| entry.conference) {
            entry.tell(Control::Sync);
        }
    }

    /// The calls in the conference, the one used last at the end.
    pub(super) fn participants(&self) -> Vec<u64> {
        let joined = self.entries.iter().filter(|entry| entry.conference);
        joined.map(|entry| entry.id).collect()
    }

    /// The calls that go on hold, resume and are muted together with `id`.
    pub(super) fn group(&self, id: u64) -> Vec<u64> {
        let participants = self.participants();
        if participants.contains(&id) {
            participants
        } else {
            vec![id]
        }
    }

    /// The calls on hold that fit into a conference with the running call `id`; those used last
    /// come first, and a conference on hold is taken as a whole or not at all.
    pub(super) fn joinable(&self, id: u64) -> Vec<u64> {
        let runs = |entry: &&Entry| entry.id == id && entry.phase == Phase::Established;
        if self.entries.iter().find(runs).is_none_or(|e| e.held) {
            return Vec::new();
        }
        let group = self.group(id);
        let mut room = self.max_conference_calls.saturating_sub(group.len());
        let mut joining = Vec::new();
        for entry in self.entries.iter().rev() {
            let taken = group.contains(&entry.id) || joining.contains(&entry.id);
            if taken || entry.phase != Phase::Established {
                continue;
            }
            let more = self.group(entry.id);
            if more.len() <= room {
                room -= more.len();
                joining.extend(more);
            }
        }
        joining
    }

    pub(super) fn join(&mut self, id: u64) {
        let joining = self.joinable(id);
        if joining.is_empty() {
            return;
        }
        let muted = self.entry(id).is_some_and(|entry| entry.muted);
        for member in joining.into_iter().chain([id]) {
            self.change(member, |entry| {
                entry.conference = true;
                entry.muted = muted;
            });
        }
        self.focus(id);
    }

    pub(super) fn hang_up_group(&mut self, id: u64) {
        // `id` goes last, so that none of the others becomes current on the way.
        let group = self.group(id);
        for member in &group {
            // Everybody goes: nobody has to go on with the recording.
            if let Some(entry) = self.entry(*member) {
                entry.recording = None;
            }
        }
        let others = group.into_iter().filter(|member| *member != id);
        for member in others.chain([id]) {
            if let Some(entry) = self.entry(member) {
                entry.tell(Control::Hangup);
            }
            self.leave(member);
        }
    }

    /// What the call `left` means for its conference; returns who is still in it. A recording is
    /// of the whole conference, so the next one in it goes on with it, and somebody alone is an
    /// ordinary call again.
    pub(super) fn leave_conference(&mut self, left: &Entry) -> Vec<u64> {
        let rest = self.participants();
        if !left.conference {
            return rest;
        }
        if let Some(sink) = left.recording.clone()
            && let Some(first) = rest.iter().min().and_then(|id| self.entry(*id))
            && first.recording.is_none()
        {
            first.recording = Some(sink.clone());
            first.tell(Control::Record {
                sink: Some(sink),
                beep: false,
            });
        }
        if let [last] = rest[..] {
            self.change(last, |entry| {
                entry.conference = false;
                entry.silenced = false;
                entry.deafened = false;
            });
        }
        self.sync_participants();
        rest
    }
}
