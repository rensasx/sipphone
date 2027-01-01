//! REGISTER on the wire: a fake registrar speaks SIP over UDP, TCP and TLS to the real engine.

use crate::media::rtp::socket::hear;
use std::num::NonZeroU16;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};

use super::*;

async fn serve_udp(socket: UdpSocket, seen: Seen, password: String) {
    let mut buf = vec![0u8; 8192];
    while let Ok((len, from)) = hear(&socket, &mut buf).await {
        let request = String::from_utf8_lossy(&buf[..len]).into_owned();
        seen.lock().expect("seen").push(request.clone());
        if let Some(response) = reply(&request, &password)
            && socket.send_to(response.as_bytes(), from).await.is_err()
        {
            break;
        }
    }
}

async fn serve_stream<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    seen: Seen,
    password: String,
) {
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
        }
        while let Some(end) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            let raw: Vec<u8> = pending.drain(..end + 4).collect();
            let request = String::from_utf8_lossy(&raw).trim_start().to_owned();
            if request.is_empty() {
                continue;
            }
            seen.lock().expect("seen").push(request.clone());
            if let Some(response) = reply(&request, &password)
                && stream.write_all(response.as_bytes()).await.is_err()
            {
                return;
            }
        }
    }
}

pub(super) struct Registrar {
    pub(super) addr: SocketAddr,
    seen: Seen,
}

impl Registrar {
    pub(super) fn requests(&self) -> Vec<String> {
        self.seen.lock().expect("seen").clone()
    }
}

/// Hears all on this port and answers nothing; `None` when the port is not free for UDP.
pub(super) async fn silent_registrar(port: u16) -> Option<Registrar> {
    let socket = UdpSocket::bind(("127.0.0.1", port)).await.ok()?;
    let addr = socket.local_addr().expect("addr");
    let seen = Seen::default();
    let heard = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        while let Ok((len, _)) = hear(&socket, &mut buf).await {
            let request = String::from_utf8_lossy(&buf[..len]).into_owned();
            heard.lock().expect("seen").push(request);
        }
    });
    Some(Registrar { addr, seen })
}

pub(super) async fn udp_registrar(password: &str) -> Registrar {
    let socket = UdpSocket::bind("127.0.0.1:0").await.expect("udp bind");
    let addr = socket.local_addr().expect("addr");
    let seen = Seen::default();
    tokio::spawn(serve_udp(socket, Arc::clone(&seen), password.to_owned()));
    Registrar { addr, seen }
}

pub(super) async fn tcp_registrar(password: &str, acceptor: Option<TlsAcceptor>) -> Registrar {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("tcp bind");
    let addr = listener.local_addr().expect("addr");
    let seen = Seen::default();
    let (shared, pw) = (Arc::clone(&seen), password.to_owned());
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (seen, pw) = (Arc::clone(&shared), pw.clone());
            match acceptor.clone() {
                Some(acceptor) => {
                    tokio::spawn(async move {
                        if let Ok(tls) = acceptor.accept(stream).await {
                            serve_stream(tls, seen, pw).await;
                        }
                    });
                }
                None => {
                    tokio::spawn(serve_stream(stream, seen, pw));
                }
            }
        }
    });
    Registrar { addr, seen }
}

pub(super) fn line_for(registrar: &Registrar, transport: Transport, password: &str) -> SipLine {
    let mut line = plain_line();
    line.domain = registrar.addr.ip().to_string();
    line.sip_server = line.domain.clone();
    line.port = NonZeroU16::new(registrar.addr.port());
    line.transport = transport;
    line.username = String::from("alice");
    line.auth_id = String::from(AUTH_ID);
    line.password = password.to_owned();
    line.has_password = true;
    line.register_expires = REGISTER_EXPIRES.parse().ok();
    line
}

pub(super) fn client_with_pins(
    trust_pem: &str,
    tls_spki_pins: Vec<String>,
) -> (SipClient, UnboundedReceiver<SipEvent>) {
    SipClient::start(EngineConfig {
        unregister_timeout: UNREGISTER_WAIT,
        server_check_interval: Duration::ZERO,
        watch_network: true,
        notify_wait: WAIT,
        media_timeout: TEST_MEDIA_TIMEOUT,
        session_timer_secs: TEST_SESSION_TIMER_SECS,
        request_timeout: TEST_REQUEST_TIMEOUT,
        max_calls: 8,
        max_conference_calls: 3,
        tls_trust: TlsTrust::Pem(trust_pem.as_bytes().to_vec()),
        tls_spki_pins,
        tls_client_identity: None,
        audio: AudioBackend::Silent,
        manage_audio: true,
        network: NetworkBackend::System,
    })
    .expect("engine starts")
}

