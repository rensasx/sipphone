//! SDP offer/answer for one audio stream (RFC 8866, RFC 3264, RFC 4733 telephone-event).

use std::net::IpAddr;

use super::rtp::{DtmfFormat, PTIME_MS};
use crate::error::{SipError, SipResult};
use crate::line::Codec;

pub mod candidates;
pub mod certificate;
pub mod keys;
mod reader;
mod streams;
mod transport;

use candidates::IceDescription;
use certificate::DtlsDescription;
use keys::Crypto;
use reader::Reader;
pub use streams::OtherStreams;

/// RFC 4733 DTMF events as we offer them. Their clock has to be that of the codec (section 2.1), so
/// Opus gets its own; a far end that knows only the first uses that one with Opus too.
const DTMF_FORMATS: [DtmfFormat; 2] = [
    DtmfFormat {
        payload_type: 101,
        clock_rate: 8000,
    },
    DtmfFormat {
        payload_type: 110,
        clock_rate: 48_000,
    },
];
/// Clock of an `a=rtpmap` that names none.
const DEFAULT_CLOCK_RATE: u32 = 8000;
/// Event range advertised in `a=fmtp` (digits, `*`, `#`, A–D, flash).
const DTMF_EVENTS: &str = "0-16";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    SendRecv,
    SendOnly,
    RecvOnly,
    Inactive,
}

impl Direction {
    fn attr(self) -> &'static str {
        match self {
            Direction::SendRecv => "sendrecv",
            Direction::SendOnly => "sendonly",
            Direction::RecvOnly => "recvonly",
            Direction::Inactive => "inactive",
        }
    }

    fn from_attr(value: &str) -> Option<Self> {
        [
            Self::SendRecv,
            Self::SendOnly,
            Self::RecvOnly,
            Self::Inactive,
        ]
        .into_iter()
        .find(|direction| direction.attr() == value)
    }

    /// What we answer to an offer with this direction (RFC 3264 section 6.1).
    fn answered(self) -> Self {
        match self {
            Self::SendRecv => Self::SendRecv,
            Self::SendOnly => Self::RecvOnly,
            Self::RecvOnly => Self::SendOnly,
            Self::Inactive => Self::Inactive,
        }
    }

    /// The same while we hold the call: we do not listen (RFC 3264 section 8.4).
    pub fn held(self) -> Self {
        match self {
            Self::SendRecv | Self::SendOnly => Self::SendOnly,
            Self::RecvOnly | Self::Inactive => Self::Inactive,
        }
    }
}

/// How the media is carried (the protocol of the `m=` line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Avp,
    /// The media must be encrypted.
    Savp,
    /// The keys are made with DTLS (RFC 5764).
    DtlsSavp,
    /// The same with early RTCP feedback, as WebRTC names it. We never send such feedback.
    DtlsSavpf,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Avp => "RTP/AVP",
            Self::Savp => "RTP/SAVP",
            Self::DtlsSavp => "UDP/TLS/RTP/SAVP",
            Self::DtlsSavpf => "UDP/TLS/RTP/SAVPF",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "RTP/AVP" | "RTP/AVPF" => Some(Self::Avp),
            "RTP/SAVP" | "RTP/SAVPF" => Some(Self::Savp),
            "UDP/TLS/RTP/SAVP" => Some(Self::DtlsSavp),
            "UDP/TLS/RTP/SAVPF" => Some(Self::DtlsSavpf),
            _ => None,
        }
    }

    pub fn is_secure(self) -> bool {
        self != Self::Avp
    }
}

