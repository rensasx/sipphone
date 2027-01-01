//! Pure SIP/URI/socket helpers for call dialogs.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;

use rsipstack::dialog::authenticate::Credential;
use rsipstack::dialog::dialog::{DialogState, TerminatedReason};
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Auth, Header, Request, StatusCode, Uri};
use rsipstack::transaction::transaction::Transaction;
use tokio::net::UdpSocket;

use super::identity::{self, Identity};
use crate::CallEnd;
use crate::contract::one_line;
use crate::error::{SipError, SipResult};
use crate::media::rtp::socket;
use crate::sip::line::params::LineParams;
use crate::sip::message::capabilities::has_tag;
use crate::sip::message::phrase;

/// The far end may write anything here; more than this is no name.
const MAX_SOFTWARE_CHARS: usize = 80;

pub(super) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub(super) async fn reply_handle(
    handle: &rsipstack::dialog::dialog::TransactionHandle,
    status: StatusCode,
    headers: Vec<Header>,
) {
    if let Err(err) = handle.respond(status, Some(headers), None).await {
        tracing::warn!(%err, "cannot answer an in-dialog request");
    }
}

pub(super) fn headers_of(headers: &rsipstack::sip::Headers) -> Vec<rsipstack::sip::Header> {
    headers.iter().cloned().collect()
}

/// Whether the `Allow` of these headers names the method (RFC 3261 section 20.5).
pub(super) fn allows(headers: &[Header], method: &str) -> bool {
    headers
        .iter()
        .any(|h| matches!(h, Header::Allow(methods) if has_tag(methods.value(), method)))
}

/// What the sender of these headers says it runs on (RFC 3261 sections 20.35 and 20.41).
pub(super) fn software_of(headers: &[Header]) -> Option<String> {
    let said = headers.iter().find_map(|header| match header {
        Header::Server(server) => Some(server.value()),
        Header::UserAgent(agent) => Some(agent.value()),
        _ => None,
    })?;
    let said = one_line(said, MAX_SOFTWARE_CHARS);
    (!said.is_empty()).then_some(said)
}

pub(super) fn sip_err(err: impl std::fmt::Display) -> SipError {
    SipError::Sip(err.to_string())
}

/// A random number from zero to `most`; zero without a source of random numbers.
pub(super) fn random_up_to(most: u32) -> u32 {
    let random = getrandom::u32().unwrap_or_else(|err| {
        tracing::warn!(%err, "no random numbers");
        0
    });
    random % (most + 1)
}

/// The number in the `o=` line that tells one SDP session from every other one (RFC 8866 section
/// 5.2). Random, because two calls may begin at the same moment; below 2^62, so that it fits into the
/// signed 64 bits of RFC 3264 section 5.
pub(super) fn session_id() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    getrandom::u64().map_or_else(
        |err| {
            tracing::warn!(%err, "no random numbers; the clock names the SDP session");
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            now.map_or(1, |since| since.as_secs())
        },
        |random| random >> 2,
    )
}

pub(super) fn credential(params: &LineParams) -> Credential {
    Credential {
        username: params.username.clone(),
        password: params.password.to_string(),
        realm: None,
        auth_username: params.auth_username.clone(),
    }
}

/// `sip:<target>@<domain>` for a number or extension; `user@host` is used as typed.
pub(super) fn callee_uri(params: &LineParams, target: &str) -> SipResult<Uri> {
    let target = target.trim().trim_start_matches("sip:");
    let bad = || SipError::Sip(format!("'{target}' is not a dialable number"));
    if target.is_empty()
        || target.contains(|c: char| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, ';' | '?' | '<' | '>' | '/' | '\\' | '"')
        })
    {
        return Err(bad());
    }
    // `#` and `%` must be escaped inside the user part (RFC 3261 §25.1).
    let escape = |s: &str| s.replace('%', "%25").replace('#', "%23");
    let text = match target.split_once('@') {
        Some((user, host)) if !user.is_empty() && !host.is_empty() => {
            format!("sip:{}@{host}", escape(user))
        }
        Some(_) => return Err(bad()),
        None => {
            let mut server = params.server.clone();
            server.params.clear();
            server.auth = Some(Auth {
                user: escape(target),
                password: None,
            });
            return Ok(server);
        }
    };
    Uri::try_from(text).map_err(|_| bad())
}

