//! A running call when the device goes from a network with IPv4 to one with IPv6 only, and back: from
//! Wi-Fi to a mobile network. The far end is a real IPv4 server, or one with both kinds of address. The
//! NAT64 is the OS: `::ffff:127.0.0.1` stands for `127.0.0.1`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedReceiver;

use super::call::state::reinvites;
use super::call::statistics::report;
use super::fakes::uas::{Answer, Uas, V4, audio, line_for, next_call, registered_as};
use super::{Commands, SipClient, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS, WAIT, test_config};
use crate::config::simulated_network::{Kind, SimulatedNetwork, TRANSLATED_BY_OS};
use crate::media::nat::stun;
use crate::media::rtp::Packet;
use crate::media::rtp::socket::hear;
use crate::media::sdp::AudioSdp;
use crate::media::security::srtp::Srtp;
use crate::{
    CallEnd, CallEvent, EngineConfig, NetworkBackend, SipCommand, SipEvent, SipLine, SrtpMode,
};

/// Our address, as the server sees it in either network.
const SEEN: &str = "198.51.100.7";
/// This device over IPv4, for a socket of the far end that has both.
const TRANSLATED_V4: IpAddr = IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped());

struct Phone {
    uas: Uas,
    network: Arc<SimulatedNetwork>,
    engine: SipClient,
    events: UnboundedReceiver<SipEvent>,
    call: u64,
    /// The ACKs that the engine has sent before the call moves.
    first_acks: usize,
    /// Opens what we send.
    keys: Option<Srtp>,
}

impl Phone {
    /// A registered line in a network with IPv4 only.
    async fn registered(uas: Uas, line: &SipLine) -> Self {
        let network = SimulatedNetwork::new(Kind::Ipv4);
        let config = test_config("", TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS);
        let (mut engine, mut events) = SipClient::start(EngineConfig {
            network: NetworkBackend::Simulated(Arc::clone(&network)),
            ..config
        })
        .expect("engine starts");
        registered_as(line, &mut engine, &mut events).await;
        Self {
            uas,
            network,
            engine,
            events,
            call: 0,
            first_acks: 0,
            keys: None,
        }
    }

    /// A running call of `line` to `uas`.
    async fn in_a_call(uas: Uas, line: &SipLine) -> Self {
        let mut phone = Self::registered(uas, line).await;
        phone.call = phone.engine.dial(line, "200", audio()).expect("queued");
        while next_call(&mut phone.events).await != (phone.call, CallEvent::Answered) {}
        // To the challenge and to the answer.
        phone.first_acks = 2;
        if line.srtp == SrtpMode::Mandatory {
            let invite = phone.uas.requests("INVITE").pop().expect("an INVITE");
            phone.keys = Some(Srtp::new(&sdp_of(&invite).cryptos[0]));
        }
        phone
    }

    /// The same, but the far end has called.
    async fn in_their_call(uas: Uas, line: &SipLine) -> Self {
        let mut phone = Self::registered(uas, line).await;
        let invite = phone.uas.invite_engine("moving").await;
        (phone.call, _) = next_call(&mut phone.events).await;
        phone.engine.answer(phone.call, audio()).expect("queued");
        let ok = phone.uas.accepted(1).await;
        phone.uas.acknowledge(&invite, &ok, 1, "").await;
        phone
    }

    /// Goes to another network and waits until the far end has been told.
    async fn move_to(&mut self, kind: Kind) -> AudioSdp {
        let before = reinvites(&self.uas).len();
        self.network.become_a(kind);
        self.engine
            .send(SipCommand::NetworkChanged)
            .expect("queued");
        self.told_after(before).await
    }

    async fn told_after(&self, before: usize) -> AudioSdp {
        let is_told = |uas: &Uas| reinvites(uas).len() > before;
        self.uas.until("the move", is_told).await;
        self.uas
            .until("an ACK to every INVITE", |uas| {
                uas.requests("ACK").len() >= reinvites(uas).len() + self.first_acks
            })
            .await;
        sdp_of(reinvites(&self.uas).last().expect("the move"))
    }

