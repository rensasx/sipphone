//! A far end for calls: a phone or PBX over UDP that answers and places calls like a real one, and
//! what the tests need around it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::media::rtp::Packet;
use crate::media::rtp::socket::{bind_udp, hear};
use crate::media::sdp::certificate::Fingerprint;
use crate::media::sdp::keys::Suite;
use crate::sip::tests::{AUTH_ID, Commands, PASSWORD, SipClient, WAIT, header, plain_line};
use crate::{AudioChoice, CallEvent, RegistrationState, SipEvent, SipLine, Transport};

mod messages;
mod requests;
mod server;

pub(crate) use messages::{answer_sdp, answer_sdp_at, far_ice, method_of, respond};
use server::Server;

/// What the fake far end does with an INVITE it has authenticated.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Accept,
    AcceptAllowUpdate,
    AcceptReliable183,
    AcceptForked,
    /// Accepts and answers with an SRTP key of its own when the INVITE offers one.
    AcceptEncrypted,
    /// The same with this suite, under tag 1 whatever the offer says, as Asterisk 11.0 does it.
    AcceptEncryptedAsTagOne(Suite),
    /// Accepts with a DTLS answer that names this certificate; the test does the handshake.
    AcceptDtls(Fingerprint),
    /// Accepts with ICE, as `far_ice` describes it; the test makes the checks.
    AcceptIce,
    /// Sends a 183 with SDP, plays early media for a while, then accepts.
    AcceptAfterEarlyMedia,
    /// The same, but it ends with a 302 to `REDIRECT_TARGET`, who accepts.
    RedirectAfterEarlyMedia,
    /// Rings (180 without SDP) for a while, then accepts.
    AcceptAfterRinging,
    /// Refuses a session shorter than this many seconds (422), then accepts.
    AcceptLongSessions(u32),
    /// Accepts without telephone-event. `Some`: it takes INFO, and answers one with this status.
    AcceptWithoutEvents {
        info: Option<u16>,
    },
    /// Accepts with an SDP no call can run on.
    AcceptUnusable,
    Busy,
    /// Rings and never answers, until the caller cancels.
    RingForever,
}

/// This device, over each kind of IP.
pub(crate) const V4: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
pub(crate) const V6: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);

/// The number a redirected call goes to.
pub(crate) const REDIRECT_TARGET: &str = "300";
/// How long the fake far end rings before it answers.
pub(crate) const RINGING_FOR: Duration = Duration::from_millis(500);
/// How long the fake far end plays early media before it answers.
pub(crate) const EARLY_MEDIA_FOR: Duration = Duration::from_millis(600);

pub(crate) struct Uas {
    pub(crate) sip: Arc<UdpSocket>,
    rtp: Arc<UdpSocket>,
    /// Its address as it knows it itself; it says so in its messages.
    contact: SocketAddr,
    /// The address of the audio in its SDP.
    described: SocketAddr,
    /// The port beside it. The engine sends RTCP there, which nobody else may get.
    _rtcp: UdpSocket,
    pub(crate) addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    /// Where the engine's messages come from (learned from its first request).
    pub(crate) engine: Arc<Mutex<Option<SocketAddr>>>,
    /// The address the PBX says it sees the engine at; a new one is what a network change does.
    public: Arc<Mutex<Option<&'static str>>>,
    /// How many seconds a registration holds, when that is not what the engine asked for.
    grants: Arc<Mutex<Option<u32>>>,
    /// When set, the next in-dialog re-INVITE is answered with this status instead of 200 OK.
    reject_reinvite: Arc<Mutex<Option<(u16, &'static str)>>>,
}

/// The shortest session that a 422 to a re-INVITE asks for, in seconds.
pub(crate) const LONGER_SESSION: u32 = 4;

/// Two ports side by side, for RTP and RTCP (RFC 3550 section 11).
pub(crate) async fn media_ports() -> (UdpSocket, UdpSocket) {
    media_ports_on(V4).await
}

async fn media_ports_on(ip: IpAddr) -> (UdpSocket, UdpSocket) {
    loop {
        let bind = |port| bind_udp((ip, port).into()).and_then(UdpSocket::from_std);
        let rtp = bind(0).expect("rtp bind");
        let port = rtp.local_addr().expect("rtp addr").port();
        let Some(beside) = port.checked_add(1) else {
            continue;
        };
        if let Ok(rtcp) = bind(beside) {
            return (rtp, rtcp);
        }
    }
}

impl Uas {
    pub(crate) async fn start(answer: Answer) -> Self {
        Self::start_on(V4, answer).await
    }

