//! Active call state, call history (CDR) entries, retention, and SQLite stats models.

use crate::{LineId, SipLine};
use serde::{Deserialize, Serialize};

/// Lifecycle of one call, driven by `SipEvent::Call`; who is on screen, held or muted follows
/// `SipEvent::Calls`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CallState {
    #[default]
    Idle,
    Dialing {
        number: String,
        contact_name: Option<String>,
        elapsed_secs: u64,
        /// The far end is alerting (180/183 received).
        ringing: bool,
    },
    Incoming {
        number: String,
        contact_name: Option<String>,
        /// The number the call was first meant for, when it was forwarded.
        diverted_from: Option<String>,
        silenced: bool,
    },
    Active {
        number: String,
        contact_name: Option<String>,
        direction: CallDirection,
        elapsed_secs: u64,
        muted: bool,
        on_hold: bool,
    },
}

impl CallState {
    /// The far end's name when it is known, otherwise its number.
    pub fn title(&self) -> &str {
        match self {
            Self::Idle => "",
            Self::Dialing {
                number,
                contact_name,
                ..
            }
            | Self::Incoming {
                number,
                contact_name,
                ..
            }
            | Self::Active {
                number,
                contact_name,
                ..
            } => contact_name.as_deref().unwrap_or(number),
        }
    }

    /// The far end's number, when `title` shows a name in its place.
    pub fn number_beside_title(&self) -> Option<&str> {
        match self {
            Self::Dialing {
                number,
                contact_name: Some(name),
                ..
            }
            | Self::Incoming {
                number,
                contact_name: Some(name),
                ..
            }
            | Self::Active {
                number,
                contact_name: Some(name),
                ..
            } => (name != number).then_some(number),
            _ => None,
        }
    }

    /// The call goes on with someone else.
    pub fn set_other_side(&mut self, new_number: String, new_name: Option<String>) {
        match self {
            Self::Idle => {}
            Self::Dialing {
                number,
                contact_name,
                ..
            }
            | Self::Incoming {
                number,
                contact_name,
                ..
            }
            | Self::Active {
                number,
                contact_name,
                ..
            } => {
                *number = new_number;
                *contact_name = new_name;
            }
        }
    }

    /// The seconds shown for the call; `None` while nothing is counted.
    pub fn elapsed_mut(&mut self) -> Option<&mut u64> {
        match self {
            Self::Dialing { elapsed_secs, .. } | Self::Active { elapsed_secs, .. } => {
                Some(elapsed_secs)
            }
            Self::Idle | Self::Incoming { .. } => None,
        }
    }

    pub fn elapsed_secs(&self) -> u64 {
        match self {
            Self::Dialing { elapsed_secs, .. } | Self::Active { elapsed_secs, .. } => *elapsed_secs,
            Self::Idle | Self::Incoming { .. } => 0,
        }
    }

    /// Rings here and waits for an answer.
    pub fn is_incoming(&self) -> bool {
        matches!(self, Self::Incoming { .. })
    }
}

/// A call beside the one on screen: it waits for an answer or is on hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallEntry {
    pub call_id: u64,
    pub line_id: Option<LineId>,
    pub state: CallState,
}

/// One of the calls in the conference.
#[derive(Debug, Clone, Copy)]
pub struct Participant<'a> {
    pub call_id: u64,
    pub state: &'a CallState,
    pub line: Option<&'a SipLine>,
    /// Nobody hears them.
    pub silenced: bool,
    /// They hear nobody.
    pub deafened: bool,
    /// The user, on another line of this phone.
    pub organizer: bool,
}

/// Something the user should be told about a call: why it failed, or what was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallNotice {
    pub line_id: Option<LineId>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallDirection {
    Incoming,
    Outgoing,
    Missed,
}

/// Filter for the call history view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryFilter {
    #[default]
    All,
    Missed,
    /// Missed calls whose caller has not been reached since.
    Unreturned,
    Outgoing,
    Incoming,
}

/// The SIP status of a call that was answered (200 OK).
const ANSWERED_STATUS: u16 = 200;

/// Single detailed call history entry persisted in SQLite (`calls.db`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallLogEntry {
    pub id: u64,
    /// The engine's id of the call, while the app that made it runs.
    #[serde(skip)]
    pub call_id: Option<u64>,
    pub name_or_number: String,
    pub number: String,
    pub direction: CallDirection,
    pub duration_secs: u64,
    /// Unix time (seconds) when the call ended.
    pub created_epoch: u64,
    pub line_id: Option<LineId>,
    pub line_label: String,
    pub sip_server: String,
    pub transport: String,
    pub srtp_used: String,
    /// Negotiated codec; empty until a SIP engine reports one.
    pub codec: String,
    pub sip_status_code: u16,
    pub hangup_reason: String,
    /// Measured RTP statistics; `0.0` until a SIP engine reports them.
    pub jitter_ms: f32,
    pub packet_loss_pct: f32,
    pub rtt_ms: f32,
    pub recorded: bool,
    #[serde(default)]
    pub recording_path: Option<String>,
    /// Verified off the UI thread when loading history or saving a recording.
    #[serde(skip)]
    pub recording_exists: bool,
    pub note: Option<String>,
}