    /// The far end hears us from a socket of this port, with the keys of the call.
    async fn assert_hears_us(&mut self, port: u16) {
        let heard = async {
            loop {
                let mut datagram = [0u8; 2048];
                let socket = self.uas.rtp_socket();
                let (len, from) = hear(&socket, &mut datagram).await.expect("a datagram");
                if from.port() != port {
                    continue;
                }
                let packet = match &mut self.keys {
                    Some(keys) => keys.unprotect(&datagram[..len]),
                    None => Some(datagram[..len].to_vec()),
                };
                if packet.as_deref().and_then(Packet::parse).is_some() {
                    return;
                }
            }
        };
        tokio::time::timeout(WAIT, heard).await.expect("our audio");
    }

    /// We hear the far end, on a plain call. A report may still name the socket from before a move, so the
    /// packet is sent again until one is counted.
    async fn assert_hears_them(&mut self, sequence: u8) {
        let mut told = report(&mut self.engine, &mut self.events).await;
        let before = told.media.received.packets;
        let mut packet = vec![0xd5; 172];
        packet[..12].copy_from_slice(&[0x80, 8, 0, sequence, 0, 0, sequence, 160, 1, 2, 3, 4]);
        let heard = async {
            while told.media.received.packets == before {
                let far_end = self.uas.rtp_socket();
                let is_ipv4_only = far_end.local_addr().expect("an address").is_ipv4();
                let to = match told.local_media.ip() {
                    _ if is_ipv4_only => V4,
                    IpAddr::V4(_) => TRANSLATED_V4,
                    six @ IpAddr::V6(_) => six,
                };
                let to = SocketAddr::new(to, told.local_media.port());
                far_end.send_to(&packet, to).await.expect("sent");
                told = report(&mut self.engine, &mut self.events).await;
            }
        };
        let heard = tokio::time::timeout(WAIT, heard).await;
        heard.expect("the audio of the far end");
    }

    /// Hold, resume and hangup still reach the far end.
    async fn assert_is_in_control(mut self) {
        for held in [true, false] {
            let before = reinvites(&self.uas).len();
            let hold = SipCommand::SetHold {
                call_id: self.call,
                held,
            };
            self.engine.send(hold).expect("queued");
            self.told_after(before).await;
        }
        self.engine.hangup(self.call).expect("queued");
        let ended = (self.call, CallEvent::Ended(CallEnd::LocalHangup));
        while next_call(&mut self.events).await != ended {}
        let is_over = |uas: &Uas| !uas.requests("BYE").is_empty();
        self.uas.until("a BYE", is_over).await;
    }
}

fn sdp_of(message: &str) -> AudioSdp {
    let (_, body) = message.split_once("\r\n\r\n").expect("a body");
    AudioSdp::parse(body).expect("SDP")
}

#[tokio::test]
async fn a_call_goes_on_through_a_nat64_and_back() {
    let uas = Uas::start(Answer::Accept).await;
    uas.sees_engine_at(SEEN);
    let line = line_for(&uas);
    let mut phone = Phone::in_a_call(uas, &line).await;
    let at_first = sdp_of(&phone.uas.requests("INVITE")[0]);
    phone.assert_hears_us(at_first.port).await;
    phone.assert_hears_them(1).await;

    let mut last = at_first.port;
    for (kind, is_ipv6, sequence) in [(TRANSLATED_BY_OS, true, 2), (Kind::Ipv4, false, 3)] {
        let told = phone.move_to(kind).await;
        let expected = if is_ipv6 { SEEN } else { "127.0.0.1" };
        assert_eq!(
            told.addr.to_string(),
            expected,
            "the server reads only IPv4"
        );
        assert_ne!(told.port, last, "another socket");
        last = told.port;
        phone.assert_hears_us(told.port).await;
        phone.assert_hears_them(sequence).await;
        let now = report(&mut phone.engine, &mut phone.events).await;
        assert_eq!(now.local_media.is_ipv6(), is_ipv6, "{}", now.local_media);
        assert_eq!(now.local_media.port(), told.port);
        assert_eq!(now.media.path.remote.is_ipv6(), is_ipv6);
    }
    phone.assert_is_in_control().await;
}

