//! Takes requests from the network to the calls they are about.

use std::sync::atomic::Ordering;

use rsipstack::dialog::dialog::DialogState;
use rsipstack::sip::{Header, Method, Request, StatusCode};
use rsipstack::transaction::transaction::Transaction;

use super::CallHub;
use super::helpers::reply_handle;
use crate::sip::message::capabilities::{allow, capabilities};
use crate::sip::message::{Reply, names_dialog, refusal, subscription_state};

/// The only event that a call reports: how a transfer went (RFC 3515 section 2.4.4).
const TRANSFER_EVENT: &str = "refer";

/// What a call has no use for, whatever its state (RFC 3261 section 8.2.1).
fn misplaced(request: &Request) -> Option<Reply> {
    match request.method {
        Method::Invite
        | Method::Ack
        | Method::Cancel
        | Method::Bye
        | Method::Update
        | Method::PRack
        | Method::Info
        | Method::Options => None,
        Method::Notify => unknown_notify(request),
        _ => Some((StatusCode::MethodNotAllowed, Vec::from(allow()))),
    }
}

/// RFC 6665 sections 4.1.3 and 8.2.1.
fn unknown_notify(request: &Request) -> Option<Reply> {
    let is_transfer = request.headers.iter().any(|header| {
        let Header::Event(event) = header else {
            return false;
        };
        let name = event.value().split(';').next().unwrap_or_default();
        name.trim().eq_ignore_ascii_case(TRANSFER_EVENT)
    });
    if !is_transfer {
        let known = Header::Other("Allow-Events".into(), TRANSFER_EVENT.into());
        return Some((StatusCode::BadEvent, vec![known]));
    }
    let is_whole = subscription_state(request).is_some();
    (!is_whole).then(|| (StatusCode::BadRequest, Vec::new()))
}

/// Answers a request that changes nothing in the call, whether it runs, rings or waits for its ACK.
/// Without an answer of ours the SIP stack would call the method unknown (501).
pub(super) async fn answer_aside(state: DialogState, timers: bool) {
    match state {
        DialogState::Info(_, _, handle) => {
            reply_handle(&handle, StatusCode::OK, Vec::new()).await;
        }
        DialogState::Options(_, _, handle) => {
            reply_handle(&handle, StatusCode::OK, capabilities(timers)).await;
        }
        // No transfer of ours is under way (RFC 6665 section 4.1.3).
        DialogState::Notify(_, _, handle) => {
            let status = StatusCode::CallTransactionDoesNotExist;
            reply_handle(&handle, status, Vec::new()).await;
        }
        _ => {}
    }
}

impl CallHub {
    /// Routes a request that belongs to a call: in-dialog requests and new INVITEs.
    /// Returns the transaction back when it is not a call matter.
    pub fn route(&self, mut tx: Transaction) -> Option<Transaction> {
        if let Some(dialog) = self.dialogs.match_dialog(&tx) {
            let refusal = self.refusal_in_dialog(&tx.original);
            tokio::spawn(async move {
                let mut dialog = dialog;
                let served = match refusal {
                    Some((status, headers)) => tx.reply_with(status, headers, None).await,
                    None => dialog.handle(&mut tx).await,
                };
                if let Err(err) = served {
                    tracing::warn!(%err, "in-dialog request failed");
                }
            });
            return None;
        }
        // With a tag of ours it belongs to a call that is no more, and gets a 481 (RFC 3261
        // section 12.2.2).
        if tx.original.method == Method::Invite && !names_dialog(&tx.original) {
            let call_id = self.counter.fetch_add(1, Ordering::Relaxed);
            let hub = self.for_call(call_id);
            tokio::spawn(async move { hub.incoming(tx).await });
            return None;
        }
        Some(tx)
    }

    /// Why a request inside a call is turned down before the call sees it.
    fn refusal_in_dialog(&self, request: &Request) -> Option<Reply> {
        let refused = refusal(request, self.has_session_timers());
        refused.or_else(|| misplaced(request)).or_else(|| {
            // A PRACK for a 180 that waits for none is a 481 (RFC 3262 section 3).
            let is_stray = request.method == Method::PRack && !self.unconfirmed.confirm(request);
            is_stray.then(|| (StatusCode::CallTransactionDoesNotExist, Vec::new()))
        })
    }
}
