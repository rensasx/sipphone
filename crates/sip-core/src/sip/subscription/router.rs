//! Takes each NOTIFY to the subscription it belongs to, and answers it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{Header, Request, StatusCode};
use tokio::sync::mpsc::UnboundedSender;

use super::RETRY_DELAY;
use super::package::{EventPackage, NotifyBody, Signal};
use crate::LineId;
use crate::sip::line::LineTable;
use crate::sip::message::capabilities::ALLOWED_EVENTS;
use crate::sip::message::subscription_state::{State, SubscriptionState};
use crate::sip::message::{Reply, content_type, dialog_tags, subscription_state};

/// After `Expires: 0` the notifier still sends a final NOTIFY; it is accepted for this long
/// (RFC 6665 Timer N, 64 x T1 = 32 s).
const NOTIFY_LINGER: Duration = Duration::from_secs(32);

/// The running subscriptions by Call-ID, shared by their tasks and by who receives the NOTIFYs.
#[derive(Clone)]
pub(in crate::sip) struct Router {
    watches: Arc<Mutex<HashMap<String, Watch>>>,
    lines: LineTable,
}

/// What it takes to match and judge a NOTIFY (RFC 6665 section 4.4.1).
pub(super) struct Watch {
    line_id: LineId,
    local_tag: String,
    /// Learned from the 2xx or from the first NOTIFY, whichever comes first.
    remote_tag: Option<String>,
    last_cseq: Option<u32>,
    package: Arc<dyn EventPackage>,
    /// `Expires: 0` was sent: only the final NOTIFY is expected.
    closing: bool,
    signals: UnboundedSender<Signal>,
}

impl Watch {
    pub fn new(
        line_id: LineId,
        local_tag: String,
        package: Arc<dyn EventPackage>,
        signals: UnboundedSender<Signal>,
    ) -> Self {
        Self {
            line_id,
            local_tag,
            remote_tag: None,
            last_cseq: None,
            package,
            closing: false,
            signals,
        }
    }

    fn signal(&self, signal: Signal) {
        if self.signals.send(signal).is_err() {
            tracing::debug!("the subscription task has ended");
        }
    }

    /// Hands a NOTIFY that belongs here to the package and to the task.
    fn deliver(&self, state: SubscriptionState, request: &Request, is_first: bool) -> Reply {
        if state.state == State::Terminated {
            let resubscribe = state.resubscribe(RETRY_DELAY);
            self.signal(Signal::Ended {
                reason: state.reason,
                resubscribe,
            });
            return plain(StatusCode::OK);
        }
        let notify = NotifyBody {
            content_type: content_type(request),
            text: String::from_utf8_lossy(&request.body).into_owned(),
            is_pending: state.state == State::Pending,
            is_first,
        };
        let Ok(signals) = self.package.heard(&notify) else {
            let accepted = self.package.accepts().join(", ");
            return (
                StatusCode::UnsupportedMediaType,
                vec![Header::Accept(accepted.into())],
            );
        };
        let left = state.expires.map(Signal::Expires);
        left.into_iter()
            .chain(signals)
            .for_each(|signal| self.signal(signal));
        plain(StatusCode::OK)
    }
}

fn plain(status: StatusCode) -> Reply {
    (status, Vec::new())
}

/// Whether the NOTIFY is for one of the event packages we subscribe to.
fn is_known_event(request: &Request) -> bool {
    request.headers.iter().any(|header| {
        matches!(header, Header::Event(event) if ALLOWED_EVENTS
            .split(", ")
            .any(|name| event.value().trim().eq_ignore_ascii_case(name)))
    })
}

impl Router {
    pub fn new(lines: LineTable) -> Self {
        Self {
            watches: Arc::default(),
            lines,
        }
    }

    fn watches(&self) -> MutexGuard<'_, HashMap<String, Watch>> {
        self.watches.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// NOTIFYs of this dialog are for `watch` from now on.
    pub(super) fn open(&self, call_id: &str, watch: Watch) {
        self.watches().insert(call_id.to_owned(), watch);
    }

    /// The 2xx has named the other end of the dialog.
    pub(super) fn established(&self, call_id: &str, remote_tag: Option<&String>) {
        if let Some(watch) = self.watches().get_mut(call_id) {
            watch.remote_tag = remote_tag.cloned();
        }
    }

    pub(super) fn forget(&self, call_id: &str) {
        self.watches().remove(call_id);
    }

    /// Goes on answering for the final NOTIFY of an ended subscription, then forgets it.
    pub(super) fn close(&self, call_id: String) {
        if let Some(watch) = self.watches().get_mut(&call_id) {
            watch.closing = true;
        }
        let router = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(NOTIFY_LINGER).await;
            router.forget(&call_id);
        });
    }

    /// Applies a NOTIFY to its subscription and returns the answer.
    pub fn answer(&self, request: &Request) -> Reply {
        if !is_known_event(request) {
            return (
                StatusCode::BadEvent,
                vec![Header::Other("Allow-Events".into(), ALLOWED_EVENTS.into())],
            );
        }
        let Some(state) = subscription_state(request) else {
            return plain(StatusCode::BadRequest);
        };
        let Ok(call_id) = request.call_id_header().map(|h| h.value().to_owned()) else {
            return plain(StatusCode::BadRequest);
        };
        let (to_tag, from_tag) = dialog_tags(request);
        let cseq = request.cseq_header().ok().and_then(|c| c.seq().ok());

        let mut watches = self.watches();
        // A NOTIFY belongs to a subscription if Call-ID and both tags match.
        let Some(watch) = watches.get_mut(&call_id).filter(|w| {
            to_tag.as_deref() == Some(w.local_tag.as_str())
                && w.remote_tag
                    .as_ref()
                    .is_none_or(|known| Some(known) == from_tag.as_ref())
        }) else {
            return plain(StatusCode::CallTransactionDoesNotExist);
        };
        if watch.remote_tag.is_none() {
            watch.remote_tag = from_tag;
        }
        // RFC 6665 §4.1.2.3: a NOTIFY whose CSeq is not higher than the last one is answered but ignored.
        if let (Some(last), Some(now)) = (watch.last_cseq, cseq)
            && now <= last
        {
            return plain(StatusCode::OK);
        }
        self.lines.heard(watch.line_id);
        let is_first = watch.last_cseq.is_none();
        watch.last_cseq = cseq.or(watch.last_cseq);
        if watch.closing {
            return plain(StatusCode::OK);
        }
        watch.deliver(state, request, is_first)
    }
}

#[cfg(test)]
mod tests;
