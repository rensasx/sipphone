//! Hands every request from the network to its owner: calls first, then subscriptions; what belongs to
//! nobody is answered here.

use rsipstack::sip::{Method, StatusCode};
use rsipstack::transaction::TransactionReceiver;
use rsipstack::transaction::transaction::Transaction;

use super::call::CallHub;
use super::line::LineTable;
use super::message::capabilities::{allow, capabilities};
use super::message::{Reply, names_dialog, refusal};
use super::subscription::Router;
use super::transport::peer_ip_of;

/// Serves incoming transactions until the endpoint stops.
pub(super) fn spawn(
    mut incoming: TransactionReceiver,
    lines: LineTable,
    subscriptions: Router,
    calls: CallHub,
) {
    tokio::spawn(async move {
        while let Some(tx) = incoming.recv().await {
            lines.heard_request(&tx);
            // Calls first: INVITEs and anything inside a call dialog.
            let Some(mut tx) = calls.route(tx) else {
                continue;
            };
            if tx.original.method != Method::Notify {
                let trusted = peer_ip_of(&tx).is_some_and(|ip| lines.is_trusted(ip));
                if !trusted {
                    tracing::debug!(
                        peer = ?peer_ip_of(&tx),
                        method = %tx.original.method,
                        "dropped out-of-dialog SIP request from untrusted source"
                    );
                    continue;
                }
            }
            // Nobody waits for an answer to an ACK.
            if tx.original.method == Method::Ack {
                continue;
            }
            let (status, headers) = answer(&tx, &subscriptions, calls.has_session_timers());
            if let Err(err) = tx.reply_with(status, headers, None).await {
                tracing::warn!(%err, method = %tx.original.method, "cannot answer an incoming request");
            }
        }
    });
}

/// The answer to a request that is not about a call we have.
fn answer(tx: &Transaction, subscriptions: &Router, timers: bool) -> Reply {
    let request = &tx.original;
    let no_such_call = || (StatusCode::CallTransactionDoesNotExist, Vec::new());
    match request.method {
        Method::Notify => {
            let answer = refusal(request, timers).unwrap_or_else(|| subscriptions.answer(request));
            // The PBX drops a subscription whose NOTIFY is refused: say why the lamps go out.
            if answer.0 != StatusCode::OK {
                tracing::info!(peer = ?peer_ip_of(tx), status = %answer.0, "refused a NOTIFY");
            }
            answer
        }
        // RFC 3261 section 12.2.2; these make no sense without a call.
        Method::Invite
        | Method::Bye
        | Method::Cancel
        | Method::Info
        | Method::PRack
        | Method::Update => no_such_call(),
        _ if names_dialog(request) => no_such_call(),
        Method::Options => {
            refusal(request, timers).unwrap_or_else(|| (StatusCode::OK, capabilities(timers)))
        }
        _ => (StatusCode::MethodNotAllowed, Vec::from(allow())),
    }
}
