//! Everything a line has open when the device moves to another network: the registration, a lamp and
//! a call go on over the new connection and name it, and the old one is closed.

use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message;

use super::fakes::uas::{V4, V6, answer_sdp_at, audio, next_call, registered_as, respond};
use super::network_change::next_message;
use super::websocket::{Greeting, PATH};
use super::{
    AUTH_ID, Commands as _, PASSWORD, SipClient, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS, WAIT,
    header, plain_line, reply, test_ca, test_config, tls_acceptor_for,
};
#[cfg(not(windows))]
use crate::config::simulated_network::{Kind, SimulatedNetwork};
use crate::{
    CallEvent, EngineConfig, NetworkBackend, RegistrationState, SipCommand, SipEvent, SipLine,
    SrtpMode, Transport,
};

/// The only name in the certificate of the PBX. Who asks for its bare address is refused.
const NAME: &str = "localhost";
const LAMP: &str = "1001@localhost";

#[derive(Clone)]
struct Arrived {
    connection: usize,
    /// The address the engine has on that connection.
    from: SocketAddr,
    message: String,
}

/// What the PBX has seen; connections count from 0.
#[derive(Default)]
struct Seen {
    arrived: Mutex<Vec<Arrived>>,
    /// The connections that the engine has closed.
    closed: Mutex<Vec<usize>>,
    /// TLS handshakes that the engine broke off.
    broken: AtomicUsize,
    /// How long a new connection waits for its handshake, in milliseconds.
    slow: AtomicU64,
}

/// A PBX that serves many connections at once, all of the same transport.
struct Pbx {
    address: SocketAddr,
    transport: Transport,
    ca_pem: String,
    seen: Arc<Seen>,
}

struct Session {
    number: usize,
    from: SocketAddr,
    pbx: SocketAddr,
    transport: Transport,
    seen: Arc<Seen>,
}

impl Session {
    /// Notes the message and says what the PBX answers.
    fn hear(&self, message: String) -> Option<String> {
        let transport = match self.transport {
            Transport::Wss => "ws",
            Transport::Tls => "tls",
            _ => "tcp",
        };
        let contact = format!("Contact: <sip:200@{};transport={transport}>\r\n", self.pbx);
        let ok = |extra: &str, body: &str| respond(&message, 200, "OK", Some("pbx"), extra, body);
        let answer = match message.split_whitespace().next()? {
            "REGISTER" => reply(&message, PASSWORD),
            "INVITE" => Some(ok(&contact, &answer_sdp_at((self.pbx.ip(), 9).into()))),
            "SUBSCRIBE" => {
                let expires = header(&message, "Expires").expect("Expires");
                Some(ok(&format!("{contact}Expires: {expires}\r\n"), ""))
            }
            "BYE" | "OPTIONS" => Some(ok("", "")),
            _ => None,
        };
        self.seen.arrived.lock().expect("seen").push(Arrived {
            connection: self.number,
            from: self.from,
            message,
        });
        answer
    }

    async fn serve_stream(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin) {
        let (mut buffer, mut chunk) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = stream.read(&mut chunk).await {
            buffer.extend_from_slice(&chunk[..n]);
            while let Some(message) = next_message(&mut buffer) {
                if let Some(answer) = self.hear(message)
                    && stream.write_all(answer.as_bytes()).await.is_err()
                {
                    return;
                }
            }
        }
    }

    async fn serve_socket(&self, stream: impl AsyncRead + AsyncWrite + Unpin) {
        let mut socket = accept_hdr_async(stream, Greeting).await.expect("greeting");
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message
                && let Some(answer) = self.hear(text.to_string())
                && socket.send(Message::Text(answer.into())).await.is_err()
            {
                return;
            }
        }
    }

    async fn serve(self, stream: tokio::net::TcpStream, acceptor: TlsAcceptor) {
        tokio::time::sleep(Duration::from_millis(
            self.seen.slow.load(Ordering::Relaxed),
        ))
        .await;
        if self.transport == Transport::Tcp {
            self.serve_stream(stream).await;
        } else {
            let Ok(tls) = acceptor.accept(stream).await else {
                self.seen.broken.fetch_add(1, Ordering::Relaxed);
                return;
            };
            match self.transport {
                Transport::Wss => self.serve_socket(tls).await,
                _ => self.serve_stream(tls).await,
            }
        }
        self.seen.closed.lock().expect("closed").push(self.number);
    }
}

