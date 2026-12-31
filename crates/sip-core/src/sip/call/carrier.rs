//! What carries an INVITE of a UDP line: UDP, however long it is. RFC 3261 section 18.1.1 wants one
//! that does not fit into a single packet to go over TCP, because networks often lose a datagram that
//! has to be sent in fragments. `SipLine::long_invite_over_tcp` turns that on. It is off, because
//! Asterisk ties a line to one transport: it answers such a call over TCP and then sends no BYE.
//!
//! When it is on, a call that began over TCP stays on that connection. In one that began over UDP only
//! the long INVITE itself changes over; behind a proxy that stays in the path (a route set) it cannot,
//! because the SIP stack takes the next hop from the route.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rsipstack::dialog::dialog::DialogSnapshot;
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, Param, Request, Transport};
use rsipstack::transport::SipAddr;
use tokio::time::Instant;

use super::CallHub;
use super::helpers::{lock, sip_err};
use crate::error::SipResult;
use crate::sip::line::params::LineParams;
use crate::sip::transport::way::way_to;

/// The longest request that may go over UDP (RFC 3261 section 18.1.1).
const UDP_LIMIT_BYTES: usize = 1300;
/// The INVITE is sent again with the answer to the server's challenge, which is about this long: two
/// SHA-256 hashes in hex, a nonce, an opaque and the names.
const AUTHORIZATION_BYTES: usize = 300;
/// The part of a request inside a call that is alike in all of them: the Via, the User-Agent, the
/// names of the headers and the short ones.
const FIXED_BYTES: usize = 300;
/// How long a call waits for the TCP connection. A server without TCP refuses it at once; only a
/// firewall says nothing.
const CONNECT_WAIT: Duration = Duration::from_secs(1);
/// How long a server is taken to have no TCP after it did not work.
const RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// The servers whose TCP did not work, and when that was.
#[derive(Clone, Default)]
pub(super) struct WithoutTcp(Arc<Mutex<HashMap<SocketAddr, Instant>>>);

impl WithoutTcp {
    fn remember(&self, server: SocketAddr) {
        lock(&self.0).insert(server, Instant::now());
    }

    fn contains(&self, server: SocketAddr) -> bool {
        lock(&self.0)
            .get(&server)
            .is_some_and(|failed| failed.elapsed() < RETRY_AFTER)
    }
}

