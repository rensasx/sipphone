//! INVITEs that do not fit into a UDP packet: over UDP, or over TCP when `long_invite_over_tcp` is on
//! (RFC 3261 section 18.1.1).

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};

use super::state::reinvites;
use super::*;
use crate::sip::tests::fakes::uas::registered_as;
use crate::{SrtpMode, Transport};

/// A fake far end whose port nobody else has for TCP, and the socket that keeps it so. No
/// connection is taken before `take_tcp`.
async fn uas_and_tcp_port(answer: Answer) -> (Uas, TcpSocket) {
    loop {
        let uas = Uas::start(answer).await;
        let socket = TcpSocket::new_v4().expect("a socket");
        if socket.bind(uas.addr).is_ok() {
            return (uas, socket);
        }
    }
}

/// From now on the far end takes TCP too: every message goes on to its UDP port, and back.
fn take_tcp(uas: &Uas, port: TcpSocket) {
    let listener = port.listen(8).expect("listen");
    let to = uas.addr;
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(relay(stream, to));
        }
    });
}

async fn uas_with_tcp(answer: Answer) -> Uas {
    let (uas, port) = uas_and_tcp_port(answer).await;
    take_tcp(&uas, port);
    uas
}

/// The length of the first complete message.
fn message_length(heard: &[u8]) -> Option<usize> {
    let head = heard.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let text = String::from_utf8_lossy(&heard[..head]);
    let body: usize = header(&text, "Content-Length")?.parse().ok()?;
    (heard.len() >= head + body).then_some(head + body)
}

async fn relay(stream: TcpStream, to: SocketAddr) {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("bind"));
    socket.connect(to).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let back = Arc::clone(&socket);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        while let Ok(len) = back.recv(&mut buf).await {
            if writer.write_all(&buf[..len]).await.is_err() {
                return;
            }
        }
    });
    let (mut heard, mut buf) = (Vec::new(), vec![0u8; 8192]);
    while let Ok(len) = reader.read(&mut buf).await
        && len > 0
    {
        heard.extend_from_slice(&buf[..len]);
        while let Some(length) = message_length(&heard) {
            let message: Vec<u8> = heard.drain(..length).collect();
            socket.send(&message).await.expect("send");
        }
    }
}

fn is_over(message: &str, transport: &str) -> bool {
    header(message, "Via").is_some_and(|via| via.starts_with(&format!("SIP/2.0/{transport}")))
}

/// A number so long that the INVITE to it is too long for UDP.
fn long_number() -> String {
    "2".repeat(700)
}

fn cseq(request: &str) -> u32 {
    let value = header(request, "CSeq").expect("CSeq");
    let number = value.split(' ').next().expect("a number");
    number.parse().expect("a number")
}

type Running = (SipClient, UnboundedReceiver<SipEvent>);

/// A line that sends a long INVITE over TCP.
fn line_over_tcp(uas: &Uas) -> SipLine {
    let mut line = line_for(uas);
    line.long_invite_over_tcp = true;
    line
}

