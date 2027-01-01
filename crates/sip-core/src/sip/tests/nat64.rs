//! A phone in a network with IPv6 only and a server that knows only IPv4: whatever passes between them
//! is translated on the way. Here the server is on `::1`, which stands for its address `0.0.0.1`: the
//! prefix of this network is `::/96`.

use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedReceiver;

use super::call::state::{dial_answered, reinvites};
use super::call::statistics::report;
use super::fakes::uas::{
    Answer, Uas, V4, V6, audio, line_for, next_call, registered, registered_as,
};
use super::{Commands, SipClient, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS, WAIT, test_config};
use crate::config::simulated_network::{Kind, SimulatedNetwork};
use crate::media::nat::stun;
use crate::media::rtp::socket::hear;
use crate::{
    CallEvent, EngineConfig, KeyExchange, NetworkBackend, OutsideAddress, SeenBy, SipCommand,
    SipEvent, SrtpMode,
};

/// The server as it knows itself.
const SERVER: Ipv4Addr = Ipv4Addr::new(0, 0, 0, 1);
/// Our side of the NAT64, as the server sees it.
const SEEN: &str = "198.51.100.7";

async fn ipv4_server(answer: Answer) -> Uas {
    let uas = Uas::start_as(SERVER, answer).await;
    uas.sees_engine_at(SEEN);
    uas
}

fn client() -> (SipClient, UnboundedReceiver<SipEvent>) {
    let network = Kind::Nat64("::192.0.0.170".parse().expect("an address"));
    let config = test_config("", TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS);
    SipClient::start(EngineConfig {
        network: NetworkBackend::Simulated(SimulatedNetwork::new(network)),
        ..config
    })
    .expect("engine starts")
}

/// An SDP that a server without IPv6 can read, with our address outside.
fn assert_in_ipv4(message: &str) {
    assert!(
        message.contains(&format!("c=IN IP4 {SEEN}\r\n")),
        "{message}"
    );
    // Not only "IP6", which a random key may contain.
    assert!(!message.contains("IN IP6 "), "{message}");
}

/// The audio goes both ways.
pub(super) async fn assert_heard(
    uas: &Uas,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) {
    uas.media_packet().await;
    let to = report(engine, events).await.local_media;
    let mut packet = vec![0xd5; 172];
    packet[..12].copy_from_slice(&[0x80, 8, 0, 1, 0, 0, 0, 160, 1, 2, 3, 4]);
    let far_end = uas.rtp_socket();
    far_end.send_to(&packet, to).await.expect("sent");
    let heard = async { while report(engine, events).await.media.received.packets == 0 {} };
    let heard = tokio::time::timeout(WAIT, heard).await;
    heard.expect("the audio of the far end");
}

#[tokio::test]
async fn a_call_to_an_ipv4_server_is_heard_and_stays_so_after_a_hold() {
    let uas = ipv4_server(Answer::Accept).await;
    let (mut engine, mut events) = client();
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    assert_in_ipv4(&uas.requests("INVITE").pop().expect("an INVITE"));
    assert_heard(&uas, &mut engine, &mut events).await;

    let told = report(&mut engine, &mut events).await;
    let remote = told.media.path.remote;
    assert_eq!(remote, SocketAddr::new(V6, uas.rtp_port()));
    let outside = OutsideAddress {
        ip: SEEN.parse().expect("an address"),
        port: None,
        seen_by: SeenBy::Sip,
    };
    assert_eq!(told.outside, Some(outside), "the port is only a guess");

    for held in [true, false] {
        let hold = SipCommand::SetHold { call_id: id, held };
        engine.send(hold).expect("queued");
        let count = if held { 1 } else { 2 };
        uas.until("a re-INVITE", |u| reinvites(u).len() == count)
            .await;
        assert_in_ipv4(&reinvites(&uas)[count - 1]);
    }
    let told = report(&mut engine, &mut events).await;
    assert_eq!(told.media.path.remote, remote);
    uas.media_packet().await;

    // The server names itself by its IPv4 address, and is reached all the same.
    let contact = format!("sip:200@{SERVER}:{}", uas.addr.port());
    let first = uas.requests("INVITE").remove(0);
    assert!(!first.contains(&contact), "{first}");
    uas.until("an ACK to every INVITE", |u| u.requests("ACK").len() >= 3)
        .await;
    engine.hangup(id).expect("queued");
    uas.until("a BYE", |u| !u.requests("BYE").is_empty()).await;
    for method in ["ACK", "BYE"] {
        let request = uas.requests(method).pop().expect("a request");
        assert!(
            request.contains(&format!("{method} {contact} ")),
            "{request}"
        );
    }
}

#[tokio::test]
async fn a_call_from_an_ipv4_server_is_heard() {
    let uas = ipv4_server(Answer::Accept).await;
    let (mut engine, mut events) = client();
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("translated").await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    assert_in_ipv4(&ok);
    uas.acknowledge(&invite, &ok, 1, "").await;
    assert_heard(&uas, &mut engine, &mut events).await;
}

#[tokio::test]
async fn early_media_and_encrypted_audio_reach_an_ipv4_server() {
    for answer in [Answer::AcceptAfterEarlyMedia, Answer::AcceptEncrypted] {
        let uas = ipv4_server(answer).await;
        let (mut engine, mut events) = client();
        let mut line = line_for(&uas);
        line.srtp = SrtpMode::Optional;
        registered_as(&line, &mut engine, &mut events).await;
        let id = engine.dial(&line, "200", audio()).expect("queued");
        while next_call(&mut events).await != (id, CallEvent::Answered) {}
        if answer == Answer::AcceptEncrypted {
            let encrypted = CallEvent::Encrypted(KeyExchange::Sdes);
            assert_eq!(next_call(&mut events).await, (id, encrypted));
        }
        uas.media_datagram().await;
        assert_in_ipv4(&uas.requests("INVITE").pop().expect("an INVITE"));
    }
}

/// A STUN server is asked through the NAT64 too, and tells the port that the SIP server cannot see.
#[tokio::test]
async fn a_stun_server_tells_the_whole_address_behind_the_nat64() {
    let outside: SocketAddr = "198.51.100.8:41000".parse().expect("an address");
    let server = UdpSocket::bind((V6, 0)).await.expect("bind");
    let at = server.local_addr().expect("addr").to_string();
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((len, from)) = hear(&server, &mut buf).await {
            let answer = stun::answer(&buf[..len], outside).expect("a question");
            server.send_to(&answer, from).await.expect("sent");
        }
    });
    let uas = ipv4_server(Answer::Accept).await;
    let (mut engine, mut events) = client();
    let mut line = line_for(&uas);
    line.stun_enabled = true;
    line.stun_server = at;
    registered_as(&line, &mut engine, &mut events).await;
    engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    let told = report(&mut engine, &mut events).await;
    assert_eq!(told.announced_local, outside);
    assert_eq!(told.outside.expect("told").seen_by, SeenBy::Stun);
    uas.media_packet().await;
}

/// A server that is reached over IPv6 and has its audio on IPv4, for a device that has both.
#[tokio::test]
async fn a_device_with_both_reaches_audio_on_ipv4_from_a_call_over_ipv6() {
    let uas = Uas::start_with_audio(V6, (V4, V4), Answer::Accept).await;
    let (mut engine, mut events) = super::client("");
    registered(&uas, &mut engine, &mut events).await;
    dial_answered(&uas, &mut engine, &mut events).await;
    uas.media_packet().await;
}
