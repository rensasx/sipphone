//! The life of one publication: tell, tell again when something changes or before it expires, and take
//! it back at the end.

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use rsipstack::platform::CancellationToken;
use rsipstack::sip::{
    CallId, Header, Method, Request, Response, StatusCode, StatusCodeKind, headers, typed,
};
use rsipstack::transaction::key::{TransactionKey, TransactionRole};
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transaction::{make_call_id, make_tag};
use rsipstack::transport::SipAddr;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::PublicationContext;
use super::document::{DOCUMENT, presence};
use crate::sip::call::LineActivity;
use crate::sip::line::exchange::{final_answer, granted, min_expires, own_uri, retry_after};
use crate::sip::line::params::LineParams;
use crate::sip::transport::way::{Way, way_to};

/// Pause before a publication that got no useful answer is tried again.
const RETRY_DELAY: Duration = Duration::from_secs(60);
/// How long before its end a publication is refreshed, as far as it is granted for longer.
const AHEAD: Duration = Duration::from_secs(30);

/// The entity-tag of a publication (RFC 3903 section 11.3).
const ETAG: &str = "SIP-ETag";
const IF_MATCH: &str = "SIP-If-Match";

/// What one PUBLISH is for (RFC 3903 section 4).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    /// The first one, or another state.
    Tell(LineActivity),
    /// The same state for longer.
    Refresh,
    Remove,
}

/// Asking again would not change this answer.
fn is_final(status: &StatusCode) -> bool {
    matches!(
        status.code(),
        403 | 404 | 405 | 415 | 481 | 489 | 501 | 603 | 604
    )
}

fn refresh_after(granted_secs: u32) -> Duration {
    let granted = Duration::from_secs(granted_secs.into());
    granted
        .saturating_sub(AHEAD)
        .max(granted / 2)
        .max(Duration::from_secs(1))
}

/// Completes at `due`, or never without one.
async fn at(due: Option<Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => pending().await,
    }
}

pub(super) struct Publication {
    params: Arc<LineParams>,
    ctx: PublicationContext,
    /// Names what the PBX keeps of us; a new one with every answer.
    etag: Option<String>,
    /// What the PBX was last told, and took.
    told: Option<LineActivity>,
    /// The time to ask for, in seconds.
    requested: u32,
    /// When the next PUBLISH is due; `None`: the PBX takes none.
    due: Option<Instant>,
    call_id: CallId,
    local_tag: String,
    /// Names this phone among those of the user.
    tuple: String,
    seq: u32,
}

impl Publication {
    pub fn new(params: Arc<LineParams>, ctx: PublicationContext) -> Self {
        let option = &ctx.endpoint.option;
        Self {
            etag: None,
            told: None,
            requested: params.expires_secs,
            due: Some(Instant::now()),
            call_id: make_call_id(option.callid_suffix.as_deref(), option.callid_format),
            local_tag: make_tag().to_string(),
            tuple: format!("t{}", make_tag()),
            seq: 0,
            params,
            ctx,
        }
    }

    pub async fn run(mut self, stop: CancellationToken, refresh: Arc<Notify>) {
        let mut activity = self.ctx.activity.clone();
        loop {
            let due = self.due;
            tokio::select! {
                () = stop.cancelled() => break,
                // One that the PBX does not take stays off.
                changed = activity.changed(), if due.is_some() => {
                    if changed.is_err() {
                        break;
                    }
                    // Another line may be the one that has changed.
                    if self.told.as_ref().is_some_and(|told| *told != self.state()) {
                        self.publish().await;
                    }
                }
                () = refresh.notified(), if due.is_some() => self.publish().await,
                () = at(due) => self.publish().await,
            }
        }
        if self.etag.is_some() {
            let limit = self.ctx.stop_timeout;
            let last = self.send(&Purpose::Remove);
            if tokio::time::timeout(limit, last).await.is_err() {
                tracing::debug!("the PBX did not say that it has forgotten our state");
            }
        }
    }

    fn state(&self) -> LineActivity {
        self.ctx.activity.borrow().of(self.params.line_id)
    }

    /// Only one PUBLISH is ever on its way (section 4): what changes meanwhile waits for its answer.
    async fn publish(&mut self) {
        if let Some(params) = self.ctx.lines.found_way(&self.params) {
            self.params = Arc::new(params);
        }
        let state = self.state();
        let is_told = self.etag.is_some() && self.told.as_ref() == Some(&state);
        let purpose = if is_told {
            Purpose::Refresh
        } else {
            Purpose::Tell(state)
        };
        match self.send(&purpose).await {
            Ok(resp) => self.answered(purpose, &resp),
            Err(reason) => {
                tracing::debug!(line_id = %self.params.line_id, reason, "our state is not told");
                self.due = Some(Instant::now() + RETRY_DELAY);
            }
        }
    }