fn failure_reason(state: RegistrationState) -> String {
    match state {
        RegistrationState::Failed { reason } => reason,
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Registers with the right password, checks the Digest exchange, then unregisters.
async fn register_and_unregister(registrar: Registrar, transport: Transport, trust_pem: &str) {
    let (mut engine, mut events) = client(trust_pem);
    engine
        .register(&line_for(&registrar, transport, PASSWORD))
        .expect("queue registration");

    assert_eq!(
        wait_for(&mut events, |_| true).await,
        RegistrationState::Registering
    );
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;

    let requests = registrar.requests();
    assert!(requests.len() >= 2, "challenge then authenticated REGISTER");
    assert!(header(&requests[0], "Authorization").is_none());
    let authed = &requests[1];
    assert!(header(authed, "Authorization").is_some());
    assert!(
        header(authed, "User-Agent")
            .is_some_and(|ua| ua.starts_with(&format!("{}/", crate::APP_NAME)))
    );
    if let Some(supported) = header(authed, "Supported") {
        assert!(
            !supported.contains("outbound") && !supported.contains("path"),
            "REGISTER must not advertise unbuilt outbound/path: {supported}"
        );
    }
    assert!(
        header(authed, "Expires").is_some_and(|e| e == REGISTER_EXPIRES)
            || header(authed, "Contact")
                .is_some_and(|c| c.contains(&format!("expires={REGISTER_EXPIRES}")))
    );

    engine.unregister(LINE_ID).expect("queue unregister");
    wait_for(&mut events, |s| *s == RegistrationState::Unregistered).await;
    let last = registrar.requests().pop().expect("a request");
    assert!(
        header(&last, "Expires").is_some_and(|e| e == "0")
            || header(&last, "Contact").is_some_and(|c| c.contains("expires=0")),
        "unregister must send expires=0:\n{last}"
    );
}

#[tokio::test]
async fn registers_over_udp_with_digest_auth() {
    let registrar = udp_registrar(PASSWORD).await;
    register_and_unregister(registrar, Transport::Udp, "").await;
}

/// RFC 4028 section 7.1: only one who uses session timers says so.
#[tokio::test]
async fn a_registration_names_session_timers_only_when_they_are_on() {
    for (secs, named) in [(0, false), (1800, true)] {
        let registrar = udp_registrar(PASSWORD).await;
        let (mut engine, mut events) = client_with_options("", TEST_MEDIA_TIMEOUT, secs);
        let line = line_for(&registrar, Transport::Udp, PASSWORD);
        engine.register(&line).expect("queued");
        wait_for(&mut events, |s| *s == RegistrationState::Registered).await;
        let register = registrar.requests().remove(0);
        let mut supported = register.lines().filter(|l| l.starts_with("Supported:"));
        assert_eq!(supported.any(|l| l.contains("timer")), named, "{register}");
    }
}

#[tokio::test]
async fn registers_over_tcp_with_digest_auth() {
    let registrar = tcp_registrar(PASSWORD, None).await;
    register_and_unregister(registrar, Transport::Tcp, "").await;
}

#[tokio::test]
async fn registers_over_tls_when_the_server_certificate_is_trusted() {
    let ca = test_ca();
    let registrar = tcp_registrar(PASSWORD, Some(tls_acceptor(&ca))).await;
    register_and_unregister(registrar, Transport::Tls, &ca.pem).await;
}

#[tokio::test]
async fn tls_refuses_a_server_the_trust_store_does_not_know() {
    let server_ca = test_ca();
    let other_ca = test_ca();
    let registrar = tcp_registrar(PASSWORD, Some(tls_acceptor(&server_ca))).await;
    let (mut engine, mut events) = client(&other_ca.pem);
    engine
        .register(&line_for(&registrar, Transport::Tls, PASSWORD))
        .expect("queue registration");

    let state = wait_for(&mut events, is_failed).await;
    assert!(!failure_reason(state).is_empty());
    assert!(
        registrar.requests().is_empty(),
        "no SIP traffic may reach an unverified server"
    );
}

#[tokio::test]
async fn tls_accepts_server_matching_spki_pin() {
    let ca = test_ca();
    let (acceptor, pin) = tls_acceptor_with_pin(&ca);
    let registrar = tcp_registrar(PASSWORD, Some(acceptor)).await;
    let (mut engine, mut events) = client_with_pins(&ca.pem, vec![pin]);
    engine
        .register(&line_for(&registrar, Transport::Tls, PASSWORD))
        .expect("queue registration");
    loop {
        match wait_for(&mut events, |_| true).await {
            RegistrationState::Registering => continue,
            RegistrationState::Registered => break,
            other => panic!("unexpected registration state: {other:?}"),
        }
    }
    engine.shutdown().await;
}

#[tokio::test]
async fn tls_refuses_server_when_spki_pin_mismatches() {
    let ca = test_ca();
    let (acceptor, _good_pin) = tls_acceptor_with_pin(&ca);
    let registrar = tcp_registrar(PASSWORD, Some(acceptor)).await;
    let wrong_pin = "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let (mut engine, mut events) = client_with_pins(&ca.pem, vec![String::from(wrong_pin)]);
    engine
        .register(&line_for(&registrar, Transport::Tls, PASSWORD))
        .expect("queue registration");

    let state = wait_for(&mut events, is_failed).await;
    assert!(!failure_reason(state).is_empty());
    assert!(
        registrar.requests().is_empty(),
        "no SIP traffic may reach a server whose SPKI pin does not match"
    );
}

#[tokio::test]
async fn tls_line_reconnects_and_reregisters_on_network_change() {
    let ca = test_ca();
    let registrar = tcp_registrar(PASSWORD, Some(tls_acceptor(&ca))).await;
    let (mut engine, mut events) = client(&ca.pem);
    engine
        .register(&line_for(&registrar, Transport::Tls, PASSWORD))
        .expect("queue registration");
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;
    let before = registrar.requests().len();

    engine
        .send(SipCommand::NetworkChanged)
        .expect("queue network change");
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registering)).await;
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;
    assert!(
        registrar.requests().len() > before,
        "network change must trigger a fresh REGISTER"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn a_shell_that_watches_the_network_itself_is_still_obeyed() {
    let registrar = udp_registrar(PASSWORD).await;
    let (mut engine, mut events) = SipClient::start(EngineConfig {
        watch_network: false,
        ..super::test_config("", TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS)
    })
    .expect("engine starts");
    engine
        .register(&line_for(&registrar, Transport::Udp, PASSWORD))
        .expect("queue registration");
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;

    engine
        .send(SipCommand::NetworkChanged)
        .expect("queue network change");
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registering)).await;
    wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;
    engine.shutdown().await;
}

