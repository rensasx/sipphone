//! Which servers have just been asked in vain. They are left alone for a while: a call does not wait
//! for a silent server again, and one that has said no is not pestered (RFC 8656 section 7.4).

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a silent server is left alone.
pub const SILENCE: Duration = Duration::from_secs(60);
/// The same when it does answer over another way, so that this one is closed for good.
pub const CLOSED_WAY: Duration = Duration::from_secs(600);

/// What a server is known by: its address, how it was asked, and as whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub address: SocketAddr,
    pub way: &'static str,
    pub user: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Nothing was heard. In another network that may be different.
    Silent,
    /// The server has said no.
    Refused,
    /// It has no IPv6 address for us; the rest it does.
    NoIpv6,
}

#[derive(Debug)]
struct Rest {
    asked: Asked,
    reason: Reason,
    time: Duration,
    until: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct Rests(Arc<Mutex<Vec<Rest>>>);

impl Rests {
    fn get(&self) -> MutexGuard<'_, Vec<Rest>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn begin(&self, asked: Asked, reason: Reason, time: Duration) {
        let now = Instant::now();
        let mut rests = self.get();
        rests.retain(|rest| rest.until > now && (rest.reason != reason || rest.asked != asked));
        rests.push(Rest {
            asked,
            reason,
            time,
            until: now + time,
        });
    }

    /// Whether the server is not to be asked now.
    pub fn has(&self, asked: &Asked) -> bool {
        self.holds(asked, &[Reason::Silent, Reason::Refused])
    }

    pub fn has_no_ipv6(&self, asked: &Asked) -> bool {
        self.holds(asked, &[Reason::NoIpv6])
    }

    /// Whether the server rests because it was silent once, and nobody knows yet whether that lasts.
    pub fn was_silent_once(&self, asked: &Asked) -> bool {
        let once = |rest: &Rest| rest.reason == Reason::Silent && rest.time == SILENCE;
        self.get().iter().any(|r| once(r) && r.asked == *asked)
    }

    fn holds(&self, asked: &Asked, reasons: &[Reason]) -> bool {
        let now = Instant::now();
        self.get()
            .iter()
            .any(|rest| rest.until > now && reasons.contains(&rest.reason) && rest.asked == *asked)
    }

    /// In another network a silent server may answer.
    pub fn forget_silence(&self) {
        self.get().retain(|rest| rest.reason != Reason::Silent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_rests_for_its_time_and_for_its_reason() {
        let asked = |way| Asked {
            address: "192.0.2.1:3478".parse().expect("an address"),
            way,
            user: "alice".to_owned(),
        };
        let rests = Rests::default();
        assert!(!rests.has(&asked("UDP")));
        rests.begin(asked("UDP"), Reason::Silent, SILENCE);
        rests.begin(asked("TCP"), Reason::Refused, SILENCE);
        rests.begin(asked("TLS"), Reason::NoIpv6, SILENCE);
        assert!(rests.has(&asked("UDP")) && rests.has(&asked("TCP")));
        assert!(!rests.has(&asked("TLS")) && rests.has_no_ipv6(&asked("TLS")));
        let other = Asked {
            user: "bob".to_owned(),
            ..asked("TCP")
        };
        assert!(!rests.has(&other), "another user is another question");
        rests.forget_silence();
        assert!(!rests.has(&asked("UDP")) && rests.has(&asked("TCP")));
        rests.begin(asked("TCP"), Reason::Refused, Duration::ZERO);
        assert!(!rests.has(&asked("TCP")));
    }
}
