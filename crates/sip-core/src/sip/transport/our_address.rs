//! Our own address in the requests we send. Every request passes here on its way out and gets the true
//! `Via` (RFC 3261 section 18.1.1) and `Contact`.
//!
//! WORKAROUND(rsipstack 0.8.13): it writes the address its first socket had when it was opened into
//! every `Via`, also after the device has moved to another network, and for TCP, TLS and WSS it names
//! the UDP socket. Delete when a `Via` names the connection it is sent on: `correct_via`, `Senders`.
//!
//! WORKAROUND(rsipstack 0.8.13): it writes the address a call began with into every `Contact` of the
//! call. Delete when the `Contact` of a dialog can be set; then `relocate` of the call sets it, and
//! `MovedCall` goes too.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use rsipstack::dialog::DialogId;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, HostWithPort, Param, Request, Transport as Wire, Uri, typed};
use rsipstack::transport::connection::SipConnection;
use rsipstack::transport::{SipAddr, TransportLayer};

use crate::config::NetworkBackend;

/// How many requests one generation remembers; two are kept, so the INVITE of a call that rings is
/// forgotten only after at least this many others.
const GENERATION: usize = 1024;

/// RFC 5923: the server may use the connection for its own requests too.
const ALIAS: &str = "alias";

fn lock<T>(table: &Mutex<T>) -> MutexGuard<'_, T> {
    table.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a `Via` says about where the request comes from.
#[derive(Clone, PartialEq, Eq, Debug)]
struct SentBy {
    transport: Wire,
    host: HostWithPort,
}

/// The senders of our latest requests, by branch. What belongs to a request repeats its `Via` even
/// when we have moved since: the request sent again (RFC 3261 section 17.1.1.2), its CANCEL (section
/// 9.1) and the ACK to a refusal (section 17.1.1.3). The server would not recognize them otherwise.
#[derive(Default)]
struct Senders {
    recent: HashMap<String, SentBy>,
    older: HashMap<String, SentBy>,
}

impl Senders {
    fn get(&mut self, branch: &str) -> Option<SentBy> {
        let known = self.recent.get(branch).or_else(|| self.older.get(branch));
        let known = known.cloned()?;
        self.insert(branch, known.clone());
        Some(known)
    }

    fn insert(&mut self, branch: &str, sender: SentBy) {
        if !self.recent.contains_key(branch) && self.recent.len() >= GENERATION {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(branch.to_owned(), sender);
    }
}

/// A call as its requests name it: the `Call-ID` and our tag.
type CallKey = (String, String);

pub(crate) struct OurAddress {
    /// Knows the connections, also those that the library opened by itself.
    layer: TransportLayer,
    network: NetworkBackend,
    senders: Mutex<Senders>,
    /// Where the calls that have moved are reached now.
    moved: Mutex<HashMap<CallKey, Uri>>,
}

/// Keeps the new `Contact` of a call that has moved, until the last request of the call is answered.
pub(in crate::sip) struct MovedCall {
    ours: Arc<OurAddress>,
    call: CallKey,
}

impl Drop for MovedCall {
    fn drop(&mut self) {
        lock(&self.ours.moved).remove(&self.call);
    }
}

fn is_open(connection: &SipConnection) -> bool {
    connection
        .cancel_token()
        .is_none_or(|ended| !ended.is_cancelled())
}

/// A connection to one far end: TCP, TLS or WSS. A UDP socket serves all of them.
pub(in crate::sip) fn is_stream(connection: &SipConnection) -> bool {
    !matches!(
        connection,
        SipConnection::Udp(_) | SipConnection::Channel(_)
    )
}

fn socket_addr(address: &SipAddr) -> Option<SocketAddr> {
    address.addr.clone().try_into().ok()
}

/// Our address on `connection`, facing `peer`. A UDP socket itself knows only its port: it is open
/// on every address of the device.
pub(in crate::sip) fn own_host(
    network: &NetworkBackend,
    connection: &SipConnection,
    peer: &SipAddr,
) -> HostWithPort {
    let mut host = connection.get_addr().addr.clone();
    if matches!(connection, SipConnection::Udp(_)) {
        face(network, &mut host, peer);
    }
    host
}

/// Puts our address on the way to `peer` into `host`; without a network it stays what it was.
fn face(network: &NetworkBackend, host: &mut HostWithPort, peer: &SipAddr) {
    let facing = socket_addr(peer).and_then(|peer| network.local_ip_toward(peer).ok());
    if let Some(ip) = facing {
        host.host = ip.into();
    }
}

impl OurAddress {
    pub fn new(layer: &TransportLayer, network: NetworkBackend) -> Self {
        Self {
            layer: TransportLayer {
                outbound: None,
                inner: Arc::clone(&layer.inner),
            },
            network,
            senders: Mutex::default(),
            moved: Mutex::default(),
        }
    }

