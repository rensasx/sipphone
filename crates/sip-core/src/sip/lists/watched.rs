//! The subscription to one list of the PBX, and what it does when there is no such list.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::members::{About, Heard};
use super::resource_list::{self, LIST_TYPE};
use crate::contract::{EventSender, tell};
use crate::sip::blf::PickupTargets;
use crate::sip::line::LineTable;
use crate::sip::message::subscription_state::Resubscribe;
use crate::sip::subscription::{
    Carrier, EventPackage, Failure, Next, NotifyBody, RETRY_DELAY, Signal, SoFar, Trouble,
    Unsupported,
};
use crate::{LineId, ListUpdate, PbxList, SipEvent};

/// A PBX without the list is asked again after this long: somebody may have added it.
const LIST_RETRY: Duration = Duration::from_secs(3600);

/// Asterisk offers a list for one event package only, so the reachability of the extensions has a
/// list of its own: the name of the list with this at its end.
const PRESENCE_LIST_SUFFIX: &str = "-presence";

/// What we understand besides the bodies of the event package (RFC 4662 section 4.5).
const LAMP_TYPES: &[&str] = &[
    "application/dialog-info+xml",
    "application/rlmi+xml",
    LIST_TYPE,
];
const REACHABILITY_TYPES: &[&str] = &["application/pidf+xml", "application/rlmi+xml", LIST_TYPE];

#[derive(Clone)]
pub(super) struct WatchedList {
    pub line_id: LineId,
    pub list: PbxList,
    pub about: About,
    /// The list as the line names it: `name@host`.
    pub named: String,
    /// The name that is tried now.
    pub target: String,
    pub events: EventSender,
    pub lines: LineTable,
    pub pickups: PickupTargets,
    /// From the subscription that runs now: only one of the packages made from this one is in use.
    pub heard: Arc<Mutex<Heard>>,
}

/// The PBX answered that it has no such list, or does not know lists at all.
fn is_not_offered(failure: &Failure) -> bool {
    matches!(
        failure.status,
        Some(403..=406 | 410 | 415 | 420 | 421 | 484 | 485 | 489 | 501 | 603 | 604)
    )
}

impl WatchedList {
    fn tell(&self, update: ListUpdate) {
        let event = SipEvent::List {
            line_id: self.line_id,
            list: self.list,
            update,
        };
        tell(&self.events, event);
    }

    /// The application then watches the contacts one by one.
    fn tell_missing(&self) {
        self.tell(match self.about {
            About::Reachability => ListUpdate::WithoutPresence,
            About::Lamps => ListUpdate::Unavailable,
        });
    }

    fn asking_for(&self, target: String) -> Arc<dyn EventPackage> {
        Arc::new(Self {
            target,
            ..self.clone()
        })
    }

    /// There is no list under this name: tries the other name, or reports it and waits.
    fn no_list(&self, pause: Duration) -> Next {
        if self.about == About::Reachability && self.target == self.named {
            let (name, host) = self.named.split_once('@').unwrap_or((&self.named, ""));
            return Next::Instead {
                package: self.asking_for(format!("{name}{PRESENCE_LIST_SUFFIX}@{host}")),
                after: Duration::ZERO,
            };
        }
        self.tell_missing();
        Next::Instead {
            package: self.asking_for(self.named.clone()),
            after: pause,
        }
    }
}

