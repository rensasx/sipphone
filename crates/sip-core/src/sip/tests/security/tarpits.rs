//! A server that takes a connection and then says nothing.

use std::net::SocketAddr;

use tokio::io::AsyncReadExt as _;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

use super::super::registration::{client_with_pins, line_for, udp_registrar};
use super::super::*;
use crate::{LineId, Transport};

/// Takes every connection, does the TLS handshake if it has a certificate, and is silent.
async fn tarpit(at: &str, acceptor: Option<TlsAcceptor>) -> SocketAddr {
    async fn listen(mut stream: impl tokio::io::AsyncRead + Unpin) {
        let mut buf = [0; 4096];
        while stream.read(&mut buf).await.is_ok_and(|len| len > 0) {}
    }
    async fn hold(stream: TcpStream, acceptor: Option<TlsAcceptor>) {
        match acceptor {
            None => listen(stream).await,
            Some(acceptor) => {
                if let Ok(stream) = acceptor.accept(stream).await {
                    listen(stream).await;
                }
            }
        }
    }
    let listener = TcpListener::bind(at).await.expect("bind");
    let addr = listener.local_addr().expect("address");
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(hold(stream, acceptor.clone()));
        }
    });
    addr
}

fn line_at(server: SocketAddr, transport: Transport) -> SipLine {
    let mut line = plain_line();
    line.domain = match server.ip() {
        std::net::IpAddr::V4(ip) => ip.to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
    };
    line.sip_server = line.domain.clone();
    line.port = std::num::NonZeroU16::new(server.port());
    line.transport = transport;
    line.username = String::from("alice");
    line
}

/// The connection is held while it is opened, so that lines of one server share it. A silent server
/// must neither keep its lines waiting for ever nor the lines of the others at all.
#[tokio::test]
async fn a_server_that_never_finishes_a_handshake_holds_nobody_up() {
    let ca = test_ca();
    let silent_after_tls = Some(tls_acceptor(&ca));
    let (tls, tls_ipv6) = tokio::join!(tarpit("127.0.0.1:0", None), tarpit("[::1]:0", None));
    let (tcp, wss) = tokio::join!(
        tarpit("127.0.0.1:0", None),
        tarpit("127.0.0.1:0", silent_after_tls)
    );
    let (engine, mut events) = client_with_pins(&ca.pem, vec![]);
    let hostile = [
        line_at(tls, Transport::Tls),
        line_at(tls, Transport::Tls),
        line_at(tls_ipv6, Transport::Tls),
        line_at(tcp, Transport::Tcp),
        line_at(wss, Transport::Wss),
    ];
    let mut waiting = std::collections::HashSet::new();
    for (at, mut line) in hostile.into_iter().enumerate() {
        line.id = LineId::from_u128(100 + at as u128);
        waiting.insert(line.id);
        engine.send(SipCommand::Register { line }).expect("queued");
    }
    let good = udp_registrar(PASSWORD).await;
    let line = line_for(&good, Transport::Udp, PASSWORD);
    let good_id = line.id;
    engine.send(SipCommand::Register { line }).expect("queued");
    let mut good_is_first = None;
    let all_told = async {
        while !waiting.is_empty() {
            let SipEvent::Registration { line_id, state } = events.recv().await.expect("open")
            else {
                continue;
            };
            match state {
                RegistrationState::Registered => {
                    assert_eq!(line_id, good_id);
                    good_is_first = Some(waiting.len());
                }
                RegistrationState::Failed { .. } => {
                    waiting.remove(&line_id);
                }
                _ => {}
            }
        }
    };
    tokio::time::timeout(2 * WAIT, all_told)
        .await
        .expect("every line is told");
    assert_eq!(good_is_first, Some(5), "it did not wait for the others");
}
