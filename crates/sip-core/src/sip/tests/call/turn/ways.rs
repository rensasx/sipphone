//! The ways to a TURN server, and what happens to a call when the server fails.

use super::super::super::{test_ca, tls_acceptor};
use super::*;
use crate::media::nat::fake_turn::Front;
use crate::media::nat::stun;
use crate::media::rtp::socket::hear;
use crate::{OutsideAddress, SeenBy};

fn heard(datagram: &[u8]) -> Option<Packet> {
    Packet::parse(datagram).filter(|_| !is_rtcp(datagram))
}

struct Talking {
    uas: Uas,
    engine: SipClient,
    events: UnboundedReceiver<SipEvent>,
    id: u64,
    offer: AudioSdp,
}

/// An answered call to a far end with ICE; `trust_pem` is what the engine trusts.
async fn dial(turn: &RunningTurn, transport: TurnTransport, trust_pem: &str) -> Talking {
    let uas = Uas::start(Answer::AcceptIce).await;
    let (mut engine, mut events) = client(trust_pem);
    let mut line = line(&uas, turn.address);
    line.turn.transport = transport;
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    let offer = sdp_of(&uas.requests("INVITE").pop().expect("an INVITE"));
    Talking {
        uas,
        engine,
        events,
        id,
        offer,
    }
}

#[tokio::test]
async fn a_call_talks_over_tcp_and_over_tls_to_the_server() {
    let ca = test_ca();
    let tls = Front::TlsOnly(tls_acceptor(&ca));
    for (front, transport) in [
        (Front::UdpAndTcp, TurnTransport::Tcp),
        (Front::TcpOnly, TurnTransport::Auto),
        (tls.clone(), TurnTransport::Tls),
        (tls, TurnTransport::Auto),
    ] {
        let turn = RunningTurn::behind(front).await;
        let mut call = dial(&turn, transport, &ca.pem).await;
        assert_eq!(turn.connections(), 1, "{transport:?}");
        let mut far = FarEnd::new(&call.uas, &call.offer, false);
        far.hears(heard).await;
        let engine = (&mut call.engine, &mut call.events);
        assert_engine_hears(&far, engine, |packet| packet).await;
        call.engine.hangup(call.id).expect("queued");
        until_given_back(&turn).await;
    }
}

/// A certificate that nobody vouches for: the call goes on without the server.
#[tokio::test]
async fn a_server_that_cannot_prove_its_name_gets_no_password() {
    let turn = RunningTurn::behind(Front::TlsOnly(tls_acceptor(&test_ca()))).await;
    let call = dial(&turn, TurnTransport::Tls, "").await;
    assert!(call.offer.ice.expect("ICE").relayed().is_empty());
    assert_eq!(turn.get().count(ALLOCATE), 0);
}

#[tokio::test]
async fn a_server_that_restarts_costs_the_call_a_moment_and_not_its_life() {
    let turn = RunningTurn::start().await;
    let mut call = dial(&turn, TurnTransport::Tcp, "").await;
    let mut far = FarEnd::new(&call.uas, &call.offer, false);
    far.hears(heard).await;

    turn.restart();
    let told = |u: &Uas| !reinvites(u).is_empty();
    call.uas.until("a new address", told).await;
    let again = sdp_of(&reinvites(&call.uas)[0]);
    let (old, new) = (call.offer.ice.expect("ICE"), again.ice.as_ref());
    assert!(!new.expect("ICE").is_same_session(&old));
    assert_eq!(turn.get().count(ALLOCATE), 2);
    let mut far = FarEnd::new(&call.uas, &again, false);
    far.hears(heard).await;
    let engine = (&mut call.engine, &mut call.events);
    assert_engine_hears(&far, engine, |packet| packet).await;
}

/// The audio goes the direct way, so nobody has to hear of it.
#[tokio::test]
async fn a_server_that_is_lost_but_not_used_leaves_the_call_in_peace() {
    let turn = RunningTurn::start().await;
    let mut call = dial(&turn, TurnTransport::Tcp, "").await;
    let mut far = FarEnd::new(&call.uas, &call.offer, false);
    far.is_open = true;
    far.hears(heard).await;
    let told = report(&mut call.engine, &mut call.events).await;
    let IceState::Connected { ours: Some(ours) } = &told.media.path.ice else {
        panic!("{:?}", told.media.path.ice);
    };
    assert_ne!(ours.kind, "relay");

    turn.restart();
    // Longer than the engine takes to notice.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    far.hears(heard).await;
    assert!(reinvites(&call.uas).is_empty());
    assert_eq!(turn.get().count(ALLOCATE), 1);
}