fn is_udp(hop: &SipAddr) -> bool {
    matches!(hop.r#type, None | Some(Transport::Udp))
}

fn address_of(hop: &SipAddr) -> Option<SocketAddr> {
    hop.addr.clone().try_into().ok()
}

impl CallHub {
    /// The INVITE as it goes out: over TCP when that is wanted, it is too long for UDP and the server
    /// takes TCP.
    pub(super) async fn carried(&self, params: &LineParams, invite: &InviteOption) -> InviteOption {
        let mut invite = invite.clone();
        if !params.long_invite_over_tcp {
            return invite;
        }
        let Some(hop) = invite.destination.clone().filter(is_udp) else {
            return invite;
        };
        let Some(server) = address_of(&hop).filter(|_| self.is_too_long(&invite)) else {
            return invite;
        };
        if let Some(reached) = self.over_tcp(hop, server).await {
            invite.destination = Some(reached);
            // The far end still calls us over UDP, where the line is registered.
            let named = |param: &Param| matches!(param, Param::Transport(_));
            invite.contact.params.retain(|param| !named(param));
            invite.contact.params.push(Param::Transport(Transport::Udp));
        }
        invite
    }

    /// Whether an INVITE inside a call, with these headers and `body` bytes of SDP, is too long for UDP
    /// and the way over TCP is open. It is asked before the INVITE is made: one that is made and not
    /// sent would leave a gap in the CSeq (RFC 3261 section 12.2.1.1).
    pub(super) async fn has_better_way(
        &self,
        params: &LineParams,
        dialog: &DialogSnapshot,
        headers: &[Header],
        body: usize,
    ) -> bool {
        if !params.long_invite_over_tcp || params.transport != crate::Transport::Udp {
            return false;
        }
        let length = length_inside(dialog, headers) + body;
        if length <= UDP_LIMIT_BYTES {
            return false;
        }
        if !dialog.route_set.is_empty() {
            tracing::debug!(
                length,
                "a long INVITE follows the route of the call over UDP"
            );
            return false;
        }
        let Ok(hop) = SipAddr::try_from(&dialog.remote_uri) else {
            return false;
        };
        match address_of(&hop) {
            Some(server) => self.over_tcp(hop, server).await.is_some(),
            None => false,
        }
    }

    /// Opens a TCP connection to the server, unless it is known to take none.
    async fn over_tcp(&self, hop: SipAddr, server: SocketAddr) -> Option<SipAddr> {
        if self.without_tcp.contains(server) {
            return None;
        }
        let over_tcp = SipAddr {
            r#type: Some(Transport::Tcp),
            ..hop
        };
        let connect = way_to(self.lines.network(), &self.endpoint, &over_tcp);
        let why = match tokio::time::timeout(CONNECT_WAIT, connect).await {
            Ok(Ok(way)) => return Some(way.to),
            Ok(Err(err)) => err.to_string(),
            Err(_) => String::from("no answer"),
        };
        tracing::info!(%server, why, "no TCP for a long INVITE; it goes over UDP");
        self.without_tcp.remember(server);
        None
    }

    /// After the INVITE brought no answer at all: whether it is worth another try over UDP.
    pub(super) fn gives_tcp_up(&self, sent: &InviteOption, wanted: &InviteOption) -> bool {
        let was_moved = sent.destination.as_ref().is_some_and(|hop| !is_udp(hop))
            && wanted.destination.as_ref().is_some_and(is_udp);
        let server = wanted.destination.as_ref().and_then(address_of);
        if let Some(server) = server.filter(|_| was_moved) {
            tracing::info!(%server, "a long INVITE got no answer over TCP; it goes over UDP");
            self.without_tcp.remember(server);
        }
        was_moved
    }

    fn is_too_long(&self, invite: &InviteOption) -> bool {
        let body = invite.offer.as_ref().map_or(0, Vec::len);
        match self.dialogs.make_invite_request(invite) {
            Ok(request) => request.to_string().len() + body + AUTHORIZATION_BYTES > UDP_LIMIT_BYTES,
            // Sending it will say what is wrong.
            Err(_) => false,
        }
    }
}

/// About how long a request inside this call is without its body.
fn length_inside(dialog: &DialogSnapshot, headers: &[Header]) -> usize {
    let line = |text: String| text.len() + "\r\n".len();
    let contact = dialog.local_contact.as_ref();
    let routing = [
        line(dialog.remote_uri.to_string()),
        line(dialog.from.to_string()),
        line(dialog.to.to_string()),
        line(dialog.id.call_id.clone()),
        contact.map_or(0, |uri| line(uri.to_string())),
    ];
    let extra = headers.iter().map(|header| line(header.to_string()));
    routing.into_iter().chain(extra).sum::<usize>() + FIXED_BYTES + AUTHORIZATION_BYTES
}

/// Whether the request would go out over UDP; a call that began over TCP stays there.
pub(super) fn goes_over_udp(request: &Request) -> bool {
    let via = request.top_via_header().and_then(|via| via.typed());
    via.is_ok_and(|via| via.transport == Transport::Udp)
}

/// Sends the request over the TCP connection that `has_better_way` has opened.
pub(super) fn move_to_tcp(request: &mut Request) -> SipResult<()> {
    let top = request.top_via_header().map_err(sip_err)?;
    let mut via = top.typed().map_err(sip_err)?;
    via.transport = Transport::Tcp;
    let first = request.via_header_mut().map_err(sip_err)?;
    first
        .update_first_value(|_| Ok(via.into()))
        .map_err(sip_err)?;
    let named = |param: &Param| matches!(param, Param::Transport(_));
    request.uri.params.retain(|param| !named(param));
    request.uri.params.push(Param::Transport(Transport::Tcp));
    Ok(())
}