    /// The connection that requests to `server` go out on, if it is open. The library finds one that
    /// it has at once and would wait only to open another; it is not given the time for that.
    pub fn connection_to(&self, server: &SipAddr) -> Option<SipConnection> {
        let mut lookup = std::pin::pin!(self.layer.lookup(server, None));
        let mut once = Context::from_waker(Waker::noop());
        match lookup.as_mut().poll(&mut once) {
            Poll::Ready(Ok((connection, _))) => Some(connection).filter(is_open),
            Poll::Ready(Err(_)) | Poll::Pending => None,
        }
    }

    /// The call is reached at `contact` from now on, for as long as the result is kept.
    pub fn move_call(self: &Arc<Self>, dialog: DialogId, contact: Uri) -> MovedCall {
        let call = (dialog.call_id, dialog.local_tag);
        lock(&self.moved).insert(call.clone(), contact);
        MovedCall {
            ours: Arc::clone(self),
            call,
        }
    }

    /// The request as it has to go out to `to`.
    pub fn correct(&self, mut request: Request, to: Option<&SipAddr>) -> Request {
        if let Err(err) = self.correct_via(&mut request, to) {
            tracing::warn!(%err, "a request keeps its Via");
        }
        if let Some(contact) = self.contact_of(&request) {
            request.headers.unique_push(contact);
        }
        request
    }

    fn correct_via(&self, request: &mut Request, to: Option<&SipAddr>) -> Result<(), String> {
        let via = request.top_via_header().and_then(|via| via.typed());
        let mut via = via.map_err(|err| err.to_string())?;
        let Some(branch) = via.branch().map(|branch| branch.value().to_owned()) else {
            return Ok(());
        };
        let known = lock(&self.senders).get(&branch);
        let Some(sender) = known.or_else(|| self.sender(&via, to?)) else {
            // There is no way to the server now. The request is tried again, and corrected then.
            return Ok(());
        };
        lock(&self.senders).insert(&branch, sender.clone());
        via.transport = sender.transport;
        via.uri.host_with_port = sender.host;
        let is_rport = |param: &Param| matches!(param, Param::Rport(_));
        if !via.params.iter().any(is_rport) {
            via.params.push(Param::Rport(None));
        }
        let is_alias = |param: &Param| matches!(param, Param::Other(name, _) if name.to_string().eq_ignore_ascii_case(ALIAS));
        via.params.retain(|param| !is_alias(param));
        if matches!(via.transport, Wire::Tcp | Wire::Tls) {
            via.params.push(Param::Other(ALIAS.into(), None));
        }
        let first = request.via_header_mut();
        let written = first.and_then(|first| first.update_first_value(|_| Ok(via.into())));
        written.map_err(|err| err.to_string())
    }

    /// Where a request to `to` comes from; `None` when there is no connection that we know.
    fn sender(&self, via: &typed::Via, to: &SipAddr) -> Option<SentBy> {
        let transport = to.r#type.unwrap_or(Wire::Udp);
        let host = match self.connection_to(to) {
            Some(connection) => own_host(&self.network, &connection, to),
            None if transport == Wire::Udp => {
                let mut host = via.uri.host_with_port.clone();
                face(&self.network, &mut host, to);
                host
            }
            None => return None,
        };
        Some(SentBy { transport, host })
    }

    /// The `Contact` of a call that has moved, for a request that has one.
    fn contact_of(&self, request: &Request) -> Option<Header> {
        let has_contact = |header: &Header| matches!(header, Header::Contact(_));
        if !request.headers.iter().any(has_contact) {
            return None;
        }
        let call_id = request.call_id_header().ok()?.value().to_owned();
        let tag = request.from_header().ok()?.tag().ok()??;
        let uri = lock(&self.moved)
            .get(&(call_id, tag.to_string()))
            .cloned()?;
        let contact = typed::Contact {
            display_name: None,
            uri,
            params: vec![],
        };
        Some(contact.into())
    }
}

#[cfg(test)]
mod tests;
