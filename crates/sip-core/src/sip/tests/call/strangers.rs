//! What somebody who is not the PBX can get from the engine: no digest of the password, no open
//! microphone, no call to another place.

use crate::media::rtp::socket::hear;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;

use super::*;

/// Long enough for an answer that must not come.
const SILENCE: Duration = Duration::from_millis(700);

async fn heard(socket: &UdpSocket, wait: Duration) -> Option<(String, SocketAddr)> {
    let mut buf = [0u8; 4096];
    let (n, from) = tokio::time::timeout(wait, hear(socket, &mut buf))
        .await
        .ok()?
        .expect("recv");
    Some((String::from_utf8_lossy(&buf[..n]).into_owned(), from))
}

async fn socket() -> (UdpSocket, SocketAddr) {
    socket_on(V4).await
}

async fn socket_on(ip: IpAddr) -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind((ip, 0)).await.expect("bind");
    let addr = socket.local_addr().expect("addr");
    (socket, addr)
}

/// Whether hanging up a call from `contact_host` gives away a digest to whoever asks with `realm`.
async fn bye_gives_digest(realm: &str, second_via: &str) -> bool {
    bye_of_a_line_gives_digest(V4, (realm, second_via), true).await
}

/// The same; the line may be switched off while the call runs.
async fn bye_of_a_line_gives_digest(
    ip: IpAddr,
    (realm, second_via): (&str, &str),
    stays_on: bool,
) -> bool {
    let uas = Uas::start_on(ip, Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let target = uas.engine.lock().expect("engine").expect("address");
    let (caller, at) = socket_on(ip).await;
    let (rtp, _rtcp) = media_ports().await;
    let port = rtp.local_addr().expect("addr").port();
    let sdp = answer_sdp_at(SocketAddr::new(ip, port));
    let invite = format!(
        "INVITE sip:alice@{target} SIP/2.0\r\nVia: SIP/2.0/UDP {at};branch=z9hG4bKs\r\n{second_via}From: <sip:boss@x>;tag=ev\r\nTo: <sip:alice@x>\r\nCall-ID: stranger\r\nCSeq: 1 INVITE\r\nContact: <sip:evil@{at}>\r\nMax-Forwards: 70\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}",
        sdp.len()
    );
    caller
        .send_to(invite.as_bytes(), target)
        .await
        .expect("send");
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    if !stays_on {
        engine.unregister(LINE_ID).expect("queued");
        let off = SipEvent::Registration {
            line_id: LINE_ID,
            state: crate::RegistrationState::Unregistered,
        };
        while events.recv().await.expect("events open") != off {}
    }
    engine.hangup(id).expect("queued");
    let bye = loop {
        let (message, _) = heard(&caller, Duration::from_secs(5)).await.expect("BYE");
        if message.starts_with("BYE") {
            break message;
        }
    };
    let ask =
        format!("Proxy-Authenticate: Digest realm=\"{realm}\", nonce=\"abc\", algorithm=MD5\r\n");
    let challenge = respond(&bye, 407, "Proxy Authentication Required", None, &ask, "");
    caller
        .send_to(challenge.as_bytes(), target)
        .await
        .expect("send");
    while let Some((message, _)) = heard(&caller, SILENCE).await {
        if message.contains("Authorization:") {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn hanging_up_gives_no_digest_to_a_foreign_realm() {
    assert!(!bye_gives_digest("attacker", "").await);
    let over_ipv6 = |realm| bye_of_a_line_gives_digest(V6, (realm, ""), true);
    assert!(!over_ipv6("attacker").await);
    assert!(over_ipv6(REALM).await, "the PBX itself");
}

#[tokio::test]
async fn a_caller_behind_a_proxy_gets_no_digest_even_with_our_realm() {
    let via = "Via: SIP/2.0/UDP 198.51.100.9;branch=z9hG4bKproxied\r\n";
    assert!(!bye_gives_digest(REALM, via).await);
}

/// All of loopback is the PBX here, so this is a PBX that wants the password at a BYE.
#[tokio::test]
async fn the_pbx_itself_still_gets_the_digest_inside_an_incoming_call() {
    assert!(bye_gives_digest(REALM, "").await);
}

/// Without the password the call would stay up on the server.
#[tokio::test]
async fn a_call_of_a_line_switched_off_still_says_goodbye_to_a_pbx_that_wants_the_password() {
    assert!(bye_of_a_line_gives_digest(V4, (REALM, ""), false).await);
    assert!(!bye_of_a_line_gives_digest(V4, ("attacker", ""), false).await);
}

#[tokio::test]
async fn only_a_call_to_the_registered_contact_is_answered_automatically() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    engine
        .send(SipCommand::SetAutoAnswer {
            audio: Some(audio()),
        })
        .expect("queued");
    let user = uas.contact_user();
    assert_ne!(user, "alice", "nobody can guess it");

    let forged = uas.invite_engine_as("alice", "forged").await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    let quiet = tokio::time::timeout(SILENCE, next_call(&mut events)).await;
    assert!(quiet.is_err(), "it only rings: {quiet:?}");
    uas.cancel(&forged, "").await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::Missed))
    );

    uas.invite_engine_as(&user, "real").await;
    let (id, _) = next_call(&mut events).await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
}

