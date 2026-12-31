//! Whose certificate a TLS line accepts: that of the server its settings name, however the line gets
//! there.

use std::collections::HashSet;

use tokio::net::TcpListener;

use super::fakes::uas::audio;
use super::registration::{Registrar, client_with_pins, line_for, tcp_registrar};
use super::*;

/// The only name in the certificate of the server; it stands for 127.0.0.1.
const NAME: &str = "localhost";

struct Server {
    ca: TestCa,
    pin: String,
    registrar: Registrar,
}

impl Server {
    async fn start() -> Self {
        let ca = test_ca();
        let (acceptor, pin) = tls_acceptor_for(&ca, NAME);
        let registrar = tcp_registrar(PASSWORD, Some(acceptor)).await;
        Self { ca, pin, registrar }
    }

    /// A line of this server whose SIP domain is another name.
    fn line(&self) -> SipLine {
        let mut line = line_for(&self.registrar, Transport::Tls, PASSWORD);
        line.domain = String::from("pbx.test");
        line.sip_server = String::new();
        line
    }

    fn at(&self, host: &str) -> String {
        format!("{host}:{}", self.registrar.addr.port())
    }
}

/// How the first attempt to register comes out.
async fn outcome(server: &Server, line: &SipLine, pins: Vec<String>) -> RegistrationState {
    let (mut engine, mut events) = client_with_pins(&server.ca.pem, pins);
    engine.register(line).expect("queued");
    let state = wait_for(&mut events, |s| *s != RegistrationState::Registering).await;
    engine.shutdown().await;
    state
}

#[tokio::test]
async fn the_certificate_is_for_the_server_the_line_names() {
    let server = Server::start().await;
    let mut by_proxy = server.line();
    by_proxy.outbound_proxy = server.at(NAME);
    let mut by_server = server.line();
    by_server.sip_server = String::from(NAME);
    let mut by_domain = server.line();
    by_domain.domain = String::from(NAME);
    for (how, line) in [
        ("proxy", by_proxy),
        ("server", by_server),
        ("domain", by_domain),
    ] {
        for pins in [vec![], vec![server.pin.clone()]] {
            let pinned = !pins.is_empty();
            let state = outcome(&server, &line, pins).await;
            assert_eq!(
                state,
                RegistrationState::Registered,
                "{how}, pinned: {pinned}"
            );
        }
    }
}

#[tokio::test]
async fn a_certificate_for_another_name_is_refused() {
    let server = Server::start().await;
    let mut by_address = server.line();
    by_address.outbound_proxy = server.at("127.0.0.1");
    // The domain has the right name, but another server was asked for.
    let mut by_domain_only = by_address.clone();
    by_domain_only.domain = String::from(NAME);
    for line in [by_address, by_domain_only] {
        for pins in [vec![], vec![server.pin.clone()]] {
            let state = outcome(&server, &line, pins).await;
            assert!(is_failed(&state), "{state:?}");
        }
    }
    assert_eq!(server.registrar.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_line_at_its_backup_server_also_calls_through_it() {
    let server = Server::start().await;
    let unused = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead = unused.local_addr().expect("addr").port();
    drop(unused);
    let mut line = server.line();
    line.sip_server = String::from("127.0.0.1");
    line.port = std::num::NonZeroU16::new(dead);
    line.backup_server = String::from(NAME);
    line.backup_port = std::num::NonZeroU16::new(server.registrar.addr.port());
    let (mut engine, mut events) = client(&server.ca.pem);
    engine.register(&line).expect("queued");
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;

    engine.dial(&line, "200", audio()).expect("queued");
    let invited = async {
        let is_invite = |r: &String| r.starts_with("INVITE");
        while !server.registrar.requests().iter().any(is_invite) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, invited)
        .await
        .expect("the INVITE reaches the backup server");
}

#[tokio::test]
async fn lines_of_one_server_that_start_together_share_a_connection() {
    let server = Server::start().await;
    let mut first = server.line();
    first.domain = String::from(NAME);
    let mut second = first.clone();
    second.id = crate::LineId::from_u128(77);
    let (mut engine, mut events) = client(&server.ca.pem);
    engine.register(&first).expect("queued");
    engine.register(&second).expect("queued");
    let mut registered = HashSet::new();
    let both = async {
        while registered.len() < 2 {
            if let Some(SipEvent::Registration {
                line_id,
                state: RegistrationState::Registered,
            }) = events.recv().await
            {
                registered.insert(line_id);
            }
        }
    };
    tokio::time::timeout(WAIT, both)
        .await
        .expect("both register");
    let requests = server.registrar.requests();
    let vias = requests.iter().filter_map(|r| header(r, "Via"));
    let ours: HashSet<&str> = vias.filter_map(|via| via.split(';').next()).collect();
    assert_eq!(ours.len(), 1, "{ours:?}");
}
