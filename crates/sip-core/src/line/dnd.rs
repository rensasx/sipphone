//! Do Not Disturb of one line, and how its PBX hears of it.

use serde::{Deserialize, Serialize};

/// The answer to a call that Do Not Disturb keeps away (RFC 3261 section 21.4.18 wants the user to be
/// able to choose it). Other phones of the user go on ringing, except with the last one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DndAnswer {
    /// 480: the one that the RFC names for Do Not Disturb.
    #[default]
    Unavailable,
    /// 486: many PBXs then act as for a busy phone, such as with the mailbox.
    Busy,
    /// 603: the user does not want the call on any phone.
    Decline,
}

impl DndAnswer {
    pub const ALL: [Self; 3] = [Self::Unavailable, Self::Busy, Self::Decline];

    /// The status code of the answer.
    pub fn code(self) -> u16 {
        match self {
            Self::Unavailable => 480,
            Self::Busy => 486,
            Self::Decline => 603,
        }
    }
}

/// The codes have no default: every PBX has its own, and dialing one that means something else there
/// would do that instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DndSettings {
    /// The calls of this line do not ring, whatever holds for the whole phone.
    pub enabled: bool,
    /// When it ends by itself, in seconds since the Unix epoch.
    pub until: Option<u64>,
    pub answer: DndAnswer,
    /// Kept in step with a PBX that can do it, both ways (`as-feature-event`). The codes are for one that
    /// cannot.
    pub sync: bool,
    /// Dialed to tell the PBX that it is on now, which is how the lamps of others get to show it.
    pub on_code: String,
    /// Dialed when it is off again; the same as `on_code` where one code does both.
    pub off_code: String,
    /// What the PBX was last told, and took. Kept, because the PBX does not forget it either.
    pub told: bool,
}

impl Default for DndSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            until: None,
            answer: DndAnswer::default(),
            sync: true,
            on_code: String::new(),
            off_code: String::new(),
            told: false,
        }
    }
}

impl DndSettings {
    /// The code that tells the PBX about `on`. `None` without both: what was switched on by one could
    /// not be switched off again.
    pub fn code_for(&self, on: bool) -> Option<&str> {
        let (on_code, off_code) = (self.on_code.trim(), self.off_code.trim());
        let both = !on_code.is_empty() && !off_code.is_empty();
        both.then_some(if on { on_code } else { off_code })
    }
}
