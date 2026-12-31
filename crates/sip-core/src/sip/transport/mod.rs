//! What carries SIP: the endpoint with its UDP sockets, the TLS and WSS connections and whom they trust,
//! and what passes them.

mod dialed;
mod digest_algorithm;
mod digest_guard;
mod inspector;
mod known_dialogs;
pub(super) mod our_address;
mod peers;
pub(super) mod pinning;
pub(super) mod tls;
pub(crate) mod trust;
mod udp_socket;
pub(super) mod way;
pub(super) mod websocket;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use rsipstack::EndpointBuilder;
use rsipstack::platform::CancellationToken;
use rsipstack::transaction::TransactionReceiver;
use rsipstack::transaction::endpoint::EndpointInnerRef;
use rsipstack::transaction::endpoint::EndpointOption;
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transport::TransportLayer;
use rsipstack::transport::tls::TlsConfig;
use rustls::ClientConfig;
use rustls::client::danger::ServerCertVerifier;

use crate::config::{NetworkBackend, TlsTrust};
use crate::error::{SipError, SipResult};
use crate::sip::message::capabilities::SessionTimerSecs;
use inspector::Inspector;
use our_address::OurAddress;
pub(in crate::sip) use peers::{Peers, TrustedPeers};
use pinning::{SpkiPinningVerifier, parse_spki_pins, trust_in};
use tls::{TlsDialer, UNUSABLE_NAME};
use way::{Names, NextHop};
use websocket::{UNUSABLE_PATH, WebSocketDialer, client_config};

/// Where the shared UDP sockets are open, one for each kind of server; the OS picks the ports. The
/// first one that reaches a server is used, so IPv4 goes first: on some systems the IPv6 socket
/// takes itself for one that reaches both.
const UDP_BIND_ADDRS: [SocketAddr; 2] = [
    SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
    SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
];

/// Extracts the actual remote socket IP of an incoming transaction (never from spoofable headers).
pub(crate) fn peer_ip_of(tx: &Transaction) -> Option<IpAddr> {
    let remote = tx.connection.as_ref()?.get_remote_addr()?;
    let sock: SocketAddr = remote.addr.clone().try_into().ok()?;
    Some(sock.ip())
}

/// How lines reach a server that has to prove who it is; the errors say why they cannot.
pub(crate) struct Secured {
    pub tls: Result<Arc<TlsDialer>, String>,
    pub websocket: Result<Arc<WebSocketDialer>, String>,
    /// For the TURN servers.
    pub turn: Result<Arc<ClientConfig>, String>,
}

impl Secured {
    fn unavailable(reason: &str) -> Self {
        Self {
            tls: Err(reason.to_owned()),
            websocket: Err(reason.to_owned()),
            turn: Err(reason.to_owned()),
        }
    }

    /// `trust` and `identity` (certificate and key) are PEM. An error: nobody can be trusted, or
    /// the pins cannot be used.
    fn new(
        trust: Vec<u8>,
        identity: Option<(Vec<u8>, Vec<u8>)>,
        pins: &[String],
        cancel: &CancellationToken,
    ) -> SipResult<Self> {
        let trusted = trust_in(&trust)?;
        // The pins and our certificate are for the SIP servers. A TURN server is somebody else.
        let turn = client_config(trusted.clone(), None);
        let verifier: Arc<dyn ServerCertVerifier> = if pins.is_empty() {
            trusted
        } else {
            Arc::new(SpkiPinningVerifier::new(trusted, parse_spki_pins(pins)?))
        };
        let websocket = WebSocketDialer::new(
            Arc::clone(&verifier),
            identity.as_ref().map(|(cert, key)| (&cert[..], &key[..])),
            cancel.child_token(),
        );
        let websocket = websocket.map(Arc::new).map_err(|err| {
            tracing::warn!(%err, "WSS lines are unavailable");
            err.to_string()
        });
        Ok(Self {
            tls: Ok(Arc::new(TlsDialer::new(
                verifier,
                identity,
                cancel.child_token(),
            ))),
            websocket,
            turn: turn.map(Arc::new).map_err(|err| err.to_string()),
        })
    }
}

/// The running endpoint shared by every line.
pub(crate) struct Transports {
    pub endpoint: EndpointInnerRef,
    pub secured: Secured,
    trusted_peers: TrustedPeers,
    pub our_address: Arc<OurAddress>,
    /// Shared with the calls: every request says whether we know session timers.
    pub session_timer: SessionTimerSecs,
    /// Taken once by the engine, which answers incoming requests.
    pub incoming: Option<TransactionReceiver>,
    cancel: CancellationToken,
    udp_bound: bool,
}

impl Transports {
    /// Binds and serves the shared UDP sockets on first use by a UDP line. A device may lack IPv4 or
    /// IPv6; only without both there is no UDP.
    pub(crate) async fn ensure_udp(&mut self) -> SipResult<()> {
        if self.udp_bound {
            return Ok(());
        }
        let mut refused = None;
        for local in UDP_BIND_ADDRS {
            let (peers, cancel) = (self.trusted_peers.clone(), self.cancel.child_token());
            match udp_socket::open(local, peers, cancel).await {
                Ok(udp) => {
                    let layer = &self.endpoint.transport_layer;
                    layer.add_transport(udp.socket.clone());
                    layer.inner.serve_connection(udp.socket);
                    layer.inner.serve_connection(udp.long_messages);
                    self.udp_bound = true;
                    tracing::info!(%local, "opened a UDP socket for SIP");
                }
                Err(err) => {
                    tracing::warn!(%local, %err, "no UDP socket for SIP");
                    refused = Some(err);
                }
            }
        }
        match refused {
            Some(err) if !self.udp_bound => {
                Err(SipError::Sip(format!("cannot open a UDP socket: {err}")))
            }
            _ => Ok(()),
        }
    }

