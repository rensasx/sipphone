//! The codecs themselves: Opus (full band, 48 kHz), G.722 (wideband, 16 kHz) and G.711 (PCMU/PCMA,
//! 8 kHz). All of them are Rust code; none needs a C compiler. Each has a file of its own with
//! `encoder` and `decoder`; only this one knows them all. Their names and payload types are in
//! `media/rtp/payload.rs`.

mod g711;
mod g722;
mod opus;

use crate::line::Codec;
use crate::media::rtp::PTIME_MS;

/// Turns sound into payloads; it remembers what came before.
pub trait Encoder: Send {
    /// Encodes PCM at the codec's `sample_rate` into one RTP payload.
    fn encode(&mut self, pcm: &[i16]) -> Vec<u8>;

    /// The far end reports this share of our packets as lost. A codec that can adds as much
    /// redundancy.
    fn set_loss(&mut self, _permille: u16) {}
}

/// Turns payloads into sound; it remembers what came before.
pub trait Decoder: Send {
    /// Decodes one RTP payload to PCM at the codec's `sample_rate`.
    fn decode(&mut self, payload: &[u8]) -> Vec<i16>;

    /// The sound of a lost packet, if the codec can restore it itself. `next` is the packet after
    /// it when that has already arrived: Opus carries a copy of the previous one in it.
    fn conceal(&mut self, _next: Option<&[u8]>) -> Option<Vec<i16>> {
        None
    }
}

pub fn encoder(codec: Codec) -> Box<dyn Encoder> {
    match codec {
        Codec::Pcmu => g711::encoder(g711::Law::Mu),
        Codec::Pcma => g711::encoder(g711::Law::A),
        Codec::G722 => g722::encoder(),
        Codec::Opus => opus::encoder(),
    }
}

pub fn decoder(codec: Codec) -> Box<dyn Decoder> {
    match codec {
        Codec::Pcmu => g711::decoder(g711::Law::Mu),
        Codec::Pcma => g711::decoder(g711::Law::A),
        Codec::G722 => g722::decoder(),
        Codec::Opus => opus::decoder(),
    }
}

impl Codec {
    /// Sampling rate of the PCM this codec consumes and produces.
    pub const fn sample_rate(self) -> u32 {
        match self {
            Codec::Opus => 48_000,
            Codec::G722 => 16_000,
            Codec::Pcmu | Codec::Pcma => 8000,
        }
    }

    /// PCM samples in one `PTIME_MS` packet.
    pub const fn samples_per_packet(self) -> usize {
        (self.sample_rate() * PTIME_MS / 1000) as usize
    }
}

#[cfg(test)]
mod tests;
