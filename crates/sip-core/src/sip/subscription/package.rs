//! What a subscription can be about, and what the task and the router have to know of it.

use std::sync::Arc;
use std::time::Duration;

use super::RETRY_DELAY;
use crate::sip::message::subscription_state::Resubscribe;

/// What one subscription is about (RFC 6665 section 7.2): the state of one resource, or of a list.
///
/// The task keeps the subscription alive and the router finds it for a NOTIFY; neither knows what the
/// state means. Everything that depends on it is decided here.
pub(in crate::sip) trait EventPackage: Send + Sync {
    /// Whose state it is: `user@host`.
    fn target(&self) -> &str;

    /// The `Event` of the SUBSCRIBE; `ALLOWED_EVENTS` has to name it too.
    fn event(&self) -> &'static str;

    /// The body types it reads, the first one preferred.
    fn accepts(&self) -> &'static [&'static str];

    /// What goes into `Supported`; lists need `eventlist`.
    fn option_tags(&self) -> &'static [&'static str] {
        &[]
    }

    /// What the next SUBSCRIBE tells the PBX, beside asking for the state.
    fn request_body(&self) -> Option<RequestBody> {
        None
    }

    /// The PBX has accepted a SUBSCRIBE with this body.
    fn taken(&self, _body: &RequestBody) {}

    /// Reads a NOTIFY and tells the application. The task hears what is returned.
    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported>;

    /// The state is not known any more: tells the application, if this package shows it, and says how
    /// to go on.
    fn after(&self, trouble: &Trouble, _so_far: SoFar) -> Next {
        trouble.usual()
    }

    /// The PBX accepted, but no NOTIFY came in time. `None`: nothing of the PBX may arrive, so the task
    /// checks the line.
    fn not_notified(&self, _so_far: SoFar) -> Option<Next> {
        None
    }
}

/// A body of a SUBSCRIBE (RFC 6665 section 4.1.2.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sip) struct RequestBody {
    pub content_type: &'static str,
    pub text: String,
}

/// The part of a NOTIFY that a package reads.
#[derive(Debug, Default)]
pub(in crate::sip) struct NotifyBody {
    /// As it was sent: a boundary in it is case-sensitive.
    pub content_type: Option<String>,
    pub text: String,
    /// The PBX has not decided yet whether it tells the state.
    pub is_pending: bool,
    /// The first one of its dialog: what was put together from earlier ones does not count any more.
    pub is_first: bool,
}

impl NotifyBody {
    /// The body, if there is one. One of another type than `accepted` cannot be read.
    pub fn of_type(&self, accepted: &str) -> Result<Option<&str>, Unsupported> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let given = self.content_type.as_ref().map(|t| t.to_ascii_lowercase());
        if given.is_some_and(|given| !given.starts_with(accepted)) {
            return Err(Unsupported);
        }
        Ok(Some(&self.text))
    }
}

/// The body is of a type the package does not read: 415 (RFC 3261 section 21.4.13).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::sip) struct Unsupported;

/// What the task of a subscription hears about its NOTIFYs.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::sip) enum Signal {
    /// The notifier reported the time left (`Subscription-State: ...;expires=`).
    Expires(u32),
    /// The state has come.
    Known,
    /// A NOTIFY was lost: a new SUBSCRIBE brings the full state (RFC 4235 section 4.3, RFC 4662 section
    /// 5.6.2).
    Incomplete,
    /// The PBX took the target for something else.
    Unreadable,
    /// The notifier ended the subscription.
    Ended {
        reason: Option<String>,
        resubscribe: Resubscribe,
    },
}

/// Why a SUBSCRIBE did not give a subscription, with what the notifier said about trying again.
#[derive(Debug, Default)]
pub(in crate::sip) struct Failure {
    /// The final status code; `None` when nothing was answered (network, DNS, timeout). A 408 is no
    /// answer either: the library makes one up of silence (RFC 3261 section 8.1.3.1).
    pub status: Option<u16>,
    pub reason: String,
    pub retry_after: Option<u32>,
    pub min_expires: Option<u32>,
}

