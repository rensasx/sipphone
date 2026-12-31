//! The way to a server: its name, the connection that leads there, and the end of that connection.

use std::net::SocketAddr;
use std::time::Duration;

use rsipstack::sip::{HostWithPort, Transport as Wire, Uri};
use rsipstack::transaction::endpoint::{EndpointInnerRef, TargetLocator};
use rsipstack::transport::connection::SipConnection;
use rsipstack::transport::transport_layer::{DefaultDomainResolver, DomainResolver};
use rsipstack::transport::{SipAddr, TransportLayer};

use super::TrustedPeers;
use super::our_address::own_host;
use crate::config::NetworkBackend;
use crate::error::{SipError, SipResult};
use crate::sip::network::nat64::{self, Prefix};

/// Time for the goodbye on a connection that a line leaves. Its network may be gone.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// The way to a server.
pub(in crate::sip) struct Way {
    pub connection: SipConnection,
    /// The server; a name has become an address.
    pub to: SipAddr,
    /// Our own address on that way.
    pub own_host: HostWithPort,
}

/// Finds the way to `hop`, and opens it if there is none.
pub(in crate::sip) async fn way_to(
    network: &NetworkBackend,
    endpoint: &EndpointInnerRef,
    hop: &SipAddr,
) -> Result<Way, String> {
    let hop = reachable(network, hop.clone()).await;
    let found = endpoint.transport_layer.lookup(&hop, None).await;
    let (connection, to) = found.map_err(|err| err.to_string())?;
    let own_host = own_host(network, &connection, &to);
    Ok(Way {
        connection,
        to,
        own_host,
    })
}

pub(in crate::sip) async fn resolve(
    network: &NetworkBackend,
    destination: &str,
) -> SipResult<SocketAddr> {
    let addresses = resolve_all(network, destination).await?;
    addresses
        .first()
        .copied()
        .ok_or_else(|| SipError::Sip(format!("{destination} has no address")))
}

/// Every address the name stands for, the ones we have a way to first, and of these IPv4.
pub(in crate::sip) async fn resolve_all(
    network: &NetworkBackend,
    destination: &str,
) -> SipResult<Vec<SocketAddr>> {
    let found = tokio::net::lookup_host(destination)
        .await
        .map_err(|err| SipError::Sip(format!("cannot resolve {destination}: {err}")))?;
    let has_route = |address| network.has_route(address);
    let addresses = ranked(found.collect(), has_route);
    if addresses.iter().copied().any(has_route) {
        return Ok(addresses);
    }
    Ok(through_nat64(addresses, nat64::prefix(network).await))
}

/// Without a way to any address of the server, its IPv4 ones are tried through the NAT64 of the
/// network (RFC 8305 section 7.1).
fn through_nat64(addresses: Vec<SocketAddr>, prefix: Option<Prefix>) -> Vec<SocketAddr> {
    let Some(prefix) = prefix else {
        return addresses;
    };
    let translated = addresses.iter().map(|address| prefix.translate(*address));
    translated.collect()
}

/// The same hop, through the NAT64 of the network when it is an IPv4 address that there is no way to.
/// A server that knows only IPv4 names itself so in its `Contact` and `Record-Route`.
async fn reachable(network: &NetworkBackend, mut hop: SipAddr) -> SipAddr {
    let Ok(address) = SocketAddr::try_from(hop.addr.clone()) else {
        // A name; its addresses are looked at when it has become some.
        return hop;
    };
    if address.is_ipv6() || network.has_route(address) {
        return hop;
    }
    if let Some(prefix) = nat64::prefix(network).await {
        // Only the host: without a port the one of the transport is used.
        hop.addr.host = prefix.translate(address).ip().into();
    }
    hop
}

/// Tells where a request inside a call goes: to its first route or to the `Contact` of the far end.
/// After a move to a network with another IP version there may be no way to that address any more; then
/// it goes to where the line has found the same server.
pub(super) struct NextHop {
    pub network: NetworkBackend,
    pub peers: TrustedPeers,
}

#[async_trait::async_trait]
impl TargetLocator for NextHop {
    async fn locate(&self, uri: &Uri) -> rsipstack::Result<SipAddr> {
        let mut hop = SipAddr::try_from(uri)?;
        // A URI says `ws` of a WebSocket with and without TLS (RFC 7118 section 5.2). Ours all have it.
        if hop.r#type == Some(Wire::Ws) {
            hop.r#type = Some(Wire::Wss);
        }
        if let Ok(address) = SocketAddr::try_from(hop.addr.clone())
            && !self.network.has_route(address)
            && let Some(ip) = self.peers.moved_from(address.ip())
        {
            hop.addr.host = ip.into();
        }
        Ok(reachable(&self.network, hop).await)
    }
}

fn ranked(
    mut addresses: Vec<SocketAddr>,
    has_route: impl Fn(SocketAddr) -> bool,
) -> Vec<SocketAddr> {
    addresses.sort_by_cached_key(|address| (!has_route(*address), address.is_ipv6()));
    addresses
}

/// Turns the names in requests into addresses, the same way as `resolve` does for the lines.
///
/// WORKAROUND(rsipstack 0.8.13): it asks for the IPv6 addresses of a name only when there is no IPv4
/// one, so a server that has both is lost in a network with IPv6 only. Delete when it takes the
/// address that the device has a way to; then the endpoint keeps its own resolver.
pub(super) struct Names {
    network: NetworkBackend,
    /// For a name without a port, which may have SRV records (RFC 3263 section 4.2).
    services: DefaultDomainResolver,
}

impl Names {
    pub fn new(network: NetworkBackend) -> Self {
        Self {
            network,
            services: DefaultDomainResolver::new(),
        }
    }
}

#[async_trait::async_trait]
impl DomainResolver for Names {
    async fn resolve(&self, target: &SipAddr) -> rsipstack::Result<SipAddr> {
        let unknown = |err: SipError| rsipstack::Error::DnsResolutionError(err.to_string());
        let name = &target.addr;
        if name.port.is_none() || name.host.to_string().ends_with(".invalid") {
            return self.services.resolve(target).await;
        }
        let address = resolve(&self.network, &name.to_string()).await;
        let address = address.map_err(unknown)?;
        Ok(SipAddr {
            r#type: target.r#type,
            addr: address.into(),
        })
    }
}

/// Closes a TCP, TLS or WSS connection. It is read until the far end has heard our goodbye and closes
/// too.
///
/// WORKAROUND(rsipstack 0.8.13): it only forgets a connection that is removed, and goes on reading and
/// answering on it. Delete when `remove_connection` closes the socket; then call that alone.
pub(in crate::sip) fn close(layer: &TransportLayer, connection: SipConnection) {
    layer.remove_connection(&connection);
    tokio::spawn(async move {
        match tokio::time::timeout(CLOSE_WAIT, connection.close()).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => tracing::debug!(%err, "the old connection was already closed"),
            Err(_) => tracing::debug!("the old connection took no goodbye"),
        }
    });
}

/// Completes when the line's TCP or TLS connection has ended, whoever closed it. The PBX forgets the
/// line's address with it. Never for the shared UDP socket.
pub(in crate::sip) async fn connection_closed(flow: Option<&SipConnection>) {
    match flow {
        Some(SipConnection::Udp(_)) | None => std::future::pending().await,
        Some(connection) => match connection.cancel_token() {
            Some(ended) => ended.cancelled().await,
            None => std::future::pending().await,
        },
    }
}

#[cfg(test)]
mod tests;