#[tokio::test]
async fn a_wrong_password_is_reported_as_rejected() {
    let registrar = udp_registrar("another-password").await;
    let (mut engine, mut events) = client("");
    engine
        .register(&line_for(&registrar, Transport::Udp, PASSWORD))
        .expect("queue registration");

    let reason = failure_reason(wait_for(&mut events, is_failed).await);
    assert!(reason.contains("403"), "reason was: {reason}");
}

#[tokio::test]
async fn an_unreachable_tcp_registrar_is_reported_as_failed() {
    let registrar = tcp_registrar(PASSWORD, None).await;
    let mut line = line_for(&registrar, Transport::Tcp, PASSWORD);
    // A port nothing listens on: bind, note the port, release it.
    let unused = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    line.port = NonZeroU16::new(unused.local_addr().expect("addr").port());
    drop(unused);

    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queue registration");
    let reason = failure_reason(wait_for(&mut events, is_failed).await);
    assert!(!reason.is_empty());
}

#[tokio::test]
async fn an_invalid_line_fails_without_any_network_traffic() {
    let registrar = udp_registrar(PASSWORD).await;
    let mut line = line_for(&registrar, Transport::Udp, PASSWORD);
    line.domain.clear();
    line.sip_server.clear();

    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queue registration");
    let reason = failure_reason(wait_for(&mut events, is_failed).await);
    assert!(reason.contains("server address"), "reason was: {reason}");
    assert!(registrar.requests().is_empty());
}

