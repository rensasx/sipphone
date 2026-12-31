//! Reads a session description line by line.

use std::net::{IpAddr, Ipv4Addr};

use super::keys::Crypto;
use super::streams::{MediaLine, OtherStreams};
use super::transport::TransportLines;
use super::{AudioSdp, DEFAULT_CLOCK_RATE, Direction, Profile};
use crate::error::{SipError, SipResult};
use crate::line::Codec;
use crate::media::rtp::DtmfFormat;

pub(super) fn bad(why: &str) -> SipError {
    SipError::Sip(format!("invalid SDP: {why}"))
}

/// Where in the description the reader is.
#[derive(Default, PartialEq, Eq)]
enum Section {
    /// Before the first `m=`; what stands here holds for the whole session.
    #[default]
    Session,
    /// The audio section we use.
    Audio,
    /// Any other one: nothing here is about our audio.
    Other,
}

/// The address of a `c=` line. A name is only good for a call with ICE, which does not need it
/// (RFC 8839 section 4.2.5).
#[derive(Clone, Copy)]
enum Host {
    Address(IpAddr),
    Name,
}

/// Gathers the lines of a session description until all of them are known.
#[derive(Default)]
pub(super) struct Reader {
    section: Section,
    /// Which of the `m=` lines is the audio we use, and how many are still to come before it.
    lines_before: usize,
    others: OtherStreams,
    session_addr: Option<Host>,
    session_direction: Option<Direction>,
    media_addr: Option<Host>,
    media_direction: Option<Direction>,
    /// Port, payload types and profile, from `m=audio`.
    audio: Option<(u16, Vec<u8>, Profile)>,
    rtpmap: Vec<(u8, String)>,
    rtcp_port: Option<u16>,
    rtcp_mux: bool,
    cryptos: Vec<Crypto>,
    session_transport: TransportLines,
    media_transport: TransportLines,
}

impl Reader {
    /// `audio` is the number of the `m=` line to use.
    pub(super) fn new(audio: usize) -> Self {
        Self {
            lines_before: audio,
            ..Self::default()
        }
    }

    pub(super) fn media(&mut self, value: &str) -> SipResult<()> {
        if self.lines_before > 0 {
            self.lines_before -= 1;
            self.section = Section::Other;
            return self.others.push_before(value);
        }
        if self.audio.is_some() {
            self.section = Section::Other;
            return self.others.push_after(value);
        }
        self.section = Section::Audio;
        let line = MediaLine::parse(value)?;
        let profile = line
            .profile()
            .ok_or_else(|| bad("unsupported media protocol"))?;
        let formats = line.formats.iter().filter_map(|f| f.parse().ok()).collect();
        self.audio = Some((line.port, formats, profile));
        Ok(())
    }

    pub(super) fn connection(&mut self, value: &str) -> SipResult<()> {
        let address = match self.section {
            Section::Session => &mut self.session_addr,
            Section::Audio => &mut self.media_addr,
            Section::Other => return Ok(()),
        };
        let host = value
            .split_whitespace()
            .nth(2)
            .and_then(|a| a.split('/').next())
            .ok_or_else(|| bad("c= address"))?;
        *address = Some(host.parse().map_or(Host::Name, Host::Address));
        Ok(())
    }

    pub(super) fn attribute(&mut self, value: &str) -> SipResult<()> {
        if let Some(direction) = Direction::from_attr(value) {
            match self.section {
                Section::Session => self.session_direction = Some(direction),
                Section::Audio => self.media_direction = Some(direction),
                Section::Other => {}
            }
            return Ok(());
        }
        let transport = match self.section {
            Section::Session => &mut self.session_transport,
            Section::Audio => &mut self.media_transport,
            Section::Other => return Ok(()),
        };
        if transport.read(value) || self.section != Section::Audio {
            return Ok(());
        }
        if value == "rtcp-mux" {
            self.rtcp_mux = true;
        } else if let Some(rest) = value.strip_prefix("crypto:") {
            // SDES keys (RFC 4568). A line this client cannot honour is skipped; the next one may do.
            self.cryptos.extend(Crypto::parse(rest));
        } else if let Some(rest) = value.strip_prefix("rtcp:") {
            self.rtcp_port = rest.split_whitespace().next().and_then(|p| p.parse().ok());
        } else if let Some(rest) = value.strip_prefix("rtpmap:") {
            let (pt, encoding) = rest.split_once(' ').ok_or_else(|| bad("rtpmap"))?;
            let pt = pt.parse().map_err(|_| bad("rtpmap payload"))?;
            self.rtpmap.push((pt, encoding.to_owned()));
        }
        Ok(())
    }

    pub(super) fn finish(self) -> SipResult<AudioSdp> {
        let (port, formats, profile) = self.audio.ok_or_else(|| bad("no audio media section"))?;
        let (dtls, ice) = self.media_transport.or(self.session_transport);
        let addr = match self.media_addr.or(self.session_addr) {
            Some(Host::Address(addr)) => addr,
            Some(Host::Name) if ice.is_some() => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            Some(Host::Name) => return Err(bad("c= address")),
            None => return Err(bad("no connection address")),
        };
        let mut codecs = Vec::new();
        let mut dtmf = Vec::new();
        for payload_type in formats {
            let encoding = self.rtpmap.iter().find(|(pt, _)| *pt == payload_type);
            let known = match encoding {
                Some((_, encoding)) => {
                    let mut parts = encoding.split('/');
                    let name = parts.next().unwrap_or_default().trim();
                    if name.eq_ignore_ascii_case("telephone-event") {
                        let clock = parts.next().and_then(|c| c.trim().parse().ok());
                        dtmf.push(DtmfFormat {
                            payload_type,
                            clock_rate: clock.unwrap_or(DEFAULT_CLOCK_RATE),
                        });
                        continue;
                    }
                    Codec::from_name(name)
                }
                None => Codec::from_payload_type(payload_type),
            };
            codecs.extend(known.map(|codec| (payload_type, codec)));
        }
        Ok(AudioSdp {
            addr,
            port,
            codecs,
            dtmf,
            // The line of the media wins over that of the session; none means both ways (RFC 8866
            // section 6.7).
            direction: self
                .media_direction
                .or(self.session_direction)
                .unwrap_or(Direction::SendRecv),
            profile,
            rtcp_port: self.rtcp_port,
            rtcp_mux: self.rtcp_mux,
            cryptos: self.cryptos,
            dtls,
            ice,
            others: self.others,
        })
    }
}
