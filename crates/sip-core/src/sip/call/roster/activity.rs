//! What others may know of us: on which lines there is a call, and where Do Not Disturb holds.

use super::{Phase, Roster};
use crate::{DoNotDisturb, LineId, UserStatus};

/// What is going on on every line at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::sip) struct Activity {
    /// The lines of the calls, in no order.
    in_call: Vec<LineId>,
    dnd: DoNotDisturb,
    status: Option<UserStatus>,
}

/// The same for one line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::sip) struct LineActivity {
    pub is_in_call: bool,
    pub is_in_dnd: bool,
    /// What the user says about themselves.
    pub status: Option<UserStatus>,
}

impl Activity {
    pub fn of(&self, line_id: LineId) -> LineActivity {
        LineActivity {
            is_in_call: self.in_call.contains(&line_id),
            is_in_dnd: self.dnd.holds_on(line_id),
            status: self.status.clone(),
        }
    }
}

impl Roster {
    /// A call that only rings here is not one that we are in.
    pub(super) fn show_activity(&self) {
        let calls = self.entries.iter().filter(|e| e.phase != Phase::Ringing);
        let ends = calls.filter_map(|entry| entry.ends.as_ref());
        let now = Activity {
            in_call: ends.map(|ends| ends.line_id).collect(),
            dnd: self.do_not_disturb.clone(),
            status: self.user_status.clone(),
        };
        self.activity.send_if_modified(|before| {
            let is_new = *before != now;
            *before = now;
            is_new
        });
    }
}