/// The audio part of a session description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSdp {
    pub addr: IpAddr,
    pub port: u16,
    /// Supported codecs with their payload types, in the sender's preference order.
    pub codecs: Vec<(u8, Codec)>,
    /// Telephone events, one format per clock rate.
    pub dtmf: Vec<DtmfFormat>,
    pub direction: Direction,
    pub profile: Profile,
    /// Optional explicit RTCP port (`a=rtcp:<port>`, RFC 3605).
    pub rtcp_port: Option<u16>,
    /// Multiplex RTP and RTCP on the same port (`a=rtcp-mux`, RFC 5761).
    pub rtcp_mux: bool,
    /// SDES keys (RFC 4568): all the lines the sender offers, or the one line it chose.
    pub cryptos: Vec<Crypto>,
    /// The certificate for the DTLS handshake that makes the keys.
    pub dtls: Option<DtlsDescription>,
    /// How to find a path to the sender through NAT.
    pub ice: Option<IceDescription>,
    /// The other `m=` lines of the call, all of them refused.
    pub others: OtherStreams,
}

/// Which SDP session a body belongs to: the `o=` line. Only its version may change during a call,
/// also when our audio moves to another address (RFC 3264 section 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    session_id: u64,
    addr: IpAddr,
}

impl Origin {
    /// `addr` is our address when the session begins.
    pub fn new(session_id: u64, addr: IpAddr) -> Self {
        Self { session_id, addr }
    }
}

/// An address as `o=` and `c=` have it.
fn connection_address(addr: IpAddr) -> String {
    let family = if addr.is_ipv4() { "IP4" } else { "IP6" };
    format!("IN {family} {addr}")
}

impl AudioSdp {
    /// Whether the sender has switched the audio off: port 0 (RFC 3264 section 8.2).
    pub fn is_off(&self) -> bool {
        self.port == 0
    }

    /// Names every address by the one that `reach` makes of it.
    pub fn move_to(&mut self, reach: impl Fn(IpAddr) -> IpAddr) {
        self.addr = reach(self.addr);
        if let Some(ice) = &mut self.ice {
            ice.move_to(reach);
        }
    }

    /// True when the peer put us on hold (RFC 3264 section 8.4: `c=0.0.0.0` or no media flowing to us). With ICE that
    /// address only means that the candidates are to be used (RFC 8839 section 4.2.5).
    pub fn is_hold(&self) -> bool {
        self.is_off()
            || (self.addr.is_unspecified() && self.ice.is_none())
            || matches!(self.direction, Direction::SendOnly | Direction::Inactive)
    }

    /// Our offer: the given codecs, best first.
    pub fn offer(addr: IpAddr, port: u16, codecs: &[Codec]) -> Self {
        Self {
            addr,
            port,
            codecs: codecs.iter().map(|c| (c.payload_type(), *c)).collect(),
            dtmf: DTMF_FORMATS
                .into_iter()
                .filter(|dtmf| {
                    dtmf.clock_rate == DEFAULT_CLOCK_RATE
                        || codecs.iter().any(|c| c.clock_rate() == dtmf.clock_rate)
                })
                .collect(),
            direction: Direction::SendRecv,
            profile: Profile::Avp,
            rtcp_port: None,
            rtcp_mux: true,
            cryptos: Vec::new(),
            dtls: None,
            ice: None,
            others: OtherStreams::default(),
        }
    }

    /// Our answer to `offer` (RFC 3264 section 6): its first codec. The caller has already left out what the
    /// line does not allow and put the rest in the line's order. Audio that the offer switches off
    /// stays off, and every other stream is refused.
    pub fn answer(offer: &AudioSdp, addr: IpAddr, port: u16) -> SipResult<Self> {
        let codecs: Vec<_> = offer.codecs.clone();
        if codecs.is_empty() && !offer.is_off() {
            return Err(SipError::Sip("no common audio codec (488)".into()));
        }
        Ok(Self {
            addr,
            port: if offer.is_off() { 0 } else { port },
            codecs: codecs.into_iter().take(1).collect(),
            dtmf: offer.dtmf().into_iter().collect(),
            direction: offer.direction.answered(),
            // The profile is mirrored; the caller adds its protection (see `protection`) and ICE.
            profile: offer.profile,
            rtcp_port: None,
            rtcp_mux: offer.rtcp_mux,
            cryptos: Vec::new(),
            dtls: None,
            ice: None,
            others: offer.others.clone(),
        })
    }

