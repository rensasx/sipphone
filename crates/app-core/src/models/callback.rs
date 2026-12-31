//! What became of a missed call: whether its caller was called back or reached this phone later.
//! It is worked out from the history itself, so nothing extra is saved and old calls have it too.

use std::collections::HashMap;

use super::{CallDirection, CallLogEntry, user_of};

/// Numbers at least this long are the same when they end the same, so `+370 600 00001` and
/// `0 600 00001` are one caller. Shorter ones are extensions, which only mean something on
/// their own PBX.
const SHARED_ENDING_DIGITS: usize = 8;

/// How a missed call was followed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUp {
    /// Called back, and the other side answered.
    CalledBack,
    /// Called back, but nobody answered: there is still somebody to reach.
    NoAnswer,
    /// The caller called again, and that call was taken.
    CalledAgain,
}

/// The follow-up of a missed call and when that call began (Unix time in seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Callback {
    pub follow_up: FollowUp,
    pub at: u64,
}

impl Callback {
    /// Nobody has to call back any more.
    pub fn is_settled(self) -> bool {
        self.follow_up != FollowUp::NoAnswer
    }
}

/// Who is on the other side of a call.
#[derive(PartialEq, Eq, Hash)]
enum Party {
    Phone(String),
    Extension { user: String, server: String },
}

impl Party {
    /// `None` for a withheld number: such callers cannot be told apart.
    fn of(entry: &CallLogEntry) -> Option<Self> {
        let user = user_of(&entry.number).trim().to_lowercase();
        if user.is_empty() || user == "anonymous" {
            return None;
        }
        let bare: String = user
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.'))
            .collect();
        let digits = bare.strip_prefix('+').unwrap_or(&bare);
        if digits.len() >= SHARED_ENDING_DIGITS && digits.bytes().all(|b| b.is_ascii_digit()) {
            let ending = &digits[digits.len() - SHARED_ENDING_DIGITS..];
            return Some(Self::Phone(ending.to_owned()));
        }
        Some(Self::Extension {
            user,
            server: entry.sip_server.trim().to_lowercase(),
        })
    }
}

/// What this call means for the calls missed from the same party before it.
fn follow_up_by(entry: &CallLogEntry) -> Option<FollowUp> {
    match entry.direction {
        CallDirection::Missed => None,
        // Taken here or on another phone.
        CallDirection::Incoming => Some(FollowUp::CalledAgain),
        CallDirection::Outgoing if entry.was_answered() => Some(FollowUp::CalledBack),
        CallDirection::Outgoing => Some(FollowUp::NoAnswer),
    }
}

/// The follow-ups of the missed calls in `newest_first`, by entry id. The first call that reached
/// the caller counts; until then, the latest attempt.
pub(crate) fn callbacks(newest_first: &[CallLogEntry]) -> HashMap<u64, Callback> {
    let mut later: HashMap<Party, Callback> = HashMap::new();
    let mut found = HashMap::new();
    for entry in newest_first {
        let Some(party) = Party::of(entry) else {
            continue;
        };
        let Some(follow_up) = follow_up_by(entry) else {
            if let Some(callback) = later.get(&party) {
                found.insert(entry.id, *callback);
            }
            continue;
        };
        let callback = Callback {
            follow_up,
            at: entry.started_epoch(),
        };
        if callback.is_settled() || !later.contains_key(&party) {
            later.insert(party, callback);
        }
    }
    found
}

#[cfg(test)]
mod tests;