/// Who the PBX says the far end is. The standard header (RFC 3325) beats `Remote-Party-ID`, which
/// never became one.
pub(super) fn asserted_identity(request: &rsipstack::sip::Request) -> Option<Identity> {
    ["P-Asserted-Identity", "Remote-Party-ID"]
        .into_iter()
        .find_map(|wanted| {
            request
                .headers
                .iter()
                .filter(|header| header.name().eq_ignore_ascii_case(wanted))
                .find_map(|header| identity::parse(header.value()))
        })
}

pub(super) fn caller_of(request: &rsipstack::sip::Request) -> (String, Option<String>) {
    // What the PBX asserts beats what the caller wrote.
    let asserted = asserted_identity(request);
    let from = request.from_header().ok();
    let number = from
        .and_then(|f| f.uri().ok())
        .and_then(|u| identity::shown(&u.auth?.user))
        .unwrap_or_default();
    let name = from
        .and_then(|f| f.typed().ok())
        .and_then(|f| identity::shown(&f.display_name?));
    match asserted {
        Some(identity) => (identity.number, identity.name.or(name)),
        None => (number, name),
    }
}

pub(super) async fn reply(tx: &mut Transaction, status: StatusCode) {
    refuse(tx, status, Vec::new()).await;
}

/// Who the call was for, before it was sent on to us.
pub(super) fn diverted_from(invite: &Request) -> Option<String> {
    let mut headers = invite.headers.iter();
    let header = headers.find(|header| header.name().eq_ignore_ascii_case("Diversion"))?;
    super::identity::diverted_from(header.value())
}

/// Answers an INVITE that will not become a call; the headers say why.
pub(super) async fn refuse(tx: &mut Transaction, status: StatusCode, headers: Vec<Header>) {
    if let Err(err) = tx.reply_with(status, headers, None).await {
        tracing::warn!(%err, "cannot answer an incoming INVITE");
    }
}

pub(super) async fn bind_rtp(local_ip: IpAddr) -> SipResult<UdpSocket> {
    let any: IpAddr = match local_ip {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = socket::bind_udp((any, 0).into()).map_err(sip_err)?;
    UdpSocket::from_std(socket).map_err(sip_err)
}

pub(super) fn end_from_reason(state: &DialogState) -> CallEnd {
    match state {
        DialogState::Terminated(_, reason) => match reason {
            TerminatedReason::UacBye => CallEnd::LocalHangup,
            TerminatedReason::UasBye => CallEnd::RemoteHangup,
            TerminatedReason::UacCancel => CallEnd::LocalHangup,
            TerminatedReason::UasBusy | TerminatedReason::UacBusy => CallEnd::Busy,
            TerminatedReason::UasDecline => CallEnd::Declined,
            TerminatedReason::Timeout => CallEnd::Failed("no answer".into()),
            TerminatedReason::ProxyAuthRequired => CallEnd::Failed("authentication failed".into()),
            TerminatedReason::ProxyError(code)
            | TerminatedReason::UacOther(code)
            | TerminatedReason::UasOther(code) => match code {
                StatusCode::BusyHere | StatusCode::BusyEverywhere => CallEnd::Busy,
                StatusCode::Decline | StatusCode::Forbidden => CallEnd::Declined,
                _ => CallEnd::Failed(format!("PBX answered {}", phrase(code))),
            },
        },
        _ => CallEnd::RemoteHangup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_far_end_is_named_by_either_header_and_cannot_fill_the_screen() {
        let server = Header::Server(String::from(" PBX 1.2\u{7} ").into());
        let agent = Header::UserAgent(String::from("Phone 3").into());
        assert_eq!(software_of(&[server]).as_deref(), Some("PBX 1.2"));
        assert_eq!(software_of(&[agent]).as_deref(), Some("Phone 3"));
        assert_eq!(software_of(&[]), None);
        assert_eq!(
            software_of(&[Header::Server(String::from("  ").into())]),
            None
        );
        let endless = Header::Server("ą".repeat(5000).into());
        let said = software_of(&[endless]).unwrap();
        assert_eq!(said.chars().count(), MAX_SOFTWARE_CHARS);
    }
}
