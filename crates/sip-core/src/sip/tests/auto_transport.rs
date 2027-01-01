//! A line with `Transport::Auto` against registrars that take only one transport (RFC 3263).

use crate::media::rtp::socket::hear;
use std::sync::Arc;

use hickory_resolver::proto::rr::RData;
use hickory_resolver::proto::rr::rdata::SRV;
use tokio::net::UdpSocket;

use super::registration::{
    Registrar, client_with_pins, line_for, silent_registrar, tcp_registrar, udp_registrar,
};
use super::*;
use crate::config::simulated_network::{Kind, SimulatedNetwork};

const DOMAIN: &str = "pbx.test";

/// What the line is told until it is registered.
async fn found_transport(events: &mut UnboundedReceiver<SipEvent>) -> Vec<Transport> {
    let mut found = Vec::new();
    let registered = async {
        while let Some(event) = events.recv().await {
            match event {
                SipEvent::TransportFound { transport, .. } => found.push(transport),
                SipEvent::Registration { state, .. } => match state {
                    RegistrationState::Registered => return,
                    RegistrationState::Registering => {}
                    other => panic!("{other:?} while there is more to try"),
                },
                _ => {}
            }
        }
    };
    tokio::time::timeout(WAIT, registered)
        .await
        .expect("registered");
    found
}

fn auto_line(registrar: &Registrar) -> SipLine {
    line_for(registrar, Transport::Auto, PASSWORD)
}

/// A line that only names its domain, and the network whose DNS knows it.
struct Named {
    line: SipLine,
    network: Arc<SimulatedNetwork>,
}

impl Named {
    fn new() -> Self {
        let mut line = plain_line();
        line.domain = DOMAIN.to_owned();
        line.sip_server = DOMAIN.to_owned();
        line.transport = Transport::Auto;
        line.username = String::from("alice");
        line.auth_id = String::from(AUTH_ID);
        line.password = PASSWORD.to_owned();
        line.has_password = true;
        let network = SimulatedNetwork::new(Kind::Ipv4);
        Self { line, network }
    }

    fn announce(&self, service: &str, priority: u16, port: u16) {
        let host = "127.0.0.1.".parse().expect("name");
        let srv = RData::SRV(SRV::new(priority, 1, port, host));
        self.network.announce(&format!("{service}.{DOMAIN}"), srv);
    }

    fn start(&self, ca: &TestCa) -> (SipClient, UnboundedReceiver<SipEvent>) {
        let engine = SipClient::start(EngineConfig {
            unregister_timeout: UNREGISTER_WAIT,
            server_check_interval: Duration::ZERO,
            request_timeout: TEST_REQUEST_TIMEOUT,
            tls_trust: TlsTrust::Pem(ca.pem.as_bytes().to_vec()),
            audio: AudioBackend::Silent,
            network: NetworkBackend::Simulated(Arc::clone(&self.network)),
            ..EngineConfig::default()
        });
        engine.expect("engine starts")
    }
}

#[tokio::test]
async fn the_only_transport_of_the_server_is_found_and_used() {
    let ca = test_ca();
    let udp = udp_registrar(PASSWORD).await;
    let tcp = tcp_registrar(PASSWORD, None).await;
    let tls = tcp_registrar(PASSWORD, Some(tls_acceptor(&ca))).await;
    let each = [
        (&udp, Transport::Udp),
        (&tcp, Transport::Tcp),
        (&tls, Transport::Tls),
    ];
    let tries = each.map(|(registrar, transport)| {
        let pem = &ca.pem;
        async move {
            let (mut engine, mut events) = client_with_pins(pem, vec![]);
            engine.register(&auto_line(registrar)).expect("queued");
            assert_eq!(found_transport(&mut events).await, [transport]);
            let request = registrar.requests().pop().expect("a request");
            let via = header(&request, "Via").expect("Via").to_uppercase();
            let label = transport.label();
            assert!(via.starts_with(&format!("SIP/2.0/{label} ")), "{via}");
            let contact = header(&request, "Contact").expect("Contact");
            let named = contact
                .to_uppercase()
                .contains(&format!("TRANSPORT={label}"));
            assert_eq!(named, transport != Transport::Udp, "{contact}");
            engine.shutdown().await;
            let last = registrar.requests().pop().expect("a request");
            assert_eq!(header(&last, "Expires"), Some("0"), "{last}");
        }
    });
    let [udp, tcp, tls] = tries;
    tokio::join!(udp, tcp, tls);
}