impl Pbx {
    async fn start_on(ip: IpAddr, transport: Transport) -> Self {
        let ca = test_ca();
        let (acceptor, _) = tls_acceptor_for(&ca, NAME);
        let listener = TcpListener::bind((ip, 0)).await.expect("bind");
        let pbx = listener.local_addr().expect("address");
        let seen = Arc::new(Seen::default());
        let shared = Arc::clone(&seen);
        tokio::spawn(async move {
            for number in 0.. {
                let Ok((stream, from)) = listener.accept().await else {
                    return;
                };
                // As an IPv4 address when it is one, also on a socket for both.
                let from = SocketAddr::new(from.ip().to_canonical(), from.port());
                // It names itself by the address that it was called at.
                let ip = if from.is_ipv4() { V4 } else { V6 };
                let session = Session {
                    number,
                    from,
                    pbx: SocketAddr::new(ip, pbx.port()),
                    transport,
                    seen: Arc::clone(&shared),
                };
                tokio::spawn(session.serve(stream, acceptor.clone()));
            }
        });
        Self {
            address: pbx,
            transport,
            ca_pem: ca.pem.clone(),
            seen,
        }
    }

    fn line(&self) -> SipLine {
        let mut line = plain_line();
        // A name leads to IPv4 first. A certificate needs one, and then every address is tried.
        line.domain = match self.address {
            SocketAddr::V6(at) if self.transport == Transport::Tcp && *at.ip() == V6 => {
                format!("[{}]", at.ip())
            }
            _ => String::from(NAME),
        };
        line.sip_server = line.domain.clone();
        line.port = NonZeroU16::new(self.address.port());
        line.username = String::from("alice");
        line.auth_id = String::from(AUTH_ID);
        line.password = String::from(PASSWORD);
        line.transport = self.transport;
        line.ws_path = String::from(PATH);
        line.srtp = SrtpMode::Disabled;
        line
    }

    fn all(&self, method: &str) -> Vec<Arrived> {
        let arrived = self.seen.arrived.lock().expect("seen");
        let wanted = arrived.iter().filter(|a| a.message.starts_with(method));
        wanted.cloned().collect()
    }

    /// The SUBSCRIBEs of the lamp; the line also asks for its mailbox.
    fn lamp(&self) -> Vec<Arrived> {
        let mut subscribes = self.all("SUBSCRIBE");
        subscribes.retain(|a| header(&a.message, "Event") == Some("dialog"));
        subscribes
    }

    async fn until(&self, what: &str, ready: impl Fn(&Self) -> bool) {
        let waiting = async {
            while !ready(self) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let waited = tokio::time::timeout(WAIT, waiting).await;
        waited.unwrap_or_else(|_| panic!("{:?}: no {what}", self.transport));
    }

    /// A registered line whose lamp is lit.
    async fn with_a_lamp(&self) -> (SipClient, UnboundedReceiver<SipEvent>) {
        self.with_a_lamp_in(NetworkBackend::System).await
    }

    async fn with_a_lamp_in(
        &self,
        network: NetworkBackend,
    ) -> (SipClient, UnboundedReceiver<SipEvent>) {
        let config = test_config(&self.ca_pem, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS);
        let started = SipClient::start(EngineConfig { network, ..config });
        let (mut engine, mut events) = started.expect("engine starts");
        registered_as(&self.line(), &mut engine, &mut events).await;
        engine
            .watch_blf(&self.line(), &[LAMP.to_owned()])
            .expect("queued");
        self.until("lamp", |pbx| !pbx.lamp().is_empty()).await;
        (engine, events)
    }

    fn was_closed(&self, connection: usize) -> bool {
        let closed = self.seen.closed.lock().expect("closed");
        closed.contains(&connection)
    }
}

/// RFC 3261 section 18.1.1: the `Via` names the transport and the address the request comes from.
fn assert_true_via(arrived: &Arrived, transport: &str) {
    let via = header(&arrived.message, "Via").expect("Via");
    let sender = format!("SIP/2.0/{transport} {}", arrived.from);
    assert_eq!(via.split(';').next(), Some(sender.as_str()), "{arrived:?}");
    assert!(via.contains(";rport"), "{via}");
    let has_alias = via.split(';').any(|param| param == "alias");
    assert_eq!(has_alias, transport != "WSS", "{via}");
}

impl std::fmt::Debug for Arrived {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{} {}\n{}", self.connection, self.from, self.message)
    }
}

async fn everything_moves(ip: IpAddr, transport: Transport, name: &str) {
    let pbx = Pbx::start_on(ip, transport).await;
    everything_moves_when(&pbx, NetworkBackend::System, || {}, name).await;
}

/// From a network with IPv4 only to one with IPv6 only, for a server with both kinds of address.
#[cfg(not(windows))]
async fn everything_moves_to_ipv6(transport: Transport, name: &str) {
    let pbx = Pbx::start_on(std::net::Ipv6Addr::UNSPECIFIED.into(), transport).await;
    let network = SimulatedNetwork::new(Kind::Ipv4);
    let simulated = NetworkBackend::Simulated(Arc::clone(&network));
    everything_moves_when(&pbx, simulated, || network.become_a(Kind::Ipv6), name).await;
    assert!(pbx.all("INVITE")[0].from.is_ipv4());
    assert!(pbx.all("BYE")[0].from.is_ipv6());
}

