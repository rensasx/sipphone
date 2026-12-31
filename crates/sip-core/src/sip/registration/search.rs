//! Looks for the server of a line (RFC 3263): over which transports, at which hosts and at which of
//! their addresses. One after the other is tried until a registrar answers.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use super::LineContext;
use crate::Transport;
use crate::config::NetworkBackend;
use crate::sip::line::params::{LineParams, ServerName};
use crate::sip::line::place::Place;
use crate::sip::network::services::{hosts, offers};
use crate::sip::transport::way::resolve_all;

/// More of them are not looked at, whatever the DNS says.
const MAX_PLACES: usize = 12;

/// How long a better transport may take while another one is known to work.
const PROBE_WAIT: Duration = Duration::from_secs(2);
/// How long the names may take of which a line needs only the addresses to trust.
const TRUST_WAIT: Duration = Duration::from_secs(2);

/// The transports that are looked for, the best one first. Not a WebSocket: the DNS does not tell its
/// path (RFC 7118 section 7).
const LOOKED_FOR: [Transport; 3] = [Transport::Tls, Transport::Tcp, Transport::Udp];

/// The name that the SRV records of a transport are under, before that of the domain.
fn service_of(transport: Transport) -> Option<&'static str> {
    match transport {
        Transport::Tls => Some("_sips._tcp"),
        Transport::Tcp => Some("_sip._tcp"),
        Transport::Udp => Some("_sip._udp"),
        Transport::Auto | Transport::Wss => None,
    }
}

/// The transport of a service in a NAPTR record.
fn transport_of(service: &str) -> Option<Transport> {
    match service {
        "SIPS+D2T" => Some(Transport::Tls),
        "SIP+D2T" => Some(Transport::Tcp),
        "SIP+D2U" => Some(Transport::Udp),
        _ => None,
    }
}

/// Where a server may be, the first one to try first.
#[derive(Debug, Default, PartialEq, Eq)]
struct Places {
    all: Vec<Place>,
    /// The DNS has named them; otherwise they are only what is usual.
    are_told: bool,
}

impl Places {
    fn told(server: &ServerName, transport: Transport, hosts: Vec<(String, u16)>) -> Vec<Place> {
        let place = |(host, port)| Place {
            transport,
            name: server.host.clone(),
            host,
            port,
        };
        hosts.into_iter().map(place).collect()
    }

    /// What is usual: the transport that was chosen. `Auto` begins with TLS (RFC 5630 section 3.1.3
    /// calls it best-effort) and goes on with UDP, which RFC 3263 section 4.1 falls back to. With a
    /// port only that of TLS says that it is TLS.
    fn usual(server: &ServerName, chosen: Transport) -> Self {
        let transports: &[Transport] = match (chosen, server.port) {
            (Transport::Auto, Some(port)) if port != Transport::Tls.default_port() => {
                &[Transport::Udp, Transport::Tcp, Transport::Tls]
            }
            (Transport::Auto, _) => &[Transport::Tls, Transport::Udp, Transport::Tcp],
            _ => &[chosen],
        };
        let places = transports.iter().map(|each| Place::usual(server, *each));
        Self {
            all: places.collect(),
            are_told: false,
        }
    }

    /// RFC 3263 sections 4.1 and 4.2. Only a name without a port is asked for in the DNS.
    async fn find(network: &NetworkBackend, server: &ServerName, chosen: Transport) -> Self {
        let mut usual = Self::usual(server, chosen);
        if server.port.is_some() || server.is_address() {
            return usual;
        }
        let mut all = Vec::new();
        if chosen == Transport::Auto {
            for offer in offers(network, &server.host).await {
                if let Some(transport) = transport_of(&offer.service) {
                    let hosts = hosts(network, &offer.name).await.unwrap_or_default();
                    all.extend(Self::told(server, transport, hosts));
                }
                if all.len() >= MAX_PLACES {
                    break;
                }
            }
        }
        if all.is_empty() {
            let looked_for = LOOKED_FOR.map(|transport| async move {
                let is_wanted = [Transport::Auto, transport].contains(&chosen);
                let service = service_of(transport).filter(|_| is_wanted)?;
                Some((
                    transport,
                    hosts(network, &format!("{service}.{}", server.host)).await?,
                ))
            });
            let [tls, tcp, udp] = looked_for;
            let (tls, tcp, udp) = tokio::join!(tls, tcp, udp);
            for (transport, hosts) in [tls, tcp, udp].into_iter().flatten() {
                if hosts.is_empty() {
                    // The domain says that it does not have this one.
                    usual.all.retain(|place| place.transport != transport);
                }
                all.extend(Self::told(server, transport, hosts));
            }
        }
        if all.is_empty() {
            return usual;
        }
        all.truncate(MAX_PLACES);
        Self {
            all,
            are_told: true,
        }
    }

