//! Follows the device's network: which of our addresses leads to a server, and when that changes
//! (Wi-Fi to 5G, a VPN, a new cable, a network that is back), or when the device has slept.
//!
//! It asks the routing table of the OS through an ordinary socket, so it is the same on every OS,
//! and it sends nothing. What a change means is up to the owner of the [`Path`]: a line registers
//! again, and then its calls tell the far end their new address.

pub(super) mod nat64;
pub(super) mod services;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::{Duration, SystemTime};

use crate::config::NetworkBackend;
use crate::error::{SipError, SipResult};

/// How often a line looks whether its way to the server has changed.
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

/// A look that comes this much too late by the wall clock means that the device has slept.
const SLEEP_GAP: Duration = Duration::from_secs(10);

/// Addresses of the Internet that belong to nobody, only to see whether there is a way out. Nothing is
/// sent there.
const IPV4_ANYWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 170);
const IPV6_ANYWHERE: Ipv6Addr = Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0xc000, 0xaa);
const PROBE_PORT: u16 = 9;

/// Asks the OS for the local address that routes to `peer` (a UDP "connect" sends nothing).
fn ask_system(peer: SocketAddr) -> std::io::Result<IpAddr> {
    let any = match peer {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let probe = UdpSocket::bind((any, 0))?;
    probe.connect(peer)?;
    Ok(probe.local_addr()?.ip())
}

impl NetworkBackend {
    /// The local IP address that routes to `peer`.
    pub(super) fn local_ip_toward(&self, peer: SocketAddr) -> SipResult<IpAddr> {
        let found = match self {
            Self::System => ask_system(peer),
            #[cfg(test)]
            Self::Simulated(network) => network.local_ip_toward(peer),
        };
        found.map_err(|err| SipError::Sip(format!("no route to {peer}: {err}")))
    }

    /// Whether the network leads to `address`; one with IPv6 only leads to no IPv4.
    pub(super) fn has_route(&self, address: SocketAddr) -> bool {
        self.local_ip_toward(address).is_ok()
    }

    /// Our address in the whole Internet of this version; `None` when the network does not have it.
    fn way_out_over(&self, version: IpVersion) -> Option<IpAddr> {
        let anywhere = match version {
            IpVersion::V4 => IpAddr::V4(IPV4_ANYWHERE),
            IpVersion::V6 => IpAddr::V6(IPV6_ANYWHERE),
        };
        self.local_ip_toward((anywhere, PROBE_PORT).into()).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IpVersion {
    V4,
    V6,
}

/// Our addresses at one look.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Ways {
    /// On the way to the server; `None` while there is none.
    to_server: Option<IpAddr>,
    /// In the Internet of the other IP version. The server may have an address there too, or be
    /// reached through a NAT64.
    beside: Option<IpAddr>,
}

/// The way from this device to one server.
#[derive(Debug, Default)]
pub(super) struct Path {
    network: NetworkBackend,
    server: Option<SocketAddr>,
    ways: Ways,
}

impl Path {
    pub fn new(network: NetworkBackend) -> Self {
        Self {
            network,
            ..Self::default()
        }
    }

    /// Follows the way to `server` from now on.
    pub fn follow(&mut self, server: SocketAddr) {
        if self.server != Some(server) {
            self.server = Some(server);
            self.look_again();
        }
    }

    /// Looks anew for our address on the way. Only for a line that is lost anyway: a change found
    /// here is not reported by [`Path::changed`] any more.
    pub fn look_again(&mut self) {
        self.ways = self.look();
    }

    fn look(&self) -> Ways {
        let Some(server) = self.server else {
            return Ways::default();
        };
        let other = if server.is_ipv4() {
            IpVersion::V6
        } else {
            IpVersion::V4
        };
        Ways {
            to_server: self.network.local_ip_toward(server).ok(),
            beside: self.network.way_out_over(other),
        }
    }

    /// Completes when the server is reached from another address than before, or again after there
    /// was no network, or when only the other IP version is left to look for it, or after the device
    /// has slept. On most systems timers stand still in the meantime, so the registration may have
    /// run out on the server while the line still waits to refresh it. Safe to drop and call again: no change is lost between the calls.
    pub async fn changed(&mut self) {
        loop {
            let before = SystemTime::now();
            tokio::time::sleep(CHECK_INTERVAL).await;
            let now = self.look();
            // A clock that was set back tells nothing.
            let passed = before.elapsed().unwrap_or_default();
            if self.is_due(now, passed) {
                tracing::info!(server = ?self.server, ?passed, "the network has changed, or the device has slept");
                return;
            }
        }
    }

    /// Whether the line has to connect anew: `now` are our addresses after a pause of `passed`. After
    /// a sleep without a network it is due once the network is back.
    fn is_due(&mut self, now: Ways, passed: Duration) -> bool {
        let slept = passed >= CHECK_INTERVAL + SLEEP_GAP;
        let is_back = now.to_server.or(now.beside).is_some();
        self.moved_to(now) || (slept && is_back)
    }

    /// A way of the other IP version matters only while there is none to the server, and is news only
    /// once.
    fn moved_to(&mut self, now: Ways) -> bool {
        let before = std::mem::replace(&mut self.ways, now);
        if now.to_server.is_some() {
            return now.to_server != before.to_server;
        }
        now.beside.is_some() && now != before
    }
}

#[cfg(test)]
mod tests;
