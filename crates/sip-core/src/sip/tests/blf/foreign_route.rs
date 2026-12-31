//! A route set comes from the network: the host it names gets no digest of the password.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::Transport;
use crate::sip::tests::{REALM, plain_line};

/// Long enough for a request that must not come.
const SILENCE: Duration = Duration::from_millis(700);

/// Takes SUBSCRIBEs over TCP and answers each with this status line and these headers.
async fn server(at: &str, status: &'static str, headers: String) -> (SocketAddr, Requests) {
    let listener = TcpListener::bind(at).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let requests = Requests::default();
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (seen, headers) = (Arc::clone(&seen), headers.clone());
            tokio::spawn(async move {
                let (mut heard, mut buf) = (String::new(), vec![0u8; 8192]);
                while let Ok(len) = stream.read(&mut buf).await
                    && len > 0
                {
                    heard.push_str(&String::from_utf8_lossy(&buf[..len]));
                    while let Some(end) = heard.find("\r\n\r\n") {
                        let message: String = heard.drain(..end + 4).collect();
                        let of = |name| header(&message, name).unwrap_or_default().to_owned();
                        let to = of("To");
                        let tag = if to.contains("tag=") { "" } else { ";tag=pbx" };
                        let answer = format!(
                            "SIP/2.0 {status}\r\nVia: {}\r\nFrom: {}\r\nTo: {to}{tag}\r\nCall-ID: {}\r\nCSeq: {}\r\n{headers}Content-Length: 0\r\n\r\n",
                            of("Via"),
                            of("From"),
                            of("Call-ID"),
                            of("CSeq"),
                        );
                        seen.lock().expect("requests").push(message);
                        stream.write_all(answer.as_bytes()).await.expect("write");
                    }
                }
            });
        }
    });
    (addr, requests)
}

type Requests = Arc<Mutex<Vec<String>>>;

#[tokio::test]
async fn a_route_to_a_foreign_host_gets_no_digest() {
    let ask = format!("WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"n\", algorithm=MD5\r\n");
    let (stranger, asked) = server("[::1]:0", "401 Unauthorized", ask).await;
    let lead_away = format!(
        "Contact: <sip:pbx@{stranger}>\r\nRecord-Route: <sip:{stranger};lr>\r\nExpires: 3600\r\n"
    );
    let (pbx, subscribed) = server("127.0.0.1:0", "200 OK", lead_away).await;
    let mut line = plain_line();
    line.domain = pbx.ip().to_string();
    line.sip_server = line.domain.clone();
    line.port = std::num::NonZeroU16::new(pbx.port());
    line.transport = Transport::Tcp;
    line.username = String::from("alice");
    line.password = PASSWORD.to_owned();
    line.has_password = true;

    let (mut engine, _events) = client("");
    engine
        .watch_blf(&line, &[TARGET.to_owned()])
        .expect("queued");
    until("the subscription", || {
        !subscribed.lock().expect("requests").is_empty()
    })
    .await;
    tokio::time::sleep(SILENCE).await;
    engine.watch_blf(&line, &[]).expect("queued");
    until("the unsubscribe", || {
        !asked.lock().expect("requests").is_empty()
    })
    .await;
    tokio::time::sleep(SILENCE).await;
    let asked = asked.lock().expect("requests");
    let told = asked.iter().any(|r| header(r, "Authorization").is_some());
    assert!(!told, "{asked:#?}");
}
