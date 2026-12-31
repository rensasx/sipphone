//! Session timers (RFC 4028): negotiating the refresh interval and who refreshes the call.

use std::time::Duration;

use rsipstack::sip::Header;

use super::helpers::allows;
use crate::config::MIN_SESSION_SECS;
use crate::sip::message::capabilities::{TIMER_TAG, has_tag};

/// The refresher refreshes after half the interval (RFC 4028 section 10).
const REFRESH_DIVISOR: u32 = 2;
/// The non-refresher waits at most this long before the interval ends (RFC 4028 section 10).
const GRACE_CAP: Duration = Duration::from_secs(32);
const GRACE_DIVISOR: u32 = 3;

/// A negotiated session: how often it must be refreshed and whether we do the refreshing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SessionTimer {
    pub interval: Duration,
    pub we_refresh: bool,
    pub use_update: bool,
    /// The longest `Min-SE` heard from the far end; it goes into every refresh of ours.
    pub min_se: Option<u32>,
}

impl SessionTimer {
    /// When the next refresh is due, counted from the last one.
    pub fn next_due(&self) -> Duration {
        if self.we_refresh {
            self.interval / REFRESH_DIVISOR
        } else {
            // The far end refreshes; the call is lost if nothing arrived by then.
            self.interval - (self.interval / GRACE_DIVISOR).min(GRACE_CAP)
        }
    }

    /// The headers of a request of ours that refreshes the session. Who refreshes stays the same
    /// (RFC 4028 section 7.4).
    pub fn refresh_headers(&self) -> Vec<Header> {
        let refresher = if self.we_refresh { "uac" } else { "uas" };
        let expires = format!("{};refresher={refresher}", self.interval.as_secs());
        let mut headers = vec![Header::SessionExpires(expires.into())];
        headers.extend(
            self.min_se
                .map(|secs| Header::MinSE(secs.to_string().into())),
        );
        headers
    }

    /// The same session after the far end has refused a refresh as too soon; `None` when it asks for
    /// no more than it already had.
    pub fn stretched(self, min_se: u32) -> Option<Self> {
        let interval = Duration::from_secs(min_se.into());
        (interval > self.interval).then_some(Self {
            interval,
            min_se: Some(min_se),
            ..self
        })
    }

    /// The session after the far end has accepted a refresh of ours. An answer that names no
    /// interval means that nobody waits for a refresh; we go on with ours all the same.
    pub fn refreshed(self, answer: &[Header]) -> Option<Self> {
        match from_answer(answer) {
            Some(agreed) => Some(Self {
                use_update: self.use_update,
                min_se: self.min_se,
                ..agreed
            }),
            None => self.we_refresh.then_some(self),
        }
    }
}

/// A `Session-Expires` value: the interval and who refreshes (`None` when not named).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Offer {
    secs: u32,
    refresher_is_uac: Option<bool>,
}

/// Reads `Session-Expires` (`1800;refresher=uac`) from a message's headers.
fn parse(headers: &[Header]) -> Option<Offer> {
    let value = headers.iter().find_map(|h| match h {
        Header::SessionExpires(v) => Some(v.value()),
        _ => None,
    })?;
    let mut parts = value.split(';');
    let secs: u32 = parts.next()?.trim().parse().ok()?;
    let refresher_is_uac = parts.find_map(|part| {
        let (name, value) = part.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("refresher") {
            return None;
        }
        match value.trim() {
            uac if uac.eq_ignore_ascii_case("uac") => Some(true),
            uas if uas.eq_ignore_ascii_case("uas") => Some(false),
            _ => None,
        }
    });
    Some(Offer {
        secs,
        refresher_is_uac,
    })
}

/// The `Min-SE` of a message.
pub(super) fn min_se(headers: &[Header]) -> Option<u32> {
    headers.iter().find_map(|h| match h {
        Header::MinSE(v) => v.value().split(';').next()?.trim().parse().ok(),
        _ => None,
    })
}

/// Headers of an outgoing INVITE that ask for a session timer, with us as the refresher.
/// `min_se` is what the far end has asked for, once it has.
pub(super) fn request_headers(secs: u32, min_se: Option<u32>) -> Vec<Header> {
    let secs = min_se.map_or(secs, |least| secs.max(least));
    let min_se = min_se.unwrap_or(MIN_SESSION_SECS);
    vec![
        Header::Supported(TIMER_TAG.into()),
        Header::SessionExpires(format!("{secs};refresher=uac").into()),
        Header::MinSE(min_se.to_string().into()),
    ]
}