    fn answered(&mut self, purpose: Purpose, resp: &Response) {
        let now = Instant::now();
        if resp.status_code.kind() == StatusCodeKind::Successful {
            if let Purpose::Tell(state) = purpose {
                self.told = Some(state);
            }
            // Without the tag it cannot be changed, only told anew.
            self.etag = etag_of(resp);
            self.due = Some(now + refresh_after(granted(resp).unwrap_or(self.requested)));
            return;
        }
        // Whatever the PBX says, a refresh or a change has not reached the state it keeps.
        match (resp.status_code.code(), min_expires(resp)) {
            // Section 5: it is gone, so it is published anew, never tried again as it was.
            (412, _) if self.etag.take().is_some() => self.due = Some(now),
            (423, Some(min)) if min > self.requested => {
                self.requested = min;
                self.due = Some(now);
            }
            _ if is_final(&resp.status_code) => {
                tracing::info!(line_id = %self.params.line_id, status = %resp.status_code, "the PBX does not take our state");
                self.etag = None;
                self.due = None;
            }
            _ => {
                let pause = retry_after(resp).map(|secs| Duration::from_secs(secs.into()));
                self.due = Some(now + pause.unwrap_or(RETRY_DELAY).max(Duration::from_secs(1)));
            }
        }
    }

    async fn send(&mut self, purpose: &Purpose) -> Result<Response, String> {
        let endpoint = &self.ctx.endpoint;
        let hop = self.ctx.lines.server_in_use(&self.params).await;
        let hop = hop.map_err(|err| err.to_string())?;
        // The host name of a server cannot be sent to; `to` has its address.
        let way = way_to(self.ctx.lines.network(), endpoint, &hop).await;
        let Way { connection, to, .. } = way.map_err(|err| err.to_string())?;
        if let Ok(sock) = std::net::SocketAddr::try_from(to.addr.clone()) {
            self.ctx.lines.trust(self.params.line_id, sock.ip());
        }
        let via = endpoint.get_via(Some(connection.get_addr().clone()), None);
        let via = via.map_err(|err| err.to_string())?;
        self.seq += 1;
        let request = self.request(purpose, via);
        self.exchange(request, to).await
    }

    async fn exchange(&mut self, request: Request, to: SipAddr) -> Result<Response, String> {
        let key = TransactionKey::from_request(&request, TransactionRole::Client);
        let key = key.map_err(|err| err.to_string())?;
        let tx = Transaction::new_client(key, request, self.ctx.endpoint.clone(), None);
        final_answer(tx, &self.params, &mut self.seq, to).await
    }

    fn request(&self, purpose: &Purpose, via: typed::Via) -> Request {
        let mut aor = own_uri(&self.params);
        // An address of record names neither (RFC 3261 section 19.1.1): the presence server would take it
        // for somebody else. The way is chosen by the destination of the transaction.
        aor.host_with_port.port = None;
        aor.params.clear();
        let from = typed::From {
            display_name: None,
            uri: aor.clone(),
            params: vec![],
        };
        let to = typed::To {
            display_name: None,
            uri: aor.clone(),
            params: vec![],
        };
        let entity = aor.to_string();
        let mut request = self.ctx.endpoint.make_request(
            Method::Publish,
            aor,
            via,
            from.with_tag(self.local_tag.clone().into()),
            to,
            self.seq,
            Some(self.call_id.clone()),
        );
        let headers = &mut request.headers;
        headers.unique_push(Header::Event("presence".into()));
        let expires = match purpose {
            Purpose::Remove => 0,
            Purpose::Tell(_) | Purpose::Refresh => self.requested,
        };
        headers.unique_push(headers::Expires::from(expires).into());
        if let Some(etag) = &self.etag {
            headers.unique_push(Header::Other(IF_MATCH.into(), etag.clone()));
        }
        // Sections 4.3 and 4.5: neither a refresh nor a removal has a body.
        if let Purpose::Tell(state) = purpose {
            let body = presence(&entity, &self.tuple, state);
            headers.unique_push(Header::ContentType(DOCUMENT.into()));
            headers.unique_push(Header::ContentLength((body.len() as u32).into()));
            request.body = body.into_bytes();
        }
        request
    }
}

fn etag_of(resp: &Response) -> Option<String> {
    resp.headers.iter().find_map(|header| match header {
        Header::Other(name, value) if name.eq_ignore_ascii_case(ETAG) => {
            Some(value.trim().to_owned()).filter(|tag| !tag.is_empty())
        }
        _ => None,
    })
}