    /// The codec both sides will use: the first one listed.
    pub fn chosen(&self) -> Option<(u8, Codec)> {
        self.codecs.first().copied()
    }

    /// The telephone events to send with that codec: those on its clock, otherwise any.
    pub fn dtmf(&self) -> Option<DtmfFormat> {
        let clock_rate = self.chosen().map(|(_, codec)| codec.clock_rate());
        self.dtmf
            .iter()
            .find(|dtmf| Some(dtmf.clock_rate) == clock_rate)
            .or_else(|| self.dtmf.first())
            .copied()
    }

    /// Serialises as a complete SDP body. `version` increases with every change of the session that
    /// `origin` names (RFC 8866 section 5.2).
    pub fn render(&self, origin: Origin, version: u64) -> String {
        let mut out = format!(
            "v=0\r\no=- {id} {version} {made_at}\r\ns={app}\r\nc={here}\r\nt=0 0\r\n",
            id = origin.session_id,
            made_at = connection_address(origin.addr),
            app = crate::APP_NAME,
            here = connection_address(self.addr),
        );
        self.others.render_before(&mut out);
        self.render_audio(&mut out);
        self.others.render_after(&mut out);
        out
    }

    fn render_audio(&self, out: &mut String) {
        let mut formats: Vec<String> = self.codecs.iter().map(|(pt, _)| pt.to_string()).collect();
        formats.extend(self.dtmf.iter().map(|d| d.payload_type.to_string()));
        if formats.is_empty() {
            // Only audio that is switched off has none, and the line needs one (RFC 3264 section 6).
            formats.push(Codec::Pcmu.payload_type().to_string());
        }
        out.push_str(&format!(
            "m=audio {port} {profile} {fmts}\r\n",
            port = self.port,
            profile = self.profile.name(),
            fmts = formats.join(" "),
        ));
        if self.is_off() {
            return;
        }
        for (pt, codec) in &self.codecs {
            out.push_str(&format!("a=rtpmap:{pt} {}\r\n", codec.rtpmap()));
            if let Some(fmtp) = codec.fmtp() {
                out.push_str(&format!("a=fmtp:{pt} {fmtp}\r\n"));
            }
        }
        for dtmf in &self.dtmf {
            let (pt, clock) = (dtmf.payload_type, dtmf.clock_rate);
            out.push_str(&format!(
                "a=rtpmap:{pt} telephone-event/{clock}\r\na=fmtp:{pt} {DTMF_EVENTS}\r\n"
            ));
        }
        for crypto in &self.cryptos {
            out.push_str(&format!("a={}\r\n", crypto.attribute()));
        }
        if let Some(dtls) = &self.dtls {
            out.push_str(&dtls.attributes());
        }
        if let Some(ice) = &self.ice {
            out.push_str(&ice.attributes());
        }
        if self.rtcp_mux {
            out.push_str("a=rtcp-mux\r\n");
        }
        if let Some(rtcp_port) = self.rtcp_port {
            out.push_str(&format!("a=rtcp:{rtcp_port}\r\n"));
        }
        out.push_str(&format!(
            "a=ptime:{PTIME_MS}\r\na={}\r\n",
            self.direction.attr()
        ));
    }

    /// Parses the audio section we use, the first one that can be; session-level `c=` and `a=` apply
    /// when the section has none.
    pub fn parse(body: &str) -> SipResult<Self> {
        let mut reader = Reader::new(streams::usable_audio(body)?);
        for line in body.lines().map(str::trim).filter(|l| l.len() > 2) {
            // Checked: a multi-byte character at byte 1 must not panic on untrusted input.
            match line.split_at_checked(2) {
                Some(("m=", value)) => reader.media(value)?,
                Some(("c=", value)) => reader.connection(value)?,
                Some(("a=", value)) => reader.attribute(value)?,
                _ => {}
            }
        }
        reader.finish()
    }
}

#[cfg(test)]
mod tests;