/// RFC 3263 section 4.3, and RFC 5922 section 7.3: the certificate is for the domain, whatever host
/// the DNS names.
#[tokio::test]
async fn the_dns_leads_to_the_server_and_the_certificate_proves_it() {
    for (certified, wanted) in [(DOMAIN, Transport::Tls), ("127.0.0.1", Transport::Udp)] {
        let ca = test_ca();
        let acceptor = tls_acceptor_for(&ca, certified).0;
        let tls = tcp_registrar(PASSWORD, Some(acceptor)).await;
        let udp = udp_registrar(PASSWORD).await;
        let named = Named::new();
        named.announce("_sips._tcp", 1, tls.addr.port());
        named.announce("_sip._udp", 1, udp.addr.port());
        let (mut engine, mut events) = named.start(&ca);
        engine.register(&named.line).expect("queued");
        assert_eq!(found_transport(&mut events).await, [wanted]);
        let (used, other) = match wanted {
            Transport::Tls => (tls, udp),
            _ => (udp, tls),
        };
        assert_eq!(other.requests(), Vec::<String>::new());
        let request = used.requests().remove(0);
        assert!(
            request.starts_with(&format!("REGISTER sip:{DOMAIN}")),
            "{request}"
        );
        engine.shutdown().await;
    }
}

/// RFC 3263 section 4.3: a server that is silent or answers 503 is passed over.
#[tokio::test]
async fn the_next_server_of_the_domain_takes_over() {
    let ca = test_ca();
    let busy = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let silent = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let good = udp_registrar(PASSWORD).await;
    let mut named = Named::new();
    named.line.transport = Transport::Udp;
    let port = |socket: &UdpSocket| socket.local_addr().expect("address").port();
    named.announce("_sip._udp", 1, port(&busy));
    named.announce("_sip._udp", 2, port(&silent));
    named.announce("_sip._udp", 3, good.addr.port());
    let (mut engine, mut events) = named.start(&ca);
    let overloaded = async {
        let mut buf = [0u8; 4096];
        loop {
            let (len, from) = hear(&busy, &mut buf).await.expect("recv");
            let request = String::from_utf8_lossy(&buf[..len]).into_owned();
            let refusal = reply(&request, PASSWORD).expect("a REGISTER");
            let refusal = refusal.replace("401 Unauthorized", "503 Service Unavailable");
            busy.send_to(refusal.as_bytes(), from).await.expect("send");
        }
    };
    engine.register(&named.line).expect("queued");
    tokio::select! {
        found = found_transport(&mut events) => assert_eq!(found, [], "the user has chosen UDP"),
        () = overloaded => {}
    }
    assert!(!good.requests().is_empty());
    engine.shutdown().await;
}

/// The line registers at the first try, so nothing but the found transport says that the lamp has to
/// ask again.
#[tokio::test]
async fn a_lamp_does_not_wait_long_when_the_first_try_works() {
    // Beside a port UDP is the first to be tried.
    let udp = udp_registrar(PASSWORD).await;
    let mut line = auto_line(&udp);
    line.domain = String::from("127.0.0.1");
    let (engine, mut events) = client_with_pins("", vec![]);
    let targets = vec![String::from("201@127.0.0.1")];
    let watch = SipCommand::WatchBlf {
        line: line.clone(),
        targets,
    };
    engine.send(watch).expect("queued");
    engine.send(SipCommand::Register { line }).expect("queued");
    assert_eq!(found_transport(&mut events).await, [Transport::Udp]);
    until_subscribed(&udp).await;
    engine.shutdown().await;
}

/// The lamp has asked; the mailbox subscribes by itself and proves nothing.
async fn until_subscribed(registrar: &Registrar) {
    let subscribed = async {
        let is_subscribe = |r: &String| r.starts_with("SUBSCRIBE sip:201@");
        while !registrar.requests().iter().any(is_subscribe) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(3), subscribed)
        .await
        .expect("SUBSCRIBE over the transport that was found");
}

/// What the line subscribes to waits until there is a server to ask, and goes the same way.
#[tokio::test]
async fn a_lamp_waits_for_the_server_and_follows_it() {
    let ca = test_ca();
    // Windows keeps some ports from UDP alone, so another one is taken until both are free.
    let (tcp, udp) = loop {
        let tcp = tcp_registrar(PASSWORD, None).await;
        if let Some(udp) = silent_registrar(tcp.addr.port()).await {
            break (tcp, udp);
        }
    };
    let mut line = auto_line(&tcp);
    line.domain = String::from("127.0.0.1");
    let (engine, mut events) = client_with_pins(&ca.pem, vec![]);
    let targets = vec![String::from("201@127.0.0.1")];
    for command in [
        SipCommand::WatchBlf {
            line: line.clone(),
            targets,
        },
        SipCommand::Register { line },
    ] {
        engine.send(command).expect("queued");
    }
    assert_eq!(found_transport(&mut events).await, [Transport::Tcp]);
    until_subscribed(&tcp).await;
    let over_udp = udp.requests();
    assert!(
        over_udp.iter().all(|r| r.starts_with("REGISTER ")),
        "{over_udp:?}"
    );
    engine.shutdown().await;
}