impl CallLogEntry {
    /// When the call began (Unix time in seconds). The log stores the moment it ended, so the talk
    /// time is taken off to get back to the start.
    pub fn started_epoch(&self) -> u64 {
        self.created_epoch.saturating_sub(self.duration_secs)
    }

    /// The two sides talked, also when the call broke off later.
    pub fn was_answered(&self) -> bool {
        self.sip_status_code == ANSWERED_STATUS || self.duration_secs > 0
    }
}

/// Automatic retention window for SQLite call history (`calls.db`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HistoryRetention {
    Days7,
    Days30,
    Days90,
    Days365,
    #[default]
    Forever,
}

impl HistoryRetention {
    pub const ALL: [Self; 5] = [
        Self::Days7,
        Self::Days30,
        Self::Days90,
        Self::Days365,
        Self::Forever,
    ];

    /// Returns the number of days to keep, or `None` when kept forever.
    pub fn days(self) -> Option<u64> {
        match self {
            Self::Days7 => Some(7),
            Self::Days30 => Some(30),
            Self::Days90 => Some(90),
            Self::Days365 => Some(365),
            Self::Forever => None,
        }
    }

    /// Whether choosing this period in place of `other` removes calls that are kept now.
    pub fn removes_more_than(self, other: Self) -> bool {
        self.days()
            .is_some_and(|days| other.days().is_none_or(|kept| days < kept))
    }
}

/// Live summary of `calls.db` record count and file size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallsDbStats {
    pub total_calls: u64,
    pub db_size_bytes: u64,
}

/// How good the incoming audio is, from its loss and jitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityLevel {
    Good,
    Fair,
    Poor,
}

/// Limits in the range VoIP guidance uses (ITU-T G.114, G.107): under 1 % loss, 30 ms jitter and
/// 150 ms round trip is good, under 5 %, 60 ms and 300 ms (G.114's 150 ms one way, both ways) is
/// still usable, anything worse is poor.
const GOOD_LOSS_PCT: f64 = 1.0;
const GOOD_JITTER_MS: f64 = 30.0;
const GOOD_ROUND_TRIP_MS: f64 = 150.0;
const FAIR_LOSS_PCT: f64 = 5.0;
const FAIR_JITTER_MS: f64 = 60.0;
const FAIR_ROUND_TRIP_MS: f64 = 300.0;

/// The worst of the measurements decides. `round_trip_ms` is `None` while the far end has sent no
/// RTCP report, and then does not count.
pub fn quality_level(loss_pct: f64, jitter_ms: f64, round_trip_ms: Option<f64>) -> QualityLevel {
    let round_trip = round_trip_ms.unwrap_or(0.0);
    if loss_pct < GOOD_LOSS_PCT && jitter_ms < GOOD_JITTER_MS && round_trip < GOOD_ROUND_TRIP_MS {
        QualityLevel::Good
    } else if loss_pct < FAIR_LOSS_PCT
        && jitter_ms < FAIR_JITTER_MS
        && round_trip < FAIR_ROUND_TRIP_MS
    {
        QualityLevel::Fair
    } else {
        QualityLevel::Poor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loss_jitter_and_round_trip_decide_the_level_and_the_worst_one_wins() {
        assert_eq!(quality_level(0.0, 2.0, None), QualityLevel::Good);
        assert_eq!(quality_level(0.9, 29.0, Some(149.0)), QualityLevel::Good);
        assert_eq!(quality_level(1.0, 2.0, None), QualityLevel::Fair);
        assert_eq!(quality_level(0.0, 45.0, None), QualityLevel::Fair);
        assert_eq!(quality_level(5.0, 2.0, None), QualityLevel::Poor);
        assert_eq!(quality_level(0.0, 60.0, None), QualityLevel::Poor);
        assert_eq!(quality_level(0.5, 80.0, None), QualityLevel::Poor);
        assert_eq!(quality_level(0.0, 2.0, Some(150.0)), QualityLevel::Fair);
        assert_eq!(quality_level(0.0, 2.0, Some(300.0)), QualityLevel::Poor);
    }
}