/// Why there is no state.
#[derive(Debug)]
pub(in crate::sip) enum Trouble {
    /// The PBX refused the SUBSCRIBE or did not answer, and no earlier one still holds.
    Refused(Failure),
    /// It granted no time at all.
    NoTime,
    Ended {
        reason: Option<String>,
        resubscribe: Resubscribe,
    },
    Unreadable,
}

/// How the state has been asked for until now.
#[derive(Debug, Clone, Copy)]
pub(in crate::sip) struct SoFar {
    /// The PBX has sent it since it was last asked for anew.
    pub is_known: bool,
    pub carrier: Carrier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::sip) enum Carrier {
    Udp,
    /// The line uses UDP, but this subscription does not.
    TcpInstead,
    /// The connection of the line.
    Stream,
}

/// How to go on. Whatever it is, it is a new dialog.
pub(in crate::sip) enum Next {
    /// The same question after this pause.
    Again(Duration),
    Never,
    /// The same question at once, over TCP in place of UDP.
    OverTcp,
    /// Another question after this pause, asked the way the line does it.
    Instead {
        package: Arc<dyn EventPackage>,
        after: Duration,
    },
}

impl Trouble {
    /// For a person who wants to know why the state is not shown.
    pub fn reason(&self) -> String {
        match self {
            Self::Refused(failure) => failure.reason.clone(),
            Self::NoTime => String::from("the PBX granted no subscription time"),
            Self::Ended { reason: None, .. } => String::from("subscription ended by the PBX"),
            Self::Ended {
                reason: Some(reason),
                ..
            } => format!("subscription ended by the PBX ({reason})"),
            Self::Unreadable => String::from("the PBX sent something else"),
        }
    }

    /// The rule for one resource.
    pub fn usual(&self) -> Next {
        match self {
            // The PBX does not support this subscription: asking again cannot help.
            Self::Refused(failure) if matches!(failure.status, Some(405 | 489 | 501)) => {
                Next::Never
            }
            Self::Refused(failure) => Next::Again(failure.asked_pause().unwrap_or(RETRY_DELAY)),
            Self::Ended { resubscribe, .. } => match resubscribe {
                Resubscribe::Now => Next::Again(Duration::ZERO),
                Resubscribe::After(pause) => Next::Again(*pause),
                Resubscribe::Never => Next::Never,
            },
            Self::NoTime | Self::Unreadable => Next::Again(RETRY_DELAY),
        }
    }
}

impl Failure {
    pub(super) fn local(reason: impl ToString) -> Self {
        Self {
            reason: reason.to_string(),
            ..Self::default()
        }
    }

    /// How long the PBX wants to be left alone.
    pub fn asked_pause(&self) -> Option<Duration> {
        self.retry_after
            .map(|secs| Duration::from_secs(secs.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify(content_type: Option<&str>, text: &str) -> NotifyBody {
        NotifyBody {
            content_type: content_type.map(str::to_owned),
            text: text.to_owned(),
            is_pending: false,
            is_first: true,
        }
    }

    #[test]
    fn a_body_is_read_only_when_its_type_is_the_accepted_one() {
        let accepted = "application/pidf+xml";
        let read = |given, text| notify(given, text).of_type(accepted).map(|b| b.is_some());
        assert_eq!(read(Some("application/pidf+xml"), "x"), Ok(true));
        assert_eq!(
            read(Some("Application/PIDF+xml;charset=utf-8"), "x"),
            Ok(true)
        );
        // Some PBXs do not say what it is.
        assert_eq!(read(None, "x"), Ok(true));
        assert_eq!(read(Some("text/plain"), "x"), Err(Unsupported));
        // Without a body there is nothing of a wrong type.
        assert_eq!(read(Some("text/plain"), ""), Ok(false));
    }

    #[test]
    fn the_pbx_says_how_long_it_wants_to_be_left_alone() {
        let refused = |status, retry_after| {
            Trouble::Refused(Failure {
                status: Some(status),
                retry_after,
                ..Failure::default()
            })
        };
        let pause = |trouble: &Trouble| match trouble.usual() {
            Next::Again(pause) => Some(pause),
            _ => None,
        };
        assert_eq!(pause(&refused(503, Some(7))), Some(Duration::from_secs(7)));
        assert_eq!(pause(&refused(503, None)), Some(RETRY_DELAY));
        assert!(matches!(refused(489, Some(7)).usual(), Next::Never));
    }
}