    /// The one that has worked goes first, but never before what the DNS prefers nor before one that
    /// encrypts: a line that once had to do without encryption gets it back.
    fn prefer(&mut self, worked: Option<&Place>) {
        let at = worked.and_then(|worked| self.all.iter().position(|place| place == worked));
        let Some(at) = at.filter(|_| !self.are_told) else {
            return;
        };
        let better = self.all[..at].iter().filter(|p| p.transport.is_encrypted());
        let first = better.count();
        // Stable, so that whatever encrypts stays ahead.
        self.all[..at].sort_by_key(|place| !place.transport.is_encrypted());
        self.all[first..=at].rotate_right(1);
    }
}

/// The search of one line. It begins anew when the way to the server is lost.
#[derive(Default)]
pub(super) struct Search {
    places: Places,
    /// How many of the places were looked at.
    looked_at: usize,
    /// The addresses of the last one that are still to be tried.
    addresses: VecDeque<SocketAddr>,
    is_running: bool,
    worked: Option<Place>,
    failures: Vec<(Transport, String)>,
}

impl Search {
    /// The next address to try; `None` once all of them have failed.
    pub async fn next(
        &mut self,
        network: &NetworkBackend,
        settings: &LineParams,
        server: &ServerName,
    ) -> Option<(Place, SocketAddr)> {
        if !self.is_running {
            self.places = Places::find(network, server, settings.transport).await;
            self.places.prefer(self.worked.as_ref());
            self.is_running = true;
        }
        loop {
            if let Some(address) = self.addresses.pop_front() {
                let place = self.places.all.get(self.looked_at.checked_sub(1)?)?;
                return Some((place.clone(), address));
            }
            let place = self.places.all.get(self.looked_at)?;
            self.looked_at += 1;
            match resolve_all(network, &place.address()).await {
                Ok(addresses) => self.addresses.extend(addresses),
                Err(err) => self.failures.push((place.transport, err.to_string())),
            }
        }
    }

    /// How long the connection to `place` may take: `usual`, but less when another place is known to
    /// work.
    pub fn patience(&self, place: &Place, usual: Duration) -> Duration {
        let all = &self.places.all;
        let has_better = |worked: &Place| worked != place && all.contains(worked);
        if self.worked.as_ref().is_some_and(has_better) {
            usual.min(PROBE_WAIT)
        } else {
            usual
        }
    }

    /// There is more to try (RFC 3263 section 4.3).
    pub fn has_more(&self) -> bool {
        !self.addresses.is_empty() || self.looked_at < self.places.all.len()
    }

    pub fn failed(&mut self, transport: Transport, why: String) {
        tracing::debug!(transport = transport.label(), %why, "the server cannot be reached this way");
        self.failures.push((transport, why));
    }

    pub fn found(&mut self, place: &Place) {
        self.worked = Some(place.clone());
        self.failures.clear();
    }

    /// Everything has to be looked for again: the names may stand for something else by now.
    pub fn start_over(&mut self) {
        *self = Self {
            worked: self.worked.take(),
            ..Self::default()
        };
    }

    /// Why the server was not found: the first failure of each transport.
    pub fn failure(&self) -> String {
        let mut each: Vec<&(Transport, String)> = Vec::new();
        for failure in &self.failures {
            if each.iter().all(|(transport, _)| *transport != failure.0) {
                each.push(failure);
            }
        }
        match each.as_slice() {
            [] => String::from("the server has no address"),
            [(_, why)] => why.clone(),
            several => {
                let with_transport = several
                    .iter()
                    .map(|(transport, why)| format!("{}: {why}", transport.label()));
                with_transport.collect::<Vec<_>>().join("; ")
            }
        }
    }

    /// The server may send calls from any of the addresses that its names stand for, not only from the
    /// one the line registers at. A name that the DNS is slow with does not hold the line up.
    pub async fn trust_all(&self, ctx: &LineContext, settings: &LineParams) {
        let trusting = self.trust_each(ctx, settings);
        if tokio::time::timeout(TRUST_WAIT, trusting).await.is_err() {
            tracing::debug!(line_id = %settings.line_id, "not every address of the server is known");
        }
    }

    async fn trust_each(&self, ctx: &LineContext, settings: &LineParams) {
        let mut asked: Vec<&str> = Vec::new();
        for place in &self.places.all {
            if asked.contains(&place.host.as_str()) {
                continue;
            }
            asked.push(&place.host);
            match resolve_all(ctx.lines.network(), &place.address()).await {
                Ok(addresses) => {
                    for address in addresses {
                        ctx.lines.trust(settings.line_id, address.ip());
                    }
                }
                Err(err) => {
                    tracing::debug!(line_id = %settings.line_id, %err, "only the address in use is trusted");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