    pub(crate) async fn start_on(ip: IpAddr, answer: Answer) -> Self {
        Self::start_with_audio(ip, (ip, ip), answer).await
    }

    /// One with IPv4 only on the far side of a NAT64: it is on `::1` for us, and `ip` for itself.
    pub(crate) async fn start_as(ip: Ipv4Addr, answer: Answer) -> Self {
        let mut uas = Self::prepare(V6, (V6, ip.into())).await;
        uas.contact.set_ip(ip.into());
        uas.serve(answer);
        uas
    }

    /// One that is reached over IPv4 and IPv6 under one name.
    pub(crate) async fn start_dual(answer: Answer) -> Self {
        Self::start_on(Ipv6Addr::UNSPECIFIED.into(), answer).await
    }

    /// One whose audio is somewhere else: where it is, and where its SDP says that it is.
    pub(crate) async fn start_with_audio(
        ip: IpAddr,
        audio: (IpAddr, IpAddr),
        answer: Answer,
    ) -> Self {
        let uas = Self::prepare(ip, audio).await;
        uas.serve(answer);
        uas
    }

    async fn prepare(ip: IpAddr, (audio, described): (IpAddr, IpAddr)) -> Self {
        let sip = bind_udp((ip, 0).into()).expect("sip bind");
        let sip = Arc::new(UdpSocket::from_std(sip).expect("sip socket"));
        let (rtp, rtcp) = media_ports_on(audio).await;
        let port = rtp.local_addr().expect("rtp addr").port();
        let addr = sip.local_addr().expect("addr");
        Self {
            addr,
            sip,
            rtp: Arc::new(rtp),
            described: SocketAddr::new(described, port),
            contact: addr,
            _rtcp: rtcp,
            seen: Arc::default(),
            engine: Arc::default(),
            public: Arc::default(),
            grants: Arc::default(),
            reject_reinvite: Arc::default(),
        }
    }

    fn serve(&self, answer: Answer) {
        tokio::spawn(Server::new(self, answer).run());
    }

    /// From now on the PBX sees the engine at another address.
    pub(crate) fn sees_engine_at(&self, ip: &'static str) {
        *self.public.lock().expect("public") = Some(ip);
    }

    /// Registrations hold only so many seconds from now on.
    pub(crate) fn grants(&self, seconds: u32) {
        *self.grants.lock().expect("grants") = Some(seconds);
    }

    /// Answers the next in-dialog re-INVITE with `(code, reason)`.
    pub(crate) fn reject_next_reinvite(&self, code: u16, reason: &'static str) {
        *self.reject_reinvite.lock().expect("reject_reinvite") = Some((code, reason));
    }

    pub(crate) fn rtp_port(&self) -> u16 {
        self.rtp.local_addr().expect("rtp addr").port()
    }

    /// The media socket, for a test that has more to say on it than RTP.
    pub(crate) fn rtp_socket(&self) -> Arc<UdpSocket> {
        Arc::clone(&self.rtp)
    }

    pub(crate) fn requests(&self, method: &str) -> Vec<String> {
        self.seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|m| method_of(m) == method)
            .cloned()
            .collect()
    }