async fn call(uas: &Uas, (mut engine, mut events): Running, mut line: SipLine, target: &str) {
    // Without the keys the offer is short.
    line.srtp = SrtpMode::Disabled;
    let id = engine.dial(&line, target, audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    uas.media_packet().await;
    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

#[tokio::test]
async fn a_long_invite_and_the_rest_of_its_call_go_over_tcp() {
    let uas = uas_with_tcp(Answer::Accept).await;
    call(&uas, client(""), line_over_tcp(&uas), &long_number()).await;
    for method in ["INVITE", "ACK", "BYE"] {
        for request in uas.requests(method) {
            assert!(is_over(&request, "TCP"), "{request}");
        }
    }
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    let contact = header(&invite, "Contact").expect("Contact");
    assert!(
        !contact.to_ascii_lowercase().contains("transport=tcp"),
        "we are called over UDP: {contact}"
    );
}

/// The TCP connection beside a UDP line belongs to the old network too. The call goes on by the
/// `Contact` of the far end, which names no transport here and so means UDP.
#[tokio::test]
async fn the_tcp_connection_of_a_udp_line_is_not_used_after_a_move() {
    let uas = uas_with_tcp(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_over_tcp(&uas);
    line.srtp = SrtpMode::Disabled;
    registered_as(&line, &mut engine, &mut events).await;
    let target = long_number();
    let id = engine.dial(&line, &target, audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    uas.media_packet().await;
    let registers = uas.requests("REGISTER").len();
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("a new REGISTER", |u| {
        u.requests("REGISTER").len() > registers
    })
    .await;
    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    let sent_by = |method: &str| {
        let request = uas.requests(method).remove(0);
        let via = header(&request, "Via").expect("Via");
        via.split(';').next().expect("a sender").to_owned()
    };
    let (invite, bye) = (sent_by("INVITE"), sent_by("BYE"));
    assert!(invite.starts_with("SIP/2.0/TCP 127.0.0.1:"), "{invite}");
    assert_ne!(bye, invite, "the BYE does not go over the old connection");
}

#[tokio::test]
async fn a_short_invite_stays_on_udp() {
    let uas = uas_with_tcp(Answer::Accept).await;
    call(&uas, client(""), line_over_tcp(&uas), "200").await;
    assert!(uas.requests("INVITE").iter().all(|r| is_over(r, "UDP")));
}

#[tokio::test]
async fn a_server_without_tcp_gets_the_long_invite_over_udp() {
    let uas = Uas::start(Answer::Accept).await;
    call(&uas, client(""), line_over_tcp(&uas), &long_number()).await;
    assert!(uas.requests("INVITE").iter().all(|r| is_over(r, "UDP")));
}

/// Asterisk ties a line to one transport: a call it took over TCP never hears that the far end hung up.
/// The line beside it holds a TCP connection to the same server.
#[tokio::test]
async fn a_long_invite_stays_on_udp_unless_tcp_is_wanted() {
    let uas = uas_with_tcp(Answer::Accept).await;
    let (mut engine, events) = client("");
    let mut beside = line_for(&uas);
    beside.id = uuid::Uuid::from_u128(LINE_ID.as_u128() + 1);
    beside.transport = Transport::Tcp;
    engine.register(&beside).expect("queued");
    uas.until("the line over TCP", |u| {
        u.requests("REGISTER").iter().any(|r| is_over(r, "TCP"))
    })
    .await;
    call(&uas, (engine, events), line_for(&uas), &long_number()).await;
    for method in ["INVITE", "ACK", "BYE"] {
        for request in uas.requests(method) {
            assert!(is_over(&request, "UDP"), "{request}");
        }
    }
}

/// A call that began over UDP: only the long INVITE changes over.
#[tokio::test]
async fn a_long_invite_inside_a_call_changes_over_to_tcp() {
    let (uas, port) = uas_and_tcp_port(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line_over_tcp(&uas), &mut engine, &mut events).await;
    let invite = uas.invite_engine(&"c".repeat(900)).await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    uas.acknowledge(&invite, &ok, 1, "").await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));

    take_tcp(&uas, port);
    let hold = |held| SipCommand::SetHold { call_id: id, held };
    engine.send(hold(true)).expect("queued");
    uas.until("the hold", |u| !reinvites(u).is_empty()).await;
    let offer = reinvites(&uas).pop().expect("the hold");
    assert!(is_over(&offer, "TCP"), "{offer}");
    assert!(offer.contains("a=sendonly"));
    uas.until("its ACK", |u| !u.requests("ACK").is_empty())
        .await;

    engine.send(hold(false)).expect("queued");
    uas.until("the resume", |u| reinvites(u).len() > 1).await;
    let resume = reinvites(&uas).pop().expect("the resume");
    assert_eq!(cseq(&resume), cseq(&offer) + 1, "no number is left out");
    uas.until("its ACK", |u| u.requests("ACK").len() > 1).await;

    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

/// A call placed over TCP whose far end hangs up: over the same connection, or over UDP as the
/// Contact of the INVITE asks.
async fn far_end_hangs_up(over_udp: bool) {
    let uas = uas_with_tcp(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line_over_tcp(&uas), &mut engine, &mut events).await;
    let udp = *uas.engine.lock().expect("engine");
    let id = engine
        .dial(&line_over_tcp(&uas), &long_number(), audio())
        .expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert!(is_over(&invite, "TCP"), "{invite}");
    uas.until("the ACK", |u| !u.requests("ACK").is_empty())
        .await;
    if over_udp {
        *uas.engine.lock().expect("engine") = udp;
    }
    let to_tagged = invite.replacen(
        &format!("To: {}", header(&invite, "To").expect("To")),
        &format!("To: {};tag=uas1", header(&invite, "To").expect("To")),
        1,
    );
    uas.send_in_dialog("BYE", &to_tagged, true).await;
    let ended = next_call(&mut events).await;
    assert_eq!(ended, (id, CallEvent::Ended(CallEnd::RemoteHangup)));
}

#[tokio::test]
async fn the_far_end_hangs_up_over_tcp() {
    far_end_hangs_up(false).await;
}

#[tokio::test]
async fn the_far_end_hangs_up_over_udp() {
    far_end_hangs_up(true).await;
}