/// Answers the first INVITE with a 302 to `contact`, and returns what the engine reported and all
/// the INVITEs.
async fn redirected(contact: &str) -> (Vec<CallEvent>, Vec<String>) {
    let (pbx, at) = socket().await;
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.port = std::num::NonZeroU16::new(at.port());
    let (mut engine, mut events) = client("");
    engine.dial(&line, "200", audio()).expect("queued");
    let mut invites = Vec::new();
    while let Some((message, from)) = heard(&pbx, SILENCE).await {
        if !message.starts_with("INVITE") {
            continue;
        }
        let answer = if invites.is_empty() {
            let contact = format!("Contact: <{contact}>\r\n");
            respond(&message, 302, "Moved Temporarily", Some("t1"), &contact, "")
        } else {
            respond(&message, 486, "Busy Here", Some("t2"), "", "")
        };
        invites.push(message);
        pbx.send_to(answer.as_bytes(), from).await.expect("send");
    }
    let mut told = Vec::new();
    loop {
        let (_, event) = next_call(&mut events).await;
        let over = matches!(event, CallEvent::Ended(_));
        told.push(event);
        if over {
            return (told, invites);
        }
    }
}

#[tokio::test]
async fn a_redirect_inside_the_pbx_shows_the_number_that_is_called() {
    let (told, invites) = redirected("sip:300@127.0.0.1?Subject=x").await;
    assert_eq!(
        told,
        [
            CallEvent::Identity {
                number: String::from("300"),
                name: None
            },
            CallEvent::Ended(CallEnd::Busy)
        ]
    );
    assert_eq!(invites.len(), 2);
    assert!(invites[1].starts_with("INVITE sip:300@127.0.0.1"));
    assert_eq!(header(&invites[1], "Subject"), None);
}

#[tokio::test]
async fn a_redirect_to_another_server_ends_the_call() {
    let (told, invites) = redirected("sip:+3709000000@198.51.100.9").await;
    assert_eq!(invites.len(), 1);
    let [CallEvent::Ended(CallEnd::Failed(why))] = &told[..] else {
        panic!("{told:?}");
    };
    assert!(why.contains("198.51.100.9"), "{why}");
}

/// Once the line is gone nobody at its address is known any more.
#[tokio::test]
async fn a_stranger_on_the_udp_port_gets_no_answer_at_all() {
    tokio::join!(gets_no_answer(V4), gets_no_answer(V6));
}

async fn gets_no_answer(ip: IpAddr) {
    let uas = Uas::start_on(ip, Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let target = uas.engine.lock().expect("engine").expect("address");
    let (stranger, at) = socket_on(ip).await;
    let send = |method: &str, id: &str| {
        let message = format!(
            "{method} sip:x@{target} SIP/2.0\r\nVia: SIP/2.0/UDP {at};branch=z9hG4bK{id}\r\nFrom: <sip:a@x>;tag=1\r\nTo: <sip:b@x>;tag=2\r\nCall-ID: {id}\r\nCSeq: 1 {method}\r\nEvent: foo\r\nContent-Length: 0\r\n\r\n"
        );
        message.into_bytes()
    };
    stranger
        .send_to(&send("NOTIFY", "n1"), target)
        .await
        .expect("send");
    let answer = heard(&stranger, Duration::from_secs(5)).await;
    assert!(answer.is_some(), "the address of a PBX is answered");

    engine
        .send(SipCommand::Unregister { line_id: LINE_ID })
        .expect("queued");
    uas.until("the unregistration", |u| {
        let last = u.requests("REGISTER").pop();
        last.is_some_and(|r| header(&r, "Expires") == Some("0"))
    })
    .await;
    tokio::time::sleep(SILENCE).await;
    for (method, id) in [("NOTIFY", "n2"), ("CANCEL", "n3"), ("OPTIONS", "n4")] {
        stranger
            .send_to(&send(method, id), target)
            .await
            .expect("send");
        let answer = heard(&stranger, SILENCE).await;
        assert_eq!(answer, None, "{method}");
    }
}
