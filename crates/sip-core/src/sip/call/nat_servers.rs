//! The servers that help the audio of a line through NAT: where they are, and which of them are worth
//! asking now.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;

use crate::TurnTransport;
use crate::config::NetworkBackend;
use crate::media::nat::carrier::Way;
use crate::media::nat::lease::{Lease, Target, TurnServer};
use crate::media::nat::rests::{Asked, Reason, Rests, SILENCE};
use crate::media::nat::turn::End;
use crate::sip::line::params::{LineParams, ServerName, TurnParams};
use crate::sip::network::services;
use crate::sip::transport::way::resolve_all;

/// The usual ports (RFC 8656 section 4.1); a STUN server has the first one, too.
const DEFAULT_PORT: u16 = 3478;
const DEFAULT_TLS_PORT: u16 = 5349;
/// How long a call waits for the names of the servers.
const NAMES_WAIT: Duration = Duration::from_secs(2);
/// How many addresses of a server are tried over one kind of connection.
const MAX_ADDRESSES: usize = 2;
/// What a STUN server is remembered by.
const STUN: &str = "STUN";

/// Which servers a call may ask, by address.
#[derive(Default)]
pub(super) struct Found {
    /// The one that tells us our public address.
    pub stun: Option<SocketAddr>,
    pub turn: Option<TurnServer>,
}

/// Shared by all calls.
pub(super) struct NatServers {
    rests: Rests,
    /// Trusts what the lines trust. The pins of the SIP servers are not for the TURN server, which is
    /// somebody else, and our certificate is not for it either. The error says why there is no TLS.
    tls: Result<Arc<ClientConfig>, String>,
}

impl NatServers {
    pub fn new(tls: Result<Arc<ClientConfig>, String>) -> Self {
        Self {
            rests: Rests::default(),
            tls,
        }
    }

    /// Finds the servers of the line for audio that goes out from `local`.
    pub async fn find(
        &self,
        network: &NetworkBackend,
        params: &LineParams,
        local: IpAddr,
    ) -> Found {
        // Each on its own: a name that is not found in time does not cost the other server.
        let (stun, turn) = tokio::join!(
            in_time(self.stun_servers(network, params)),
            in_time(self.turn_server(network, params))
        );
        // A TURN server is a STUN server as well (RFC 8656 section 2).
        let over_udp = |target: &&Target| matches!(target.way, Way::Udp);
        let stun = stun.unwrap_or_else(|| {
            let targets = turn.iter().flat_map(|turn| &turn.targets);
            targets
                .filter(over_udp)
                .map(|target| target.address)
                .collect()
        });
        let is_usable = |address: &SocketAddr| {
            address.is_ipv4() == local.is_ipv4() && !self.rests.has(&stun_at(*address))
        };
        Found {
            stun: stun.into_iter().find(is_usable),
            turn,
        }
    }

    /// `None`: the line has no such server.
    async fn stun_servers(
        &self,
        network: &NetworkBackend,
        params: &LineParams,
    ) -> Option<Vec<SocketAddr>> {
        let server = params.stun_server.as_ref()?;
        let service = ("_stun._udp", DEFAULT_PORT);
        Some(self.addresses(network, server, service).await)
    }

    async fn turn_server(
        &self,
        network: &NetworkBackend,
        params: &LineParams,
    ) -> Option<TurnServer> {
        let turn = params.turn.as_ref()?;
        let udp = ("_turn._udp", DEFAULT_PORT);
        let tcp = ("_turn._tcp", DEFAULT_PORT);
        let tls = ("_turns._tcp", DEFAULT_TLS_PORT);
        let (udp, tcp, tls) = tokio::join!(
            self.targets(network, turn, TurnTransport::Udp, udp),
            self.targets(network, turn, TurnTransport::Tcp, tcp),
            self.targets(network, turn, TurnTransport::Tls, tls),
        );
        // One address over every kind of connection, then the next: where only TLS gets out, a server
        // with several addresses is found before the call has waited long enough.
        let ways = [udp, tcp, tls];
        let by_address =
            (0..MAX_ADDRESSES).flat_map(|at| ways.iter().filter_map(move |w| w.get(at)));
        Some(TurnServer {
            targets: by_address.cloned().collect(),
            account: turn.account.clone(),
        })
    }

    /// Where the server can be asked over `transport`, if the line allows that.
    async fn targets(
        &self,
        network: &NetworkBackend,
        turn: &TurnParams,
        transport: TurnTransport,
        service: (&str, u16),
    ) -> Vec<Target> {
        if ![TurnTransport::Auto, transport].contains(&turn.transport) {
            return Vec::new();
        }
        let way = match (transport, &self.tls) {
            (TurnTransport::Tls, Ok(config)) => {
                // The name that the user has typed, not one that the DNS names (RFC 8489 section 8.1).
                let domain = turn.server.host.trim_matches(['[', ']']).to_owned();
                Way::Tls(Arc::clone(config), domain)
            }
            (TurnTransport::Tls, Err(why)) => {
                tracing::warn!(why, "no TLS to the TURN server");
                return Vec::new();
            }
            (TurnTransport::Tcp, _) => Way::Tcp,
            _ => Way::Udp,
        };
        let addresses = self.addresses(network, &turn.server, service).await;
        let target = |address| Target {
            address,
            way: way.clone(),
        };
        addresses.into_iter().map(target).collect()
    }

