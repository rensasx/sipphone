//! Calls whose audio gets through only over a TURN server: the far end hears nothing that comes from
//! anywhere else.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedReceiver;

use super::super::fakes::uas::{Answer, Uas, audio, far_ice, line_for, next_call, registered_as};
use super::super::{Commands, SipClient, WAIT, client};
use super::state::reinvites;
use super::statistics::report;
use super::streams::ACK_ARRIVES;
use crate::media::nat::fake_turn::{ALLOCATE, PASSWORD, RunningTurn, USER};
use crate::media::nat::ice::{Ice, IceTerms};
use crate::media::nat::route::Route;
use crate::media::rtp::Packet;
use crate::media::rtp::socket::hear;
use crate::media::sdp::keys::{Crypto, Suite};
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::dtls::{Handshake, Identity, Role};
use crate::media::security::protection;
use crate::media::security::srtp::Srtp;
use crate::{
    CallEnd, CallEvent, Codec, DtlsCertificate, IceState, KeyExchange, SipCommand, SipEvent,
    SipLine, SrtpMode, TurnSettings, TurnTransport,
};

mod ways;

fn line(uas: &Uas, server: SocketAddr) -> SipLine {
    let mut line = line_for(uas);
    line.ice_enabled = true;
    line.turn = TurnSettings {
        enabled: true,
        server: server.to_string(),
        transport: TurnTransport::Auto,
        username: USER.to_owned(),
        password: PASSWORD.to_owned(),
        has_password: true,
    };
    line
}

fn sdp_of(message: &str) -> AudioSdp {
    let (_, body) = message.split_once("\r\n\r\n").expect("a body");
    AudioSdp::parse(body).expect("SDP")
}

fn is_rtcp(datagram: &[u8]) -> bool {
    datagram
        .get(1)
        .is_some_and(|kind| (200..=204).contains(kind))
}

/// A far end behind a firewall that lets in only the TURN server.
struct FarEnd {
    ice: Ice,
    socket: Arc<UdpSocket>,
    relayed: SocketAddr,
    /// The firewall is gone.
    is_open: bool,
}

impl FarEnd {
    fn new(uas: &Uas, engine: &AudioSdp, we_offered: bool) -> Self {
        let local = SocketAddr::new(uas.addr.ip(), uas.rtp_port());
        let theirs = engine.ice.clone().expect("ICE");
        let relayed = *theirs
            .relayed()
            .first()
            .expect("an address on the TURN server");
        let ice = Ice::new(&IceTerms {
            ours: far_ice(local),
            theirs,
            local,
            we_offered,
        });
        Self {
            ice,
            socket: uas.rtp_socket(),
            relayed,
            is_open: false,
        }
    }

    /// Makes the checks until something else comes that `wanted` takes.
    async fn hears<T>(&mut self, mut wanted: impl FnMut(&[u8]) -> Option<T>) -> T {
        let mut buf = [0u8; 2048];
        let listen = async {
            loop {
                for (datagram, to) in self.ice.advance(Instant::now()) {
                    self.socket.send_to(&datagram, to.far).await.expect("sent");
                }
                let next = hear(&self.socket, &mut buf);
                let next = tokio::time::timeout(Duration::from_millis(10), next).await;
                let Ok(Ok((len, from))) = next else { continue };
                if from != self.relayed && !self.is_open {
                    continue;
                }
                if buf[0] < 4 {
                    let from = Route::from(from);
                    self.ice.receive(&buf[..len], from, Instant::now());
                } else if let Some(found) = wanted(&buf[..len]) {
                    return found;
                }
            }
        };
        tokio::time::timeout(WAIT, listen)
            .await
            .expect("something over the TURN server")
    }

    async fn says(&self, datagram: &[u8]) {
        let sent = self.socket.send_to(datagram, self.relayed).await;
        sent.expect("sent");
    }
}

fn packet(sequence: u16) -> Vec<u8> {
    let packet = Packet {
        marker: false,
        payload_type: 8,
        seq: sequence,
        timestamp: u32::from(sequence) * 160,
        ssrc: 9,
        payload: vec![0xd5; 160],
    };
    packet.encode()
}