#[tokio::test]
async fn a_server_with_both_kinds_of_address_is_followed_to_its_other_one() {
    let uas = Uas::start_dual(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.domain = String::from("localhost");
    line.sip_server.clone_from(&line.domain);
    let mut phone = Phone::in_a_call(uas, &line).await;
    let mut sequence = 1;
    phone.assert_hears_them(sequence).await;
    for kind in [Kind::Ipv6, Kind::Ipv4] {
        let told = phone.move_to(kind).await;
        assert_eq!(told.addr.is_ipv6(), kind == Kind::Ipv6);
        phone.assert_hears_us(told.port).await;
        sequence += 1;
        phone.assert_hears_them(sequence).await;
    }
    phone.assert_is_in_control().await;
}

/// The keys stay, and the line finds out about the other network by itself.
#[tokio::test]
async fn an_encrypted_call_keeps_its_keys_and_the_line_notices_the_move_by_itself() {
    let uas = Uas::start(Answer::AcceptEncrypted).await;
    uas.sees_engine_at(SEEN);
    let mut line = line_for(&uas);
    line.srtp = SrtpMode::Mandatory;
    let mut phone = Phone::in_a_call(uas, &line).await;
    let first = sdp_of(&phone.uas.requests("INVITE")[0]);
    phone.assert_hears_us(first.port).await;
    for kind in [TRANSLATED_BY_OS, Kind::Ipv4] {
        let before = reinvites(&phone.uas).len();
        phone.network.become_a(kind);
        let told = phone.told_after(before).await;
        assert!(told.cryptos[0].has_key_of(&first.cryptos[0]));
        phone.assert_hears_us(told.port).await;
    }
    phone.assert_is_in_control().await;
}

#[tokio::test]
async fn a_call_of_the_far_end_goes_on_as_well() {
    let uas = Uas::start(Answer::Accept).await;
    uas.sees_engine_at(SEEN);
    let line = line_for(&uas);
    let mut phone = Phone::in_their_call(uas, &line).await;
    for (kind, sequence) in [(TRANSLATED_BY_OS, 1), (Kind::Ipv4, 2)] {
        let told = phone.move_to(kind).await;
        phone.assert_hears_us(told.port).await;
        phone.assert_hears_them(sequence).await;
    }
    phone.assert_is_in_control().await;
}

/// The address outside belongs to a socket, so it is asked for anew, and from the new one.
#[tokio::test]
async fn the_stun_server_is_asked_from_the_new_socket() {
    let server = UdpSocket::bind((V4, 0)).await.expect("bind");
    let at = server.local_addr().expect("addr").to_string();
    let outside =
        |port: u16| SocketAddr::new("198.51.100.8".parse().expect("an address"), port ^ 1);
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((len, from)) = hear(&server, &mut buf).await {
            let answer = stun::answer(&buf[..len], outside(from.port())).expect("a question");
            server.send_to(&answer, from).await.expect("sent");
        }
    });
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.stun_enabled = true;
    line.stun_server = at;
    let mut phone = Phone::in_a_call(uas, &line).await;
    let told = phone.move_to(TRANSLATED_BY_OS).await;
    let now = report(&mut phone.engine, &mut phone.events).await;
    assert!(now.local_media.is_ipv6());
    let expected = outside(now.local_media.port());
    assert_eq!((told.addr, told.port), (expected.ip(), expected.port()));
    phone.assert_hears_us(now.local_media.port()).await;
}

/// The server refuses to hear of the move. Its address is still known, and it may follow our audio.
#[tokio::test]
async fn our_audio_goes_on_without_the_consent_of_the_far_end() {
    let uas = Uas::start(Answer::Accept).await;
    let line = line_for(&uas);
    let mut phone = Phone::in_a_call(uas, &line).await;
    phone.uas.reject_next_reinvite(488, "Not Acceptable Here");
    let told = phone.move_to(TRANSLATED_BY_OS).await;
    phone.assert_hears_us(told.port).await;
}
