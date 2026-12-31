//! Which line an incoming call is for, and whether it certainly comes through that line's PBX.

use std::sync::Arc;

use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{Header, Request, Transport as Wire};
use rsipstack::transaction::transaction::Transaction;

use super::CallHub;
use crate::sip::line::ServedLine;
use crate::sip::line::params::LineParams;
use crate::sip::transport::peer_ip_of;
use crate::{LineId, Transport};

pub(super) struct CalledLine {
    pub id: LineId,
    pub params: Arc<LineParams>,
    /// Only the PBX can have sent the call: it came over the line's own connection, or it names the
    /// random `Contact` the line registered. The source address of a datagram can be forged.
    pub proven: bool,
}

/// How well a transport protects what comes over it.
fn strength(transport: Wire) -> u8 {
    match transport {
        // Our WebSockets all run over TLS (`websocket.rs`). WORKAROUND(rsipstack 0.8.13): it
        // says `Ws` of every WebSocket. Delete when it says `Wss`: `Wire::Ws` here.
        Wire::Tls | Wire::Wss | Wire::Ws => 2,
        Wire::Tcp => 1,
        _ => 0,
    }
}

fn required_strength(params: &LineParams) -> u8 {
    strength(match params.transport {
        Transport::Udp => Wire::Udp,
        Transport::Tcp => Wire::Tcp,
        // Nobody calls a line that has not found its server yet.
        Transport::Auto | Transport::Tls => Wire::Tls,
        Transport::Wss => Wire::Wss,
    })
}

/// Whether the call came straight from the PBX. One that a proxy has passed on is a dialog with the
/// caller, who must not be able to ask for the password in the name of the PBX.
pub(super) fn came_directly(invite: &Request) -> bool {
    let mut vias = invite.headers.iter().filter_map(|header| match header {
        Header::Via(via) => Some(via.value()),
        _ => None,
    });
    let first = vias.next();
    first.is_some_and(|via| !via.contains(',')) && vias.next().is_none()
}

impl CallHub {
    pub(super) fn line_for(&self, tx: &Transaction) -> Option<CalledLine> {
        let peer_ip = peer_ip_of(tx)?;
        let came_over = strength(tx.connection.as_ref()?.transport());
        let mut trusted = self.lines.served_by(peer_ip);
        // A datagram is never a call for a line that talks to its PBX over TCP or TLS.
        trusted.retain(|line| came_over >= required_strength(&line.params));
        let request = &tx.original;
        let dialed = request.uri.auth.as_ref().map(|auth| auth.user.as_str());
        let called = |line: &ServedLine, proven| CalledLine {
            id: line.id,
            params: Arc::clone(&line.params),
            proven,
        };
        let registered = trusted
            .iter()
            .find(|line| dialed == Some(line.contact_user.as_str()));
        if let Some(line) = registered {
            return Some(called(line, true));
        }
        // Some PBXs and trunks write the number that was dialed there instead of our Contact.
        let to = request.to_header().ok().and_then(|to| to.uri().ok());
        let to = to.and_then(|uri| uri.auth.map(|auth| auth.user));
        let named = |user: Option<&str>| {
            let user = user?;
            trusted.iter().find(|line| line.params.username == user)
        };
        let line = named(dialed)
            .or_else(|| named(to.as_deref()))
            .or_else(|| trusted.first().filter(|_| trusted.len() == 1))?;
        Some(called(line, came_over > strength(Wire::Udp)))
    }
}