#[tokio::test]
async fn a_wrong_password_is_told_and_the_call_goes_on() {
    let turn = RunningTurn::start().await;
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line(&uas, turn.address);
    line.turn.password = String::from("wrong");
    let id = engine.dial(&line, "200", audio()).expect("queued");
    let mut told = Vec::new();
    loop {
        match next_call(&mut events).await.1 {
            CallEvent::Notice(notice) => told.push(notice),
            CallEvent::Answered => break,
            _ => {}
        }
    }
    assert_eq!(told.len(), 1);
    assert!(told[0].starts_with("TURN: "), "{told:?}");
    engine.hangup(id).expect("queued");
}

/// Only the first call waits for a server that says nothing.
#[tokio::test]
async fn a_silent_server_is_not_asked_by_the_next_call() {
    let silent = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line(&uas, silent.local_addr().expect("an address"));
    let mut buf = [0u8; 2048];
    let mut asked = Vec::new();
    for _ in 0..2 {
        let id = engine.dial(&line, "200", audio()).expect("queued");
        while next_call(&mut events).await != (id, CallEvent::Answered) {}
        engine.hangup(id).expect("queued");
        while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
        let mut count = 0;
        while silent.try_recv(&mut buf).is_ok() {
            count += 1;
        }
        asked.push(count);
    }
    assert!(asked[0] > 0 && asked[1] == 0, "{asked:?}");
}

/// Answers a STUN question; counts them.
async fn answer_stun(server: UdpSocket, outside: SocketAddr, count: &std::sync::Mutex<usize>) {
    let mut buf = [0u8; 512];
    loop {
        let (len, from) = hear(&server, &mut buf).await.expect("a question");
        // A TURN server answers this one as well; it is not asked for an address here.
        if let Some(answer) = stun::answer(&buf[..len], outside) {
            *count.lock().expect("the count") += 1;
            server.send_to(&answer, from).await.expect("sent");
        }
    }
}

#[tokio::test]
async fn the_address_outside_that_a_turn_server_tells_bears_its_name() {
    let outside: SocketAddr = "198.51.100.7:41000".parse().expect("an address");
    let server = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line(&uas, server.local_addr().expect("an address"));
    let count = std::sync::Mutex::new(0);
    let call = async {
        let id = engine.dial(&line, "200", audio()).expect("queued");
        while next_call(&mut events).await != (id, CallEvent::Answered) {}
        report(&mut engine, &mut events).await
    };
    let told = tokio::select! {
        told = call => told,
        () = answer_stun(server, outside, &count) => unreachable!("it serves on"),
    };
    let seen = OutsideAddress {
        ip: outside.ip(),
        port: Some(outside.port()),
        seen_by: SeenBy::Turn,
    };
    assert_eq!(told.outside, Some(seen));
}

/// A NAT forgets an unused way after half a minute, and people let a phone ring for longer
/// (RFC 8445 section 5.1.1.4). We tell of an address only in the answer to a call that comes in, so
/// this is about those that go out.
#[tokio::test]
async fn the_address_outside_is_kept_while_the_other_phone_rings() {
    const LONGER_THAN_THE_INTERVAL: Duration = Duration::from_secs(17);
    let outside: SocketAddr = "198.51.100.7:41000".parse().expect("an address");
    let server = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let uas = Uas::start(Answer::RingForever).await;
    let (mut engine, _events) = client("");
    let mut line = line_for(&uas);
    line.stun_enabled = true;
    line.stun_server = server.local_addr().expect("an address").to_string();
    let count = std::sync::Mutex::new(0);
    engine.dial(&line, "200", audio()).expect("queued");
    tokio::select! {
        () = tokio::time::sleep(LONGER_THAN_THE_INTERVAL) => {}
        () = answer_stun(server, outside, &count) => {}
    }
    assert_eq!(*count.lock().expect("the count"), 2);
}
