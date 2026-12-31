//! One SUBSCRIBE transaction: initial, refresh and `Expires: 0` (RFC 6665 §4.1).

use rsipstack::sip::{
    Auth, Header, HostWithPort, Method, Request, Scheme, StatusCodeKind, Uri, typed,
};
use rsipstack::transaction::key::{TransactionKey, TransactionRole};
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transport::SipAddr;

use super::SubscriptionContext;
use super::dialog::{Dialog, Target};
use super::package::{EventPackage, Failure, RequestBody};
use crate::sip::line::exchange::{final_answer, granted, min_expires, own_uri, retry_after};
use crate::sip::line::params::{LineParams, contact_transport_params};
use crate::sip::message::phrase;
use crate::sip::transport::way::{Way, way_to};

/// What a SUBSCRIBE asks for, and how.
pub(super) struct Asked<'a> {
    pub params: &'a LineParams,
    pub package: &'a dyn EventPackage,
    /// The line uses UDP but this subscription uses TCP.
    pub over_tcp: bool,
}

/// Builds `sip:<extension>@<server>` from the line's registrar URI and `ext@host`.
fn target_uri(server: &Uri, target: &str) -> Result<Uri, String> {
    let (user, _) = target
        .split_once('@')
        .filter(|(user, _)| !user.is_empty())
        .ok_or_else(|| format!("{target} is not user@host"))?;
    // No `;transport=` here: the transport is chosen by the explicit destination of the transaction.
    let mut uri = server.clone();
    uri.params.clear();
    uri.auth = Some(Auth {
        user: user.to_owned(),
        password: None,
    });
    Ok(uri)
}

const TIMEOUT: u16 = 408;

pub(super) fn refused(resp: &rsipstack::sip::Response) -> Failure {
    Failure {
        status: Some(resp.status_code.code()).filter(|code| *code != TIMEOUT),
        reason: format!("PBX answered {}", phrase(&resp.status_code)),
        ..Failure::default()
    }
}

/// The first hop: the server of the line when it names one, else the dialog's first route, else the
/// registrar.
async fn first_hop(
    ctx: &SubscriptionContext,
    params: &LineParams,
    route: Option<&Uri>,
) -> Result<SipAddr, Failure> {
    let server = ctx.lines.server_in_use(params).await;
    let server = server.map_err(Failure::local)?;
    match route {
        Some(route) => {
            let mut addr = SipAddr::try_from(route).map_err(Failure::local)?;
            addr.r#type = server.r#type;
            Ok(addr)
        }
        None => Ok(server),
    }
}

/// The next SUBSCRIBE of the dialog, sent from `own_host`.
fn build_request(
    ctx: &SubscriptionContext,
    asked: &Asked<'_>,
    aor: Uri,
    (dialog, path): (&mut Dialog, Target),
    (via, own_host): (typed::Via, HostWithPort),
    (expires, body): (u32, Option<&RequestBody>),
) -> Request {
    let (params, package) = (asked.params, asked.package);
    let public_addr = ctx
        .lines
        .public_address(params.line_id)
        // It was learned over UDP and means nothing for a TCP connection.
        .filter(|_| !asked.over_tcp);
    let own_uri = own_uri(params);
    dialog.seq += 1;
    let mut to = typed::To {
        display_name: None,
        uri: aor.clone(),
        params: vec![],
    };
    if let Some(tag) = &dialog.remote_tag {
        to = to.with_tag(tag.clone().into());
    }
    let contact = typed::Contact {
        display_name: None,
        uri: Uri {
            auth: own_uri.auth.clone(),
            scheme: Some(Scheme::Sip),
            host_with_port: public_addr.unwrap_or(own_host),
            params: contact_transport_params(params.transport),
            headers: vec![],
        },
        params: vec![],
    };
    let from = typed::From {
        display_name: None,
        uri: own_uri,
        params: vec![],
    }
    .with_tag(dialog.local_tag.clone().into());

    let mut request = ctx.endpoint.make_request(
        Method::Subscribe,
        path.request_uri.unwrap_or(aor),
        via,
        from,
        to,
        dialog.seq,
        None,
    );
    let headers = &mut request.headers;
    headers.unique_push(dialog.call_id.clone().into());
    headers.unique_push(contact.into());
    // RFC 6665 §4.2.1: every SUBSCRIBE names its event package and the body type it accepts.
    headers.unique_push(Header::Event(package.event().into()));
    if !package.option_tags().is_empty() {
        headers.unique_push(Header::Supported(package.option_tags().join(", ").into()));
    }
    headers.unique_push(Header::Accept(package.accepts().join(", ").into()));
    headers.unique_push(rsipstack::sip::headers::Expires::from(expires).into());
    for route in path.routes {
        headers.push(route);
    }
    if let Some(RequestBody { content_type, text }) = body {
        headers.unique_push(Header::ContentType((*content_type).into()));
        headers.unique_push(Header::ContentLength((text.len() as u32).into()));
        request.body = text.clone().into_bytes();
    }
    request
}

/// Sends one SUBSCRIBE and returns the granted expiry in seconds.
/// The first request goes to the registrar; later ones to the dialog's remote target through its route set.
pub(super) async fn subscribe(
    ctx: &SubscriptionContext,
    asked: &Asked<'_>,
    dialog: &mut Dialog,
    expires: u32,
) -> Result<u32, Failure> {
    let (endpoint, params) = (&ctx.endpoint, asked.params);
    let aor = target_uri(&params.server, asked.package.target()).map_err(Failure::local)?;
    let path = dialog.target();
    let route = path.next_hop.as_ref();
    let route = route.filter(|_| params.follows_routes());
    let by_settings = route.is_none();
    let hop = first_hop(ctx, params, route).await?;
    // `destination` carries the IP address; a host name cannot be sent to by a UDP socket.
    let way = way_to(ctx.lines.network(), endpoint, &hop).await;
    let Way {
        connection,
        to: destination,
        own_host,
    } = way.map_err(Failure::local)?;
    // A route comes from the network: what it names is not a server of the line for that.
    if by_settings && let Ok(sock) = std::net::SocketAddr::try_from(destination.addr.clone()) {
        ctx.lines.trust(params.line_id, sock.ip());
    }
    let via = endpoint
        .get_via(Some(connection.get_addr().clone()), None)
        .map_err(Failure::local)?;
    // The last SUBSCRIBE only ends the subscription.
    let body = asked.package.request_body().filter(|_| expires > 0);
    let wanted = (expires, body.as_ref());
    let request = build_request(ctx, asked, aor, (dialog, path), (via, own_host), wanted);

    let key =
        TransactionKey::from_request(&request, TransactionRole::Client).map_err(Failure::local)?;
    let tx = Transaction::new_client(key, request, endpoint.clone(), None);
    let granted = await_answer(tx, params, dialog, destination, expires).await?;
    if let Some(body) = &body {
        asked.package.taken(body);
    }
    Ok(granted)
}

/// Sends the request and learns from the final answer.
async fn await_answer(
    tx: Transaction,
    params: &LineParams,
    dialog: &mut Dialog,
    destination: SipAddr,
    expires: u32,
) -> Result<u32, Failure> {
    let answer = final_answer(tx, params, &mut dialog.seq, destination).await;
    let resp = answer.map_err(Failure::local)?;
    if resp.status_code.kind() == StatusCodeKind::Successful {
        dialog.learn_from_2xx(&resp);
        return Ok(granted(&resp).unwrap_or(expires));
    }
    Err(Failure {
        retry_after: retry_after(&resp),
        min_expires: min_expires(&resp),
        ..refused(&resp)
    })
}
