//! What this phone understands, and how it says so (RFC 3261 sections 11.2 and 20.5).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rsipstack::sip::Header;

use super::SDP_CONTENT_TYPE;

/// How long a session lasts without a refresh, in seconds; zero switches session timers off.
pub(in crate::sip) type SessionTimerSecs = Arc<AtomicU32>;

/// Session timers (RFC 4028).
pub(in crate::sip) const TIMER_TAG: &str = "timer";
/// Reliable provisional answers (RFC 3262).
pub(in crate::sip) const RELIABLE_TAG: &str = "100rel";
/// Lists of lamps (RFC 4662).
const LIST_TAG: &str = "eventlist";
/// Methods this UA answers (RFC 3261 section 20.5).
const ALLOWED_METHODS: &str = "INVITE, ACK, CANCEL, BYE, UPDATE, PRACK, INFO, NOTIFY, OPTIONS";
/// Event packages we subscribe to (what an `EventPackage` answers to `event`).
pub(in crate::sip) const ALLOWED_EVENTS: &str =
    "dialog, presence, message-summary, as-feature-event";

pub(in crate::sip) fn is_on(session_timer: &SessionTimerSecs) -> bool {
    session_timer.load(Ordering::Relaxed) > 0
}

/// Whether a list such as `100rel, timer` names `tag`.
pub(in crate::sip) fn has_tag(list: &str, tag: &str) -> bool {
    list.split(',')
        .any(|name| name.trim().eq_ignore_ascii_case(tag))
}

/// The option tags we understand.
pub(super) fn understood(timers: bool) -> Vec<&'static str> {
    let mut tags = vec![RELIABLE_TAG, LIST_TAG];
    tags.extend(timers.then_some(TIMER_TAG));
    tags
}

pub(in crate::sip) fn allow() -> [Header; 2] {
    [
        Header::Allow(ALLOWED_METHODS.into()),
        Header::Other("Allow-Events".into(), ALLOWED_EVENTS.into()),
    ]
}

/// What the answer to an OPTIONS tells about us (RFC 3261 section 11.2).
pub(in crate::sip) fn capabilities(timers: bool) -> Vec<Header> {
    let mut headers = Vec::from(allow());
    headers.push(Header::Accept(SDP_CONTENT_TYPE.into()));
    headers.push(Header::Supported(understood(timers).join(", ").into()));
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_found_whole_and_in_any_case() {
        assert!(has_tag("100rel, Timer", TIMER_TAG));
        assert!(has_tag(" 100REL ", RELIABLE_TAG));
        assert!(!has_tag("timers, x-timer", TIMER_TAG));
        assert!(!has_tag("", TIMER_TAG));
    }

    #[test]
    fn we_tell_what_we_understand_and_leave_the_timer_out_when_it_is_off() {
        let told = |timers| {
            let headers = capabilities(timers);
            let headers: Vec<_> = headers.iter().map(ToString::to_string).collect();
            headers.join("|")
        };
        let always = "Allow: INVITE, ACK, CANCEL, BYE, UPDATE, PRACK, INFO, NOTIFY, OPTIONS\
                  |Allow-Events: dialog, presence, message-summary, as-feature-event|Accept: application/sdp";
        let with_timer = format!("{always}|Supported: 100rel, eventlist, timer");
        assert_eq!(told(true), with_timer);
        assert_eq!(
            told(false),
            format!("{always}|Supported: 100rel, eventlist")
        );

        let secs = SessionTimerSecs::default();
        assert!(!is_on(&secs));
        secs.store(90, Ordering::Relaxed);
        assert!(is_on(&secs));
    }
}