async fn everything_moves_when(
    pbx: &Pbx,
    network: NetworkBackend,
    change: impl FnOnce(),
    name: &str,
) {
    let (mut engine, mut events) = pbx.with_a_lamp_in(network).await;
    let call = engine.dial(&pbx.line(), "200", audio()).expect("queued");
    while next_call(&mut events).await != (call, CallEvent::Answered) {}
    pbx.until("ACK", |pbx| pbx.all("ACK").len() == 1).await;
    let lamp = pbx.lamp().remove(0);

    change();
    engine.send(SipCommand::NetworkChanged).expect("queued");
    pbx.until("move", |pbx| pbx.all("ACK").len() == 2).await;
    pbx.until("refresh", |pbx| pbx.lamp().len() == 2).await;
    engine.hangup(call).expect("queued");
    pbx.until("BYE", |pbx| !pbx.all("BYE").is_empty()).await;
    pbx.until("goodbye on the old connection", |pbx| pbx.was_closed(0))
        .await;

    for arrived in pbx.all("") {
        assert_true_via(&arrived, name);
    }
    let (moved, bye) = (pbx.all("INVITE").remove(1), pbx.all("BYE").remove(0));
    for arrived in [&moved, &bye] {
        assert_eq!(arrived.connection, 1, "{arrived:?}");
        let contact = header(&arrived.message, "Contact").expect("Contact");
        assert!(contact.contains(&arrived.from.to_string()), "{arrived:?}");
        assert_eq!(arrived.message.matches("Contact:").count(), 1);
    }
    let refreshed = pbx.lamp().remove(1);
    assert_eq!(refreshed.connection, 1);
    let call_id = |a: &Arrived| header(&a.message, "Call-ID").map(str::to_owned);
    assert_eq!(call_id(&refreshed), call_id(&lamp), "the same subscription");
    assert_ne!(header(&refreshed.message, "Expires"), Some("0"));
    assert!(!pbx.was_closed(1), "the new connection stays");
    assert_eq!(pbx.seen.broken.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn everything_moves_to_the_new_tcp_connection() {
    everything_moves(V4, Transport::Tcp, "TCP").await;
}

#[tokio::test]
async fn everything_moves_to_the_new_tls_connection() {
    everything_moves(V4, Transport::Tls, "TLS").await;
}

#[tokio::test]
async fn everything_moves_to_the_new_websocket() {
    everything_moves(V4, Transport::Wss, "WSS").await;
}

#[tokio::test]
async fn everything_moves_to_the_new_tcp_connection_over_ipv6() {
    everything_moves(V6, Transport::Tcp, "TCP").await;
}

#[tokio::test]
async fn everything_moves_to_the_new_tls_connection_over_ipv6() {
    everything_moves(V6, Transport::Tls, "TLS").await;
}

#[tokio::test]
async fn everything_moves_to_the_new_websocket_over_ipv6() {
    everything_moves(V6, Transport::Wss, "WSS").await;
}

#[cfg(not(windows))]
#[tokio::test]
async fn everything_moves_from_ipv4_to_ipv6_over_tcp() {
    everything_moves_to_ipv6(Transport::Tcp, "TCP").await;
}

#[cfg(not(windows))]
#[tokio::test]
async fn everything_moves_from_ipv4_to_ipv6_over_tls() {
    everything_moves_to_ipv6(Transport::Tls, "TLS").await;
}

#[cfg(not(windows))]
#[tokio::test]
async fn everything_moves_from_ipv4_to_ipv6_over_a_websocket() {
    everything_moves_to_ipv6(Transport::Wss, "WSS").await;
}

/// Between two connections there is nothing to send on. The library would open one of its own then,
/// ask the PBX for a certificate of its bare address and break the handshake off.
#[tokio::test]
async fn a_request_between_two_tls_connections_opens_none_of_its_own() {
    let pbx = Pbx::start_on(V4, Transport::Tls).await;
    let (mut engine, mut events) = pbx.with_a_lamp().await;
    pbx.seen.slow.store(1_000, Ordering::Relaxed);
    engine.send(SipCommand::NetworkChanged).expect("queued");
    super::wait_for(&mut events, |s| *s == RegistrationState::Registering).await;
    engine.watch_blf(&pbx.line(), &[]).expect("queued");
    super::wait_for(&mut events, |s| *s == RegistrationState::Registered).await;
    // A connection that was opened in between would have been served by now.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(pbx.seen.broken.load(Ordering::Relaxed), 0);
}