/// The engine hears the far end, whose datagrams `seal` makes ready to go.
async fn assert_engine_hears(
    far: &FarEnd,
    (engine, events): (&mut SipClient, &mut UnboundedReceiver<SipEvent>),
    mut seal: impl FnMut(Vec<u8>) -> Vec<u8>,
) {
    let heard = async {
        for sequence in 1.. {
            far.says(&seal(packet(sequence))).await;
            if report(engine, events).await.media.received.packets > 0 {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, heard)
        .await
        .expect("their audio");
}

async fn until_given_back(turn: &RunningTurn) {
    let given_back = async {
        while turn.get().is_allocated(Instant::now()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(WAIT, given_back)
        .await
        .expect("the address is given back");
}

#[tokio::test]
async fn an_outgoing_call_talks_over_the_turn_server_and_gives_the_address_back() {
    let turn = RunningTurn::start().await;
    let uas = Uas::start(Answer::AcceptIce).await;
    let (mut engine, mut events) = client("");
    let line = line(&uas, turn.address);
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    let offer = sdp_of(&uas.requests("INVITE").pop().expect("an INVITE"));
    let relayed = turn.get().relayed;
    assert_ne!(offer.port, relayed.port(), "without ICE it is not told");

    let mut far = FarEnd::new(&uas, &offer, false);
    assert_eq!(far.relayed, relayed);
    let heard = far.hears(|datagram| Packet::parse(datagram).filter(|_| !is_rtcp(datagram)));
    assert_eq!(heard.await.payload_type, 8);
    far.hears(|datagram| is_rtcp(datagram).then_some(())).await;
    assert_engine_hears(&far, (&mut engine, &mut events), |packet| packet).await;
    let told = report(&mut engine, &mut events).await;
    let IceState::Connected { ours: Some(ours) } = &told.media.path.ice else {
        panic!("{:?}", told.media.path.ice);
    };
    assert_eq!((ours.kind.as_str(), ours.address), ("relay", relayed));

    // A later offer names the address that was found.
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("a re-INVITE", |u| !reinvites(u).is_empty()).await;
    let again = sdp_of(&reinvites(&uas)[0]);
    assert_eq!(SocketAddr::new(again.addr, again.port), relayed);

    assert!(turn.get().is_allocated(Instant::now()));
    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
    until_given_back(&turn).await;
    assert_eq!(turn.get().count(ALLOCATE), 1);
}

struct CalledIn {
    uas: Uas,
    engine: SipClient,
    events: UnboundedReceiver<SipEvent>,
    far: FarEnd,
    invite: String,
    answer: AudioSdp,
}

/// An incoming call with this protection, up to the answer of the engine.
async fn call_in(
    turn: &RunningTurn,
    mode: SrtpMode,
    describe: impl FnOnce(&mut AudioSdp),
) -> CalledIn {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line(&uas, turn.address);
    line.srtp = mode;
    registered_as(&line, &mut engine, &mut events).await;
    let mut offer = AudioSdp::offer(uas.addr.ip(), uas.rtp_port(), &[Codec::Pcma]);
    offer.ice = Some(far_ice((offer.addr, offer.port).into()));
    describe(&mut offer);
    let offer = offer.render(Origin::new(5, offer.addr), 5);
    let invite = uas.invite_engine_sdp("turn-in", "", &offer).await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }));
    engine.answer(id, audio()).expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    let answer = sdp_of(&uas.accepted(1).await);
    let far = FarEnd::new(&uas, &answer, true);
    CalledIn {
        uas,
        engine,
        events,
        far,
        invite,
        answer,
    }
}

#[tokio::test]
async fn an_incoming_call_with_srtp_talks_over_the_turn_server() {
    let turn = RunningTurn::start().await;
    let ours = Crypto::generate(1, Suite::Aes128Sha1_80).expect("a key");
    let offered = ours.clone();
    let mut call = call_in(&turn, SrtpMode::Mandatory, |offer| {
        protection::offer(offer, SrtpMode::Mandatory, None).expect("keys");
        offer.cryptos = vec![offered];
    })
    .await;
    let mut theirs = Srtp::new(&call.answer.cryptos[0]);
    let audio = |datagram: &[u8]| Packet::parse(&theirs.unprotect(datagram)?);
    assert_eq!(call.far.hears(audio).await.payload_type, 8);
    let mut ours = Srtp::new(&ours);
    let seal = |packet: Vec<u8>| ours.protect(&packet).expect("sealed");
    assert_engine_hears(&call.far, (&mut call.engine, &mut call.events), seal).await;
}

#[tokio::test]
async fn an_incoming_call_makes_its_keys_over_the_turn_server() {
    let turn = RunningTurn::start().await;
    let identity = Identity::generate(DtlsCertificate::Ecdsa).expect("a certificate");
    let mut call = call_in(&turn, SrtpMode::Dtls, |offer| {
        protection::offer(offer, SrtpMode::Dtls, Some(&identity)).expect("a certificate");
    })
    .await;
    let theirs = call.answer.dtls.expect("a certificate").fingerprint;
    let mut handshake =
        Handshake::new(identity, Role::Server, theirs, Instant::now()).expect("a handshake");
    let keys = loop {
        let datagram = call
            .far
            .hears(|datagram| (20..=63).contains(&datagram[0]).then(|| datagram.to_vec()))
            .await;
        let progress = handshake.receive(&datagram, Instant::now()).expect("DTLS");
        for datagram in &progress.datagrams {
            call.far.says(datagram).await;
        }
        if let Some(keys) = progress.keys {
            break keys;
        }
    };
    let (_, event) = next_call(&mut call.events).await;
    assert_eq!(event, CallEvent::Encrypted(KeyExchange::Dtls));
    let mut theirs = Srtp::new(&keys.remote);
    let audio = |datagram: &[u8]| Packet::parse(&theirs.unprotect(datagram)?);
    assert_eq!(call.far.hears(audio).await.payload_type, 8);
}

#[tokio::test]
async fn a_far_end_without_ice_costs_the_turn_server_nothing() {
    let turn = RunningTurn::start().await;
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line(&uas, turn.address);
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    until_given_back(&turn).await;
    uas.media_packet().await;
    assert_eq!(turn.get().carried, (0, 0));
}

#[tokio::test]
async fn a_call_that_comes_to_nothing_gives_the_address_back() {
    let turn = RunningTurn::start().await;
    let uas = Uas::start(Answer::Busy).await;
    let (mut engine, mut events) = client("");
    let line = line(&uas, turn.address);
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while !matches!(next_call(&mut events).await, (of, CallEvent::Ended(_)) if of == id) {}
    assert_eq!(turn.get().count(ALLOCATE), 1);
    until_given_back(&turn).await;
}

/// The far end starts its checks anew, as after a change of its own network.
#[tokio::test]
async fn new_checks_of_the_far_end_are_offered_the_address_again() {
    let turn = RunningTurn::start().await;
    let mut call = call_in(&turn, SrtpMode::Disabled, |_| {}).await;
    call.far.hears(Packet::parse).await;
    let (uas, invite) = (&call.uas, &call.invite);
    let ok = uas.accepted(1).await;
    uas.acknowledge(invite, &ok, 1, "").await;
    tokio::time::sleep(ACK_ARRIVES).await;
    let mut offer = AudioSdp::offer(uas.addr.ip(), uas.rtp_port(), &[Codec::Pcma]);
    let mut anew = far_ice((offer.addr, offer.port).into());
    anew.ufrag = String::from("another");
    offer.ice = Some(anew.clone());
    let offer = offer.render(Origin::new(5, offer.addr), 6);
    uas.reinvite_engine(invite, &ok, 2, &offer).await;
    let again = sdp_of(&uas.accepted(2).await);
    let theirs = again.ice.expect("ICE");
    assert!(!theirs.is_same_session(call.answer.ice.as_ref().expect("ICE")));
    assert_eq!(theirs.relayed(), [turn.get().relayed]);
}

#[tokio::test]
async fn without_a_turn_server_that_helps_the_call_goes_on() {
    let turn = RunningTurn::start().await;
    let silent = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let silent = silent.local_addr().expect("an address");
    for (server, password, ice) in [
        (turn.address, "wrong", true),
        (silent, PASSWORD, true),
        (turn.address, PASSWORD, false),
    ] {
        let uas = Uas::start(Answer::Accept).await;
        let (mut engine, mut events) = client("");
        let mut line = line(&uas, server);
        line.turn.password = password.to_owned();
        line.ice_enabled = ice;
        let id = engine.dial(&line, "200", audio()).expect("queued");
        while next_call(&mut events).await != (id, CallEvent::Answered) {}
        uas.media_packet().await;
        let offer = sdp_of(&uas.requests("INVITE").pop().expect("an INVITE"));
        assert_eq!(offer.ice.is_some(), ice);
        assert!(offer.ice.is_none_or(|ice| ice.relayed().is_empty()));
    }
    assert_eq!(turn.get().count(ALLOCATE), 0);
}

/// The router gets another public address: the old one on the TURN server belongs to it.
#[tokio::test]
async fn a_call_that_moves_gets_a_new_address_and_talks_on() {
    let turn = RunningTurn::start().await;
    let uas = Uas::start(Answer::AcceptIce).await;
    uas.sees_engine_at("198.51.100.7");
    let (mut engine, mut events) = client("");
    let line = line(&uas, turn.address);
    registered_as(&line, &mut engine, &mut events).await;
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    let offer = sdp_of(&uas.requests("INVITE").pop().expect("an INVITE"));
    let mut far = FarEnd::new(&uas, &offer, false);
    let audio = |datagram: &[u8]| Packet::parse(datagram).filter(|_| !is_rtcp(datagram));
    far.hears(audio).await;

    uas.sees_engine_at("203.0.113.9");
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("the move", |u| !reinvites(u).is_empty()).await;
    assert_eq!(turn.get().count(ALLOCATE), 2);
    let moved = sdp_of(&reinvites(&uas)[0]);
    let anew = moved.ice.as_ref().expect("ICE");
    assert!(!anew.is_same_session(offer.ice.as_ref().expect("ICE")));
    let mut far = FarEnd::new(&uas, &moved, false);
    far.hears(audio).await;
    let (carried, _) = turn.get().carried;
    assert!(carried > 0);
    engine.hangup(id).expect("queued");
    until_given_back(&turn).await;
}