    /// The addresses of a server that there is a way to.
    async fn addresses(
        &self,
        network: &NetworkBackend,
        server: &ServerName,
        (service, default_port): (&str, u16),
    ) -> Vec<SocketAddr> {
        let ServerName { host, port } = server;
        let told = if port.is_none() && !server.is_address() {
            services::hosts(network, &format!("{service}.{host}")).await
        } else {
            None
        };
        let hosts = told.unwrap_or_else(|| vec![(host.clone(), port.unwrap_or(default_port))]);
        let mut all = Vec::new();
        for (host, port) in hosts {
            match resolve_all(network, &format!("{host}:{port}")).await {
                Ok(addresses) => all.extend(addresses),
                Err(err) => tracing::warn!(service, %err, "no server for NAT"),
            }
            all.retain(|address| network.has_route(*address));
            if all.len() >= MAX_ADDRESSES {
                break;
            }
        }
        all.truncate(MAX_ADDRESSES);
        all
    }

    /// Our addresses on the TURN server, for which the call waits; `Ok(None)` without a server. A
    /// refusal is worth telling the user (RFC 8656 section 7.4).
    pub async fn lease(&self, server: Option<TurnServer>) -> Result<Option<Lease>, String> {
        let Some(server) = server else {
            return Ok(None);
        };
        match Lease::open(server, &self.rests).await {
            Ok(lease) => Ok(Some(lease)),
            Err(End::Refused(why)) => Err(why),
            Err(end) => {
                tracing::info!(%end, "the call goes on without an address on a TURN server");
                Ok(None)
            }
        }
    }

    /// Our public address as `asking` gets it from the server at `stun`. A silent one is not asked again
    /// for a while.
    pub async fn public_address(
        &self,
        stun: Option<SocketAddr>,
        asking: impl Future<Output = Option<SocketAddr>>,
    ) -> Option<SocketAddr> {
        let stun = stun?;
        let told = asking.await;
        if told.is_none() {
            tracing::warn!(%stun, "our public address stays unknown");
            self.rests.begin(stun_at(stun), Reason::Silent, SILENCE);
        }
        told
    }

    /// We are in another network, or cannot wait: every silent server may be asked again.
    pub fn forget_silence(&self) {
        self.rests.forget_silence();
    }
}

async fn in_time<T>(names: impl Future<Output = Option<T>>) -> Option<T> {
    let found = tokio::time::timeout(NAMES_WAIT, names).await;
    found.unwrap_or_else(|_| {
        tracing::warn!("the name of a server for NAT cannot be looked up in time");
        None
    })
}

fn stun_at(address: SocketAddr) -> Asked {
    Asked {
        address,
        way: STUN,
        user: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use hickory_resolver::proto::rr::RData;
    use hickory_resolver::proto::rr::rdata::SRV;

    use super::*;
    use crate::config::simulated_network::{Kind, SimulatedNetwork};
    use crate::{LineId, SipLine};

    /// A network that lets only TCP out must not use up the time of the call with every address of
    /// the server over UDP.
    #[tokio::test]
    async fn every_kind_of_connection_is_tried_before_the_next_address() {
        let network = SimulatedNetwork::new(Kind::Ipv4);
        for service in ["_turn._udp.example.com", "_turn._tcp.example.com"] {
            for (priority, host) in [(1, "192.0.2.1."), (2, "192.0.2.2.")] {
                let srv = SRV::new(priority, 1, 3478, host.parse().expect("name"));
                network.announce(service, RData::SRV(srv));
            }
        }
        let network = NetworkBackend::Simulated(network);
        let mut line = SipLine::new_template(LineId::from_u128(1), 1);
        line.username = String::from("alice");
        line.sip_server = String::from("192.0.2.9");
        line.ice_enabled = true;
        line.turn.enabled = true;
        line.turn.server = String::from("example.com");
        line.turn.username = String::from("alice");
        let params = LineParams::from_line(&line).expect("valid");
        let servers = NatServers::new(Err("not in this test".into()));
        let turn = servers.turn_server(&network, &params).await;
        let targets = turn.expect("a server").targets;
        let shown = targets
            .iter()
            .map(|t| format!("{} {}", t.way.name(), t.address.ip()));
        let expected = [
            "UDP 192.0.2.1",
            "TCP 192.0.2.1",
            "UDP 192.0.2.2",
            "TCP 192.0.2.2",
        ];
        assert_eq!(shown.collect::<Vec<_>>(), expected);
    }
}
