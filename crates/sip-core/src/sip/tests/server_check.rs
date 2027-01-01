//! A server that disappears without a word, and one that does not know OPTIONS.

use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use super::fakes::uas::{Answer, Uas, line_for, respond};
use super::{
    Commands, PASSWORD, SipClient, TEST_REQUEST_TIMEOUT, WAIT, is_failed, reply, wait_for,
};
use crate::AudioBackend;
use crate::media::rtp::socket::hear;
use crate::{EngineConfig, RegistrationState, SipEvent, TlsTrust, Transport};

const ANY_PORT: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0);

/// A registrar on `addr`; it tells `seen` the method of every request.
async fn registrar(
    addr: SocketAddr,
    knows_options: bool,
    seen: UnboundedSender<String>,
) -> (SocketAddr, JoinHandle<()>) {
    let socket = UdpSocket::bind(addr).await.expect("bind");
    let addr = socket.local_addr().expect("addr");
    let running = tokio::spawn(async move {
        let mut buffer = [0u8; 4096];
        while let Ok((n, from)) = hear(&socket, &mut buffer).await {
            let message = String::from_utf8_lossy(&buffer[..n]).into_owned();
            let Some(method) = message.split_whitespace().next() else {
                continue;
            };
            let answer = match method {
                "OPTIONS" if knows_options => Some(respond(&message, 200, "OK", None, "", "")),
                _ => reply(&message, PASSWORD),
            };
            if seen.send(method.to_owned()).is_err() {
                return;
            }
            if let Some(answer) = answer {
                socket.send_to(answer.as_bytes(), from).await.expect("sent");
            }
        }
    });
    (addr, running)
}

async fn registered_at(
    pbx: SocketAddr,
    transport: Transport,
) -> (SipClient, UnboundedReceiver<SipEvent>) {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transport = transport;
    line.port = NonZeroU16::new(pbx.port());
    let (mut engine, mut events) = SipClient::start(EngineConfig {
        server_check_interval: Duration::from_millis(200),
        request_timeout: TEST_REQUEST_TIMEOUT,
        tls_trust: TlsTrust::Pem(Vec::new()),
        audio: AudioBackend::Silent,
        ..EngineConfig::default()
    })
    .expect("engine starts");
    engine.register(&line).expect("queued");
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;
    (engine, events)
}

#[tokio::test]
async fn a_line_shows_that_its_udp_server_is_gone_and_registers_when_it_is_back() {
    let (seen, _requests) = unbounded_channel();
    let (pbx, running) = registrar(ANY_PORT, true, seen.clone()).await;
    let (_engine, mut events) = registered_at(pbx, Transport::Udp).await;

    running.abort();
    wait_for(&mut events, is_failed).await;

    let (_, _running) = registrar(pbx, true, seen).await;
    wait_for(&mut events, |s| *s == RegistrationState::Registered).await;
}

#[tokio::test]
async fn a_server_that_ignores_options_is_not_taken_for_a_dead_one() {
    let (seen, mut requests) = unbounded_channel();
    let (pbx, _running) = registrar(ANY_PORT, false, seen).await;
    let (_engine, mut events) = registered_at(pbx, Transport::Udp).await;

    // After each unanswered question the line registers, and that is answered.
    let asked_twice = async {
        for _ in 0..2 {
            while requests.recv().await.expect("the registrar runs") != "OPTIONS" {}
            while requests.recv().await.expect("the registrar runs") != "REGISTER" {}
        }
    };
    tokio::time::timeout(WAIT, asked_twice)
        .await
        .expect("asked");
    while let Ok(event) = events.try_recv() {
        if let SipEvent::Registration { state, .. } = event {
            assert_eq!(state, RegistrationState::Registered);
        }
    }
}

/// A pulled cable: the connection stays open, and nothing comes through it any more.
#[tokio::test]
async fn a_tcp_line_does_not_trust_a_connection_that_went_silent() {
    let listener = TcpListener::bind(ANY_PORT).await.expect("bind");
    let pbx = listener.local_addr().expect("addr");
    let _running = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("a connection");
        let mut buffer = [0u8; 4096];
        let mut registered = false;
        while let Ok(n @ 1..) = stream.read(&mut buffer).await {
            let message = String::from_utf8_lossy(&buffer[..n]).into_owned();
            if registered {
                continue;
            }
            if let Some(answer) = reply(&message, PASSWORD) {
                registered = answer.starts_with("SIP/2.0 200");
                stream.write_all(answer.as_bytes()).await.expect("sent");
            }
        }
    });
    let (_engine, mut events) = registered_at(pbx, Transport::Tcp).await;
    wait_for(&mut events, is_failed).await;
}
