//! What a codec is called in RTP and in the SDP: payload type, name, clock and parameters.

use crate::line::Codec;

/// RTP packetisation interval (RFC 3551 default) in milliseconds.
pub const PTIME_MS: u32 = 20;

/// Payload types from here on mean what the SDP says (RFC 3551 section 6).
const FIRST_DYNAMIC_PAYLOAD_TYPE: u8 = 96;

impl Codec {
    /// RTP payload type we offer: the static one of RFC 3551 table 4, or a dynamic one.
    pub const fn payload_type(self) -> u8 {
        match self {
            Codec::Pcmu => 0,
            Codec::Pcma => 8,
            Codec::G722 => 9,
            Codec::Opus => 111,
        }
    }

    /// Encoding name used in `a=rtpmap`.
    pub const fn name(self) -> &'static str {
        match self {
            Codec::Pcmu => "PCMU",
            Codec::Pcma => "PCMA",
            Codec::G722 => "G722",
            Codec::Opus => "opus",
        }
    }

    /// The encoding in `a=rtpmap`. RFC 7587 section 7 fixes Opus to 48000/2, also for mono.
    pub fn rtpmap(self) -> String {
        let channels = if self == Codec::Opus { "/2" } else { "" };
        format!("{}/{}{channels}", self.name(), self.clock_rate())
    }

    /// Our `a=fmtp` parameters.
    pub const fn fmtp(self) -> Option<&'static str> {
        match self {
            Codec::Opus => Some("minptime=10;useinbandfec=1"),
            Codec::G722 | Codec::Pcmu | Codec::Pcma => None,
        }
    }

    /// RTP timestamp clock in Hz. G.722 keeps 8000 for historical reasons (RFC 3551 §4.5.2).
    pub const fn clock_rate(self) -> u32 {
        match self {
            Codec::Opus => 48_000,
            Codec::G722 | Codec::Pcmu | Codec::Pcma => 8000,
        }
    }

    /// RTP timestamp increment of one packet.
    pub const fn timestamp_step(self) -> u32 {
        self.clock_rate() * PTIME_MS / 1000
    }

    /// The codec of a payload type that comes without `a=rtpmap`; only the static ones may.
    pub fn from_payload_type(pt: u8) -> Option<Codec> {
        Codec::ALL
            .into_iter()
            .find(|c| c.payload_type() == pt && pt < FIRST_DYNAMIC_PAYLOAD_TYPE)
    }

    pub fn from_name(name: &str) -> Option<Codec> {
        Codec::ALL
            .into_iter()
            .find(|c| c.name().eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_payload_types_match_rfc_3551() {
        assert_eq!(Codec::Pcmu.payload_type(), 0);
        assert_eq!(Codec::Pcma.payload_type(), 8);
        assert_eq!(Codec::G722.payload_type(), 9);
        assert_eq!(Codec::from_payload_type(9), Some(Codec::G722));
        assert_eq!(Codec::from_payload_type(101), None);
        assert_eq!(
            Codec::from_payload_type(111),
            None,
            "a dynamic one says nothing"
        );
        assert_eq!(Codec::from_name("OPUS"), Some(Codec::Opus));
        assert_eq!(Codec::from_name("pcma"), Some(Codec::Pcma));
    }

    #[test]
    fn every_codec_is_written_as_its_rfc_wants() {
        let written = Codec::ALL.map(|codec| (codec, codec.rtpmap(), codec.timestamp_step()));
        for (codec, rtpmap, step) in written {
            let expected = match codec {
                Codec::Pcmu => ("PCMU/8000", 160),
                Codec::Pcma => ("PCMA/8000", 160),
                // RFC 3551 section 4.5.2: 8000, although the sound has 16 kHz.
                Codec::G722 => ("G722/8000", 160),
                // RFC 7587 section 7: always two channels.
                Codec::Opus => ("opus/48000/2", 960),
            };
            assert_eq!((rtpmap.as_str(), step), expected);
        }
    }
}
