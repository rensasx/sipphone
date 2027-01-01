//! Digest answers with the SHA hashes (RFC 7616, RFC 8760).

use crate::media::rtp::socket::hear;
use std::num::NonZeroU16;

use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;

use super::fakes::uas::respond;
use super::*;

fn sha256_hex(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_right(authorization: &str) -> bool {
    let uri = quoted_param(authorization, "uri").unwrap_or_default();
    let ha1 = sha256_hex(&format!("{AUTH_ID}:{REALM}:{PASSWORD}"));
    let ha2 = sha256_hex(&format!("REGISTER:{uri}"));
    let expected = sha256_hex(&format!("{ha1}:{NONCE}:{ha2}"));
    quoted_param(authorization, "response").as_deref() == Some(expected.as_str())
        && authorization.contains("algorithm=SHA-256")
}

/// A strict registrar that offers these hashes and takes only a SHA-256 answer with its right name.
async fn registrar(hashes: &'static [&'static str]) -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let addr = socket.local_addr().expect("addr");
    tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        while let Ok((len, from)) = hear(&socket, &mut buf).await {
            let request = String::from_utf8_lossy(&buf[..len]).into_owned();
            let answer = match header(&request, "Authorization") {
                None => {
                    let challenges: String = hashes
                        .iter()
                        .map(|hash| {
                            format!(
                                "WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{NONCE}\", algorithm={hash}\r\n"
                            )
                        })
                        .collect();
                    respond(&request, 401, "Unauthorized", Some("srv"), &challenges, "")
                }
                Some(given) if is_right(given) => {
                    let contact = header(&request, "Contact").expect("Contact");
                    let extra = format!("Contact: {contact};expires=120\r\n");
                    respond(&request, 200, "OK", Some("srv"), &extra, "")
                }
                Some(_) => respond(&request, 400, "Bad Request", Some("srv"), "", ""),
            };
            socket.send_to(answer.as_bytes(), from).await.expect("send");
        }
    });
    addr
}

async fn register(hashes: &'static [&'static str]) -> RegistrationState {
    let addr = registrar(hashes).await;
    let mut line = plain_line();
    line.domain = addr.ip().to_string();
    line.sip_server = line.domain.clone();
    line.port = NonZeroU16::new(addr.port());
    line.transport = Transport::Udp;
    line.username = String::from("alice");
    line.auth_id = String::from(AUTH_ID);
    line.password = String::from(PASSWORD);
    line.has_password = true;
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    let is_over =
        |state: &RegistrationState| *state == RegistrationState::Registered || is_failed(state);
    wait_for(&mut events, is_over).await
}

#[tokio::test]
async fn a_sha_256_challenge_is_answered_under_its_own_name() {
    assert_eq!(register(&["SHA-256"]).await, RegistrationState::Registered);
}

/// RFC 8760 section 2.4: the topmost challenge that we know.
#[tokio::test]
async fn an_unknown_hash_on_top_does_not_stop_the_registration() {
    let hashes = &["SHA-512-256", "SHA-256", "MD5"];
    assert_eq!(register(hashes).await, RegistrationState::Registered);
}
