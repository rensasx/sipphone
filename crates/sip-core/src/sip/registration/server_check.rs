//! Asks the server of a registered line whether it is still there (OPTIONS, RFC 3261 §11). UDP tells
//! nobody that the server is gone, and a TCP connection outlives a pulled cable. The question also keeps
//! the NAT binding open, and its answer shows when that has changed (RFC 5626 section 4.4.2 asks the
//! same of a STUN answer).

use std::net::SocketAddr;
use std::time::Duration;

use rsipstack::sip::{
    Auth, HostWithPort, Method, Response, SipMessage, StatusCode, StatusCodeKind, typed,
};
use rsipstack::transaction::endpoint::EndpointInnerRef;
use rsipstack::transaction::key::{TransactionKey, TransactionRole};
use rsipstack::transaction::make_tag;
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transport::SipAddr;
use rsipstack::transport::connection::SipConnection;

use super::LineContext;
use super::seen_address::{SeenAddress, seen_in};
use crate::sip::line::params::LineParams;

/// Time for the answer. A late one does no harm: the line only registers earlier than it had to.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// Completes when a REGISTER has to clear something up: the server leaves a question unanswered, or it
/// sees us at another address, which is returned. Silence alone does not mean that the server is gone,
/// some ignore OPTIONS. `flow` is the connection the line is registered over; a question on another one
/// would say nothing about it.
pub(super) async fn in_doubt(
    ctx: &LineContext,
    params: &LineParams,
    (flow, proxy): (Option<&SipConnection>, Option<SocketAddr>),
    known: &SeenAddress,
) -> Option<HostWithPort> {
    let interval = ctx.server_check_interval;
    if interval.is_zero() {
        std::future::pending::<()>().await;
    }
    loop {
        tokio::time::sleep(interval).await;
        let question = ask(&ctx.endpoint, params, flow, proxy);
        match tokio::time::timeout(ANSWER_WAIT, question).await {
            Ok(Ok(Some(answer))) => {
                if let Some(seen) = seen_in(&answer).filter(|seen| known.is_news(seen)) {
                    tracing::info!(line_id = %params.line_id, %seen, "the server sees the line at another address");
                    return Some(seen);
                }
            }
            Ok(Err(err)) => {
                tracing::warn!(line_id = %params.line_id, %err, "the server could not be asked");
                return None;
            }
            Ok(Ok(None)) | Err(_) => {
                tracing::info!(line_id = %params.line_id, "the server did not answer OPTIONS");
                return None;
            }
        }
    }
}

/// Any answer will do, a refusal too: it comes from a server that runs.
async fn ask(
    endpoint: &EndpointInnerRef,
    params: &LineParams,
    flow: Option<&SipConnection>,
    proxy: Option<SocketAddr>,
) -> Result<Option<Response>, String> {
    let connection = flow.ok_or("the line has no way to its server")?;
    let mut destination = SipAddr::from(proxy.ok_or("the server has no address")?);
    destination.r#type = connection.get_addr().r#type;
    let via = endpoint
        .get_via(Some(connection.get_addr().clone()), None)
        .map_err(|err| err.to_string())?;
    let mut own_uri = params.server.clone();
    own_uri.auth = Some(Auth {
        user: params.username.clone(),
        password: None,
    });
    let from = typed::From {
        display_name: None,
        uri: own_uri,
        params: vec![],
    }
    .with_tag(make_tag());
    let to = typed::To {
        display_name: None,
        uri: params.server.clone(),
        params: vec![],
    };
    let server = params.server.clone();
    let request = endpoint.make_request(Method::Options, server, via, from, to, 1, None);
    let key = TransactionKey::from_request(&request, TransactionRole::Client)
        .map_err(|err| err.to_string())?;
    let mut tx = Transaction::new_client(key, request, endpoint.clone(), Some(connection.clone()));
    tx.destination = Some(destination);
    tx.send().await.map_err(|err| err.to_string())?;
    while let Some(message) = tx.receive().await {
        if let SipMessage::Response(resp) = message
            && resp.status_code.kind() != StatusCodeKind::Provisional
        {
            // `rsipstack` makes up a 408 when nothing came.
            return Ok(Some(resp).filter(|resp| resp.status_code != StatusCode::RequestTimeout));
        }
    }
    Ok(None)
}
