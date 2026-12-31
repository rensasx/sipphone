//! Opus (RFC 6716) over RTP (RFC 7587): mono speech at 48 kHz, with in-band error correction.

use ropus::{Application, Bitrate, Channels, DecodeMode, InbandFec, Signal};

use super::{Decoder, Encoder};

const SAMPLE_RATE: u32 = 48_000;
/// Full-band speech; less than half of what G.711 and G.722 take.
const BITRATE: u32 = 32_000;
/// Largest Opus packet (RFC 6716 section 3.4 allows 1275 bytes per frame).
const MAX_PACKET: usize = 1275;
/// Longest packet: 120 ms.
const MAX_SAMPLES: usize = 5760;
/// One 20 ms packet.
const FRAME_SAMPLES: usize = 960;
/// Loss the encoder prepares for, in percent. Without any it would send no redundancy at all, and
/// the far end reports a loss only after it has happened.
const MIN_LOSS: u16 = 5;
const MAX_LOSS: u16 = 30;

pub fn encoder() -> Box<dyn Encoder> {
    Box::new(OpusEncoder::new())
}

pub fn decoder() -> Box<dyn Decoder> {
    Box::new(OpusDecoder::new())
}

struct OpusEncoder {
    /// `None` when the encoder refused our fixed settings, which no input can cause.
    inner: Option<ropus::Encoder>,
    loss: u16,
}

impl OpusEncoder {
    fn new() -> Self {
        let inner = ropus::Encoder::builder(SAMPLE_RATE, Channels::Mono, Application::Voip)
            .bitrate(Bitrate::Bits(BITRATE))
            .signal(Signal::Voice)
            .inband_fec(InbandFec::Enabled)
            .packet_loss_perc(MIN_LOSS as u8)
            .build()
            .inspect_err(|err| tracing::error!(%err, "the Opus encoder did not start"))
            .ok();
        Self {
            inner,
            loss: MIN_LOSS,
        }
    }
}

impl Encoder for OpusEncoder {
    /// One 20 ms frame; empty when it cannot be encoded.
    fn encode(&mut self, pcm: &[i16]) -> Vec<u8> {
        let mut packet = vec![0u8; MAX_PACKET];
        let encoded = self.inner.as_mut().map(|e| e.encode(pcm, &mut packet));
        match encoded {
            Some(Ok(len)) => packet.truncate(len),
            Some(Err(err)) => {
                tracing::warn!(%err, "an Opus frame was not encoded");
                packet.clear();
            }
            None => packet.clear(),
        }
        packet
    }

    fn set_loss(&mut self, permille: u16) {
        let percent = permille.div_ceil(10).clamp(MIN_LOSS, MAX_LOSS);
        if percent == self.loss {
            return;
        }
        self.loss = percent;
        if let Some(encoder) = &mut self.inner
            && let Err(err) = encoder.set_packet_loss_perc(percent as u8)
        {
            tracing::warn!(%err, "the Opus error correction was not adjusted");
        }
    }
}

struct OpusDecoder {
    inner: Option<ropus::Decoder>,
}

impl OpusDecoder {
    fn new() -> Self {
        let inner = ropus::Decoder::new(SAMPLE_RATE, Channels::Mono)
            .inspect_err(|err| tracing::error!(%err, "the Opus decoder did not start"))
            .ok();
        Self { inner }
    }

    fn run(&mut self, packet: &[u8], room: usize, mode: DecodeMode) -> Option<Vec<i16>> {
        let mut pcm = vec![0i16; room];
        let len = self
            .inner
            .as_mut()?
            .decode(packet, &mut pcm, mode)
            .inspect_err(|err| tracing::debug!(%err, "a broken Opus packet"))
            .ok()?;
        pcm.truncate(len);
        Some(pcm)
    }

    /// The sound of a lost packet, from the copy in the packet after it or by guessing on.
    fn restored(&mut self, next: Option<&[u8]>) -> Vec<i16> {
        next.filter(|packet| !packet.is_empty())
            .and_then(|packet| self.run(packet, FRAME_SAMPLES, DecodeMode::Fec))
            .or_else(|| self.run(&[], FRAME_SAMPLES, DecodeMode::Normal))
            .unwrap_or_else(|| vec![0; FRAME_SAMPLES])
    }
}

impl Decoder for OpusDecoder {
    /// The sound of a packet; one that is broken counts as lost.
    fn decode(&mut self, packet: &[u8]) -> Vec<i16> {
        if packet.is_empty() {
            return self.restored(None);
        }
        self.run(packet, MAX_SAMPLES, DecodeMode::Normal)
            .unwrap_or_else(|| self.restored(None))
    }

    fn conceal(&mut self, next: Option<&[u8]>) -> Option<Vec<i16>> {
        Some(self.restored(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Speech-like: a buzz with a changing pitch.
    fn voice(frame: usize) -> Vec<i16> {
        (0..FRAME_SAMPLES)
            .map(|i| {
                let t = (frame * FRAME_SAMPLES + i) as f32 / SAMPLE_RATE as f32;
                let pitch = 140.0 + 40.0 * (t * 9.0).sin();
                let tone = |n: f32| (t * pitch * n * std::f32::consts::TAU).sin() / n;
                ((tone(1.0) + tone(2.0) + tone(3.0) + tone(5.0)) * 5_000.0) as i16
            })
            .collect()
    }

    fn error(a: &[i16], b: &[i16]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
            .sum()
    }

    #[test]
    fn a_lost_packet_is_restored_from_the_next_one() {
        let mut encoder = OpusEncoder::new();
        encoder.set_loss(300);
        let packets: Vec<Vec<u8>> = (0..40).map(|i| encoder.encode(&voice(i))).collect();
        let (mut whole, mut corrected, mut guessed) =
            (OpusDecoder::new(), OpusDecoder::new(), OpusDecoder::new());
        let (mut with_copy, mut without) = (0.0, 0.0);
        for (i, packet) in packets.iter().enumerate() {
            let original = whole.decode(packet);
            assert_eq!(original.len(), FRAME_SAMPLES);
            if i % 5 == 4 && i + 1 < packets.len() {
                with_copy += error(&original, &corrected.restored(Some(&packets[i + 1])));
                without += error(&original, &guessed.restored(None));
            } else {
                corrected.decode(packet);
                guessed.decode(packet);
            }
        }
        assert!(with_copy < without / 2.0, "{with_copy} against {without}");
    }

    #[test]
    fn garbage_from_the_network_is_silence_or_noise_but_never_a_crash() {
        let mut decoder = OpusDecoder::new();
        let mut seed = 7u32;
        for len in (0..600).chain([1275, 1500]) {
            let packet: Vec<u8> = (0..len)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            assert!(decoder.decode(&packet).len() <= MAX_SAMPLES);
            assert_eq!(decoder.restored(Some(&packet)).len(), FRAME_SAMPLES);
        }
    }

    #[test]
    fn a_packet_is_far_smaller_than_g711() {
        let mut encoder = OpusEncoder::new();
        let bytes: usize = (0..50).map(|i| encoder.encode(&voice(i)).len()).sum();
        assert!((1_000..6_000).contains(&bytes), "{bytes} bytes a second");
    }
}