    pub(crate) fn responses(&self) -> Vec<String> {
        self.seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|m| m.starts_with("SIP/2.0"))
            .cloned()
            .collect()
    }

    /// Whether a line of any message from the engine begins with `text`.
    pub(crate) fn has_heard_line(&self, text: &str) -> bool {
        let seen = self.seen.lock().expect("seen");
        let mut lines = seen.iter().flat_map(|message| message.lines());
        lines.any(|line| line.trim_start().starts_with(text))
    }

    pub(crate) async fn until(&self, what: &str, ready: impl Fn(&Self) -> bool) {
        tokio::time::timeout(WAIT, async {
            while !ready(self) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}; heard: {:#?}", self.heard()));
    }

    /// The first line and the CSeq of every message so far, to tell what a test has missed.
    fn heard(&self) -> Vec<String> {
        let seen = self.seen.lock().expect("seen");
        let brief = |message: &String| {
            let first = message.lines().next().unwrap_or_default();
            format!("{first} ({})", header(message, "CSeq").unwrap_or_default())
        };
        seen.iter().map(brief).collect()
    }

    /// The first RTP packet the engine sent to our media port.
    pub(crate) async fn media_packet(&self) -> Packet {
        let datagram = self.media_datagram().await;
        Packet::parse(&datagram).expect("an RTP packet")
    }

    /// The first datagram the engine sent to our media port, as it was on the wire.
    pub(crate) async fn media_datagram(&self) -> Vec<u8> {
        let mut buf = [0u8; 2048];
        tokio::time::timeout(WAIT, async {
            let (n, _) = hear(&self.rtp, &mut buf).await.expect("rtp");
            buf[..n].to_vec()
        })
        .await
        .expect("RTP from the engine")
    }
}

pub(crate) fn line_for(uas: &Uas) -> SipLine {
    let mut line = plain_line();
    line.domain = match uas.addr.ip() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    line.sip_server = line.domain.clone();
    line.port = NonZeroU16::new(uas.addr.port());
    line.transport = Transport::Udp;
    line.username = String::from("alice");
    line.auth_id = String::from(AUTH_ID);
    line.password = PASSWORD.to_owned();
    line.has_password = true;
    line
}

/// A transfer target the fake PBX reports as failed.
pub(crate) const FAILING_TARGET: &str = "999";
/// A transfer target whose REFER the fake PBX never answers.
pub(crate) const SILENT_TARGET: &str = "998";

pub(crate) fn audio() -> AudioChoice {
    AudioChoice {
        microphone: String::from("System Default"),
        speaker: String::from("System Default"),
        prefer_headset: false,
        switch_to_new_headset: false,
        loudspeaker: None,
    }
}

/// The next call event, except the codec, which follows every answer, and the local ringback ones:
/// whether the tone has started by the time the answer comes is a race the tests of other things
/// should not depend on.
pub(crate) async fn next_call(events: &mut UnboundedReceiver<SipEvent>) -> (u64, CallEvent) {
    loop {
        let next = next_call_any(events).await;
        if !matches!(next.1, CallEvent::LocalRingback(_) | CallEvent::Codec(_)) {
            return next;
        }
    }
}

/// The next call event of any kind.
pub(crate) async fn next_call_any(events: &mut UnboundedReceiver<SipEvent>) -> (u64, CallEvent) {
    tokio::time::timeout(WAIT, async {
        loop {
            match events.recv().await.expect("events open") {
                SipEvent::Call { call_id, event } => return (call_id, event),
                _ => continue,
            }
        }
    })
    .await
    .expect("a call event")
}

pub(crate) async fn registered(
    uas: &Uas,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) {
    registered_as(&line_for(uas), engine, events).await;
}

/// Waits until the engine has carried out every command sent so far. It does them in turn, so a
/// registration asked for now is answered after them; a call that the fake PBX places at once could
/// otherwise arrive before a setting sent just before it. Settings sent before the first
/// registration need no more than that.
pub(crate) async fn applied(
    uas: &Uas,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) {
    registered(uas, engine, events).await;
}

pub(crate) async fn registered_as(
    line: &SipLine,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) {
    engine.register(line).expect("queued");
    tokio::time::timeout(WAIT, async {
        loop {
            if let SipEvent::Registration {
                state: RegistrationState::Registered,
                ..
            } = events.recv().await.expect("events open")
            {
                return;
            }
        }
    })
    .await
    .expect("registered");
}