impl EventPackage for WatchedList {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        match self.about {
            About::Lamps => "dialog",
            About::Reachability => "presence",
        }
    }

    fn accepts(&self) -> &'static [&'static str] {
        match self.about {
            About::Lamps => LAMP_TYPES,
            About::Reachability => REACHABILITY_TYPES,
        }
    }

    /// RFC 4662 section 4.1: a subscriber to a list says that it understands lists.
    fn option_tags(&self) -> &'static [&'static str] {
        &["eventlist"]
    }

    /// A wrong body never gets a 415: it means that there is no such list.
    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        if notify.is_first {
            *heard = Heard::default();
        }
        let given = notify.content_type.as_deref().unwrap_or_default();
        let is_list = given.to_ascii_lowercase().starts_with(LIST_TYPE);
        if !is_list && notify.is_pending {
            return Ok(Vec::new());
        }
        let Some(report) = resource_list::parse(given, &notify.text).filter(|_| is_list) else {
            tracing::info!(target = %self.target, "the PBX answered a list subscription without a list");
            return Ok(vec![Signal::Unreadable]);
        };
        let (count, full) = (report.resources.len(), report.full);
        let mut signals = vec![Signal::Known];
        let Some(told) = heard.read(self.about, report) else {
            return Ok(signals);
        };
        // RFC 4662 section 5.6.2: after a gap only the full state is right.
        if !told.is_complete {
            signals.push(Signal::Incomplete);
        }
        for (user, replaces) in told.pickups {
            self.pickups.remember(self.line_id, &user, replaces);
        }
        tracing::info!(target = %self.target, members = count, full, "BLF list");
        self.tell(told.update);
        Ok(signals)
    }

    fn after(&self, trouble: &Trouble, so_far: SoFar) -> Next {
        match trouble {
            Trouble::Refused(failure) => {
                // TCP that never brought the list is not tried again soon.
                let useless_tcp = so_far.carrier == Carrier::TcpInstead && !so_far.is_known;
                let pause = if useless_tcp || is_not_offered(failure) {
                    LIST_RETRY
                } else {
                    RETRY_DELAY
                };
                self.no_list(failure.asked_pause().unwrap_or(pause))
            }
            Trouble::Unreadable => self.no_list(LIST_RETRY),
            // A list that is asked for again at once keeps what it showed.
            Trouble::Ended {
                resubscribe: Resubscribe::Now,
                ..
            } => trouble.usual(),
            Trouble::Ended { .. } | Trouble::NoTime => {
                self.tell_missing();
                match trouble.usual() {
                    Next::Never => Next::Again(LIST_RETRY),
                    next => next,
                }
            }
        }
    }

    /// The PBX accepted, but its NOTIFY did not come: some networks drop a UDP datagram that has to be
    /// sent in fragments.
    fn not_notified(&self, so_far: SoFar) -> Option<Next> {
        if so_far.is_known {
            return None;
        }
        match so_far.carrier {
            Carrier::Udp => Some(Next::OverTcp),
            // The mailbox subscription checks the line; this one was only another try.
            Carrier::TcpInstead if self.lines.is_silent(self.line_id) => {
                Some(self.no_list(RETRY_DELAY))
            }
            Carrier::TcpInstead => Some(self.no_list(LIST_RETRY)),
            Carrier::Stream => {
                // Until the list is there, or known to be missing, the lamps wait for it.
                self.tell_missing();
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::Presence;
    use crate::sip::transport::Peers;

    const LINE: LineId = LineId::from_u128(1);

    /// A list with one member, `101`, that has one call in this state.
    fn notify(is_first: bool, version: u32, state: &str) -> NotifyBody {
        let text = format!(
            "--B\r\nContent-Type: application/rlmi+xml\r\n\r\n<list version=\"{version}\" fullState=\"true\"><resource uri=\"sip:101@pbx\"><instance id=\"i\" state=\"active\" cid=\"c\"/></resource></list>\r\n--B\r\nContent-ID: <c>\r\nContent-Type: application/dialog-info+xml\r\n\r\n<dialog-info version=\"{version}\" state=\"full\"><dialog id=\"1\" call-id=\"x\" local-tag=\"l\" remote-tag=\"r\"><state>{state}</state></dialog></dialog-info>\r\n--B--\r\n"
        );
        NotifyBody {
            content_type: Some(String::from("multipart/related;boundary=B")),
            text,
            is_first,
            ..NotifyBody::default()
        }
    }

    /// RFC 4662 section 5.2: the versions of a subscription begin at 0, also those of the next one.
    #[test]
    fn a_new_subscription_to_the_list_counts_anew() {
        let (events, mut received) = unbounded_channel();
        let list = WatchedList {
            line_id: LINE,
            list: PbxList::Extensions,
            about: About::Lamps,
            named: String::from("blf@pbx"),
            target: String::from("blf@pbx"),
            lines: LineTable::new(
                Peers::default(),
                events.clone(),
                crate::NetworkBackend::System,
            ),
            events,
            pickups: PickupTargets::default(),
            heard: Arc::default(),
        };
        let mut lamp_after = |body: &NotifyBody| {
            list.heard(body).expect("our type");
            match received.try_recv().ok()? {
                SipEvent::List {
                    update: ListUpdate::Members { members, .. },
                    ..
                } => members[0].presence,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            lamp_after(&notify(true, 7, "early")),
            Some(Presence::Ringing)
        );
        assert!(list.pickups.ringing_at(LINE, "101").is_some());
        assert_eq!(lamp_after(&notify(false, 6, "confirmed")), None, "stale");
        assert_eq!(
            lamp_after(&notify(true, 0, "confirmed")),
            Some(Presence::Busy)
        );
        assert!(list.pickups.ringing_at(LINE, "101").is_none());
    }
}