/// Puts the interval of a `422` into the headers of the INVITE it refused. Every server on the way
/// may ask for one, and the longest counts (RFC 4028 section 7.4).
pub(super) fn ask_for_longer(headers: &mut Vec<Header>, secs: u32, wanted: u32) {
    let least = min_se(headers).map_or(wanted, |before| before.max(wanted));
    headers.retain(|header| {
        !matches!(
            header,
            Header::Supported(_) | Header::SessionExpires(_) | Header::MinSE(_)
        )
    });
    headers.extend(request_headers(secs, Some(least)));
}

/// Whether the peer takes `UPDATE` (RFC 3311).
fn allows_update(headers: &[Header]) -> bool {
    allows(headers, "UPDATE")
}

/// The timer for a call we placed, from the answer's `Session-Expires` (none: no timer; RFC 4028
/// section 7.2).
pub(super) fn from_answer(headers: &[Header]) -> Option<SessionTimer> {
    let offer = parse(headers).filter(|offer| offer.secs > 0)?;
    Some(SessionTimer {
        interval: Duration::from_secs(u64::from(offer.secs)),
        // We are the UAC; without a named refresher we asked to be it.
        we_refresh: offer.refresher_is_uac.unwrap_or(true),
        use_update: allows_update(headers),
        min_se: None,
    })
}

/// What a request of the far end makes of the session.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// The session does not expire.
    NoTimer,
    /// The headers of the 200, and the timer from now on.
    Agreed(Vec<Header>, SessionTimer),
    /// The headers of the 422: the interval is shorter than we accept.
    TooShort(Vec<Header>),
}

/// Our answer to an INVITE or UPDATE (RFC 4028 section 9). `own_secs` is the interval we want, zero
/// when our timers are off; `running` is the timer of a call that is already up.
pub(super) fn answer(headers: &[Header], own_secs: u32, running: Option<SessionTimer>) -> Verdict {
    if own_secs == 0 {
        return Verdict::NoTimer;
    }
    let is_supported = headers.iter().any(|h| match h {
        Header::Supported(tags) => has_tag(tags.value(), TIMER_TAG),
        Header::Require(tags) => has_tag(tags.value(), TIMER_TAG),
        _ => false,
    });
    let heard = min_se(headers);
    // Nobody may ask for less than its own `Min-SE` (RFC 4028 section 7.1).
    let least = heard.map_or(MIN_SESSION_SECS, |heard| heard.max(MIN_SESSION_SECS));
    let (secs, asked) = match (parse(headers), running) {
        (Some(offer), _) if offer.secs < least => {
            // One who does not know timers could not make anything of a 422.
            return if is_supported {
                Verdict::TooShort(vec![Header::MinSE(least.to_string().into())])
            } else {
                Verdict::NoTimer
            };
        }
        // Shorter than asked is allowed, down to `Min-SE`; longer is not.
        (Some(offer), _) => {
            let ours = own_secs.max(least);
            (offer.secs.min(ours), offer.refresher_is_uac)
        }
        (None, Some(timer)) if is_supported || timer.we_refresh => {
            (timer.interval.as_secs() as u32, None)
        }
        (None, _) => return Verdict::NoTimer,
    };
    // RFC 4028 section 9, table 2: only a caller that knows timers can refresh. Its choice stands;
    // without one the roles stay as they are, and at first the caller refreshes.
    let we_refreshed = running.is_some_and(|timer| timer.we_refresh);
    let refresher_is_uac = is_supported && asked.unwrap_or(!we_refreshed);
    let refresher = if refresher_is_uac { "uac" } else { "uas" };
    let mut out = vec![
        Header::Supported(TIMER_TAG.into()),
        Header::SessionExpires(format!("{secs};refresher={refresher}").into()),
    ];
    if is_supported {
        out.push(Header::Require(TIMER_TAG.into()));
    }
    let use_update = running.map_or_else(|| allows_update(headers), |timer| timer.use_update);
    let timer = SessionTimer {
        interval: Duration::from_secs(u64::from(secs)),
        we_refresh: !refresher_is_uac,
        use_update,
        min_se: heard.max(running.and_then(|timer| timer.min_se)),
    };
    Verdict::Agreed(out, timer)
}

#[cfg(test)]
mod tests;