#[tokio::test]
async fn shutdown_unregisters_every_line() {
    let registrar = udp_registrar(PASSWORD).await;
    let (mut engine, mut events) = client("");
    engine
        .register(&line_for(&registrar, Transport::Udp, PASSWORD))
        .expect("queue registration");
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;

    engine.shutdown().await;

    let last = registrar.requests().pop().expect("a request");
    assert!(
        header(&last, "Expires").is_some_and(|e| e == "0")
            || header(&last, "Contact").is_some_and(|c| c.contains("expires=0")),
        "shutdown must send expires=0:\n{last}"
    );
}

#[tokio::test]
async fn registers_with_sha256_and_auth_int_challenge() {
    let socket = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let addr = socket.local_addr().expect("addr");
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        while let Ok((len, from)) = hear(&socket, &mut buf).await {
            let msg = String::from_utf8_lossy(&buf[..len]).into_owned();
            if !msg.starts_with("REGISTER ") {
                continue;
            }
            log.lock().expect("seen").push(msg.clone());
            let resp = if header(&msg, "Authorization").is_some() {
                fakes::uas::respond(&msg, 200, "OK", Some("reg1"), "Expires: 120\r\n", "")
            } else {
                let challenge = format!(
                    "WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{NONCE}\", algorithm=SHA-256, qop=\"auth,auth-int\"\r\n"
                );
                fakes::uas::respond(&msg, 401, "Unauthorized", Some("reg1"), &challenge, "")
            };
            let _ = socket.send_to(resp.as_bytes(), from).await;
        }
    });

    let mut line = plain_line();
    line.domain = addr.ip().to_string();
    line.sip_server = addr.ip().to_string();
    line.port = NonZeroU16::new(addr.port());
    line.transport = Transport::Udp;
    line.username = String::from("alice");
    line.auth_id = String::from(AUTH_ID);
    line.password = String::from(PASSWORD);
    line.register_expires = REGISTER_EXPIRES.parse().ok();

    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queue registration");
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;

    let requests = seen.lock().expect("seen").clone();
    let authed = requests
        .iter()
        .find(|m| header(m, "Authorization").is_some())
        .expect("authenticated REGISTER");
    let auth = header(authed, "Authorization").expect("auth header");
    let upper = auth.to_ascii_uppercase();
    assert!(
        upper.contains("SHA256") || upper.contains("SHA-256"),
        "expected SHA-256 digest in Authorization: {auth}"
    );
    assert!(
        auth.to_ascii_lowercase().contains("qop="),
        "expected qop in Authorization: {auth}"
    );
}

#[tokio::test]
async fn srv_resolver_resolves_ip_targets_for_udp_tcp_tls() {
    use rsipstack::platform::CancellationToken;
    use rsipstack::transport::{SipAddr, TransportLayer};

    let cancel = CancellationToken::new();
    let tl = TransportLayer::new(cancel.clone());
    let udp = rsipstack::transport::udp::UdpConnection::create_connection(
        "127.0.0.1:0".parse().expect("addr"),
        None,
        Some(cancel.child_token()),
    )
    .await
    .expect("udp");
    tl.add_transport(udp.into());

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("tcp bind");
    let tcp_port = listener.local_addr().expect("tcp addr").port();

    for (transport, host) in [
        (
            rsipstack::sip::Transport::Udp,
            String::from("localhost:5060"),
        ),
        (
            rsipstack::sip::Transport::Tcp,
            format!("localhost:{tcp_port}"),
        ),
    ] {
        let target = SipAddr {
            r#type: Some(transport),
            addr: rsipstack::sip::HostWithPort::try_from(host.as_str()).expect("host"),
        };
        let resolved = tl.lookup(&target, None).await;
        assert!(
            resolved.is_ok(),
            "lookup failed for {transport:?} ({host}): {resolved:?}"
        );
    }
    let tls_target = SipAddr {
        r#type: Some(rsipstack::sip::Transport::Tls),
        addr: rsipstack::sip::HostWithPort::try_from("localhost:5061").expect("host"),
    };
    let tls_resolved = tl.inner.domain_resolver.resolve(&tls_target).await;
    assert!(
        tls_resolved.is_ok(),
        "TLS domain resolve failed: {tls_resolved:?}"
    );
    cancel.cancel();
}