    /// Stops the endpoint and every transport it owns.
    pub fn shutdown(&self) {
        self.cancel.cancel();
    }
}

/// Configures TLS trust and starts serving SIP transactions (UDP binds lazily when needed). The UDP
/// socket and the digest guard take `trusted_peers` for the servers of the lines.
pub(crate) async fn start(
    trust: TlsTrust,
    client_identity: Option<(Vec<u8>, Vec<u8>)>,
    tls_spki_pins: &[String],
    request_timeout: Duration,
    session_timer: SessionTimerSecs,
    trusted_peers: TrustedPeers,
    network: NetworkBackend,
) -> SipResult<Transports> {
    let cancel = CancellationToken::new();
    let names = Box::new(Names::new(network.clone()));
    let transport_layer = TransportLayer::new_with_domain_resolver(cancel.child_token(), names);

    // Fail-closed: only `WebSocketDialer` opens a WebSocket, and only `TlsDialer` a TLS connection.
    // WORKAROUND(rsipstack 0.8.13): a request that finds no connection opens one by itself and checks
    // the certificate for the IP address. Delete when `tls.rs` and `websocket.rs` are deleted; then
    // the true TLS configuration is set here.
    transport_layer.set_ws_path(UNUSABLE_PATH);
    transport_layer.set_tls_config(TlsConfig {
        ca_certs: Some(Vec::new()),
        sni_hostname: Some(UNUSABLE_NAME.to_owned()),
        ..Default::default()
    });
    let secured = match load_trust(trust).await {
        Ok(pem) => Secured::new(pem, client_identity, tls_spki_pins, &cancel),
        Err(err) => Err(err),
    };
    let secured = secured.unwrap_or_else(|err| {
        tracing::warn!(%err, "TLS and WSS lines are unavailable");
        Secured::unavailable(&err.to_string())
    });

    let our_address = Arc::new(OurAddress::new(&transport_layer, network.clone()));
    let endpoint = EndpointBuilder::new()
        .with_inspector(Box::new(Inspector::new(
            trusted_peers.clone(),
            Arc::clone(&our_address),
            Arc::clone(&session_timer),
        )))
        .with_target_locator(Box::new(NextHop {
            network,
            peers: trusted_peers.clone(),
        }))
        .with_user_agent(&format!(
            "{}/{}",
            crate::APP_NAME,
            env!("CARGO_PKG_VERSION")
        ))
        .with_option(EndpointOption {
            t1x64: request_timeout,
            // Without a name of ours every Call-ID ends with the domain of the library's authors.
            callid_suffix: Some(crate::APP_NAME.to_owned()),
            ..Default::default()
        })
        .with_cancel_token(cancel.clone())
        .with_transport_layer(transport_layer)
        .build();

    let incoming = endpoint
        .incoming_transactions()
        .map_err(|err| SipError::Sip(format!("cannot receive SIP requests: {err}")))?;
    let inner = endpoint.inner.clone();
    let serving = endpoint.inner.clone();
    let mut serving = Box::pin(async move {
        if let Err(err) = serving.serve().await {
            tracing::error!(%err, "SIP endpoint stopped");
        }
    });
    // On its first step the endpoint starts a reader for every socket it already has. Taking that
    // step now, while there is none, leaves the UDP socket to `ensure_udp` alone: two readers of
    // one socket hand over datagrams in the wrong order.
    let first_step = std::future::poll_fn(|cx| Poll::Ready(serving.as_mut().poll(cx))).await;
    if first_step.is_pending() {
        tokio::spawn(serving);
    }

    Ok(Transports {
        endpoint: inner,
        secured,
        trusted_peers,
        our_address,
        session_timer,
        incoming: Some(incoming),
        cancel,
        udp_bound: false,
    })
}

async fn load_trust(trust: TlsTrust) -> SipResult<Vec<u8>> {
    match trust {
        #[cfg(test)]
        TlsTrust::Pem(pem) => Ok(pem),
        TlsTrust::SystemPlusPem(extra) => {
            let mut pem = match tokio::task::spawn_blocking(trust::system_roots_pem)
                .await
                .map_err(|err| SipError::Sip(format!("trust store task failed: {err}")))?
            {
                Ok(system) => system,
                Err(_) if !extra.is_empty() => Vec::new(),
                Err(err) => return Err(err),
            };
            if !pem.is_empty() && !pem.ends_with(b"\n") {
                pem.push(b'\n');
            }
            pem.extend_from_slice(&extra);
            Ok(pem)
        }
        TlsTrust::System => tokio::task::spawn_blocking(trust::system_roots_pem)
            .await
            .map_err(|err| SipError::Sip(format!("trust store task failed: {err}")))?,
    }
}
