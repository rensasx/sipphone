//! What we send: microphone frames as RTP packets, and digits as RTP events or audio tones.

use std::collections::VecDeque;
use std::ops::RangeInclusive;

use super::PayloadTypes;
use crate::line::Codec;
use crate::media::audio::codec::{self, Encoder};
use crate::media::audio::tones;
use crate::media::rtp::PTIME_MS;
use crate::media::rtp::{DtmfEvent, Packet};

/// Interval ticks a digit is held (RFC 4733 recommends ≥ 40 ms; 100 ms is reliable on PBXs).
const DTMF_TICKS: u32 = 5;
/// The final "end" packet is sent three times (RFC 4733 §2.5.1.4).
const DTMF_END_REPEATS: u32 = 3;
/// Quiet ticks between two digits, so a repeated digit is heard as two.
const DTMF_GAP_TICKS: u32 = 2;
const DTMF_VOLUME: u8 = 10;
/// Payload types without a fixed meaning (RFC 3551 section 6).
const DYNAMIC_TYPES: RangeInclusive<u8> = 96..=127;

fn random_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish() as u32
}

/// The digit being sent as RTP events.
struct Event {
    code: u8,
    ticks: u32,
    timestamp: u32,
}

/// Digits waiting for their turn, with a pause after each one.
struct Digits<T> {
    queue: VecDeque<char>,
    current: Option<T>,
    gap: u32,
}

impl<T> Digits<T> {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            current: None,
            gap: 0,
        }
    }

    /// The digit to start now, if nothing else is being sent.
    fn next(&mut self) -> Option<char> {
        self.gap = self.gap.saturating_sub(1);
        (self.current.is_none() && self.gap == 0)
            .then(|| self.queue.pop_front())
            .flatten()
    }

    fn finish(&mut self) {
        self.current = None;
        self.gap = DTMF_GAP_TICKS;
    }
}

pub(super) struct Outgoing {
    codec: Codec,
    encoder: Box<dyn Encoder>,
    ssrc: u32,
    seq: u16,
    timestamp: u32,
    /// No audio packet has been sent yet; the first one carries the RTP marker.
    first: bool,
    events: Digits<Event>,
    /// The tone being played and how many ticks it has sounded.
    tones: Digits<(char, u32)>,
}

impl Outgoing {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            encoder: codec::encoder(codec),
            ssrc: random_u32(),
            seq: random_u32() as u16,
            timestamp: random_u32(),
            first: true,
            events: Digits::new(),
            tones: Digits::new(),
        }
    }

    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }

    /// What the far end reports of our packets.
    pub fn set_loss(&mut self, permille: u16) {
        self.encoder.set_loss(permille);
    }

    pub fn queue_event(&mut self, digit: char) {
        self.events.queue.push_back(digit);
    }

    pub fn queue_tone(&mut self, digit: char) {
        self.tones.queue.push_back(digit);
    }

    /// Replaces the frame with the tone of the digit being played, if any.
    pub fn play_tone(&mut self, samples: &mut [i16]) {
        if let Some(digit) = self.tones.next() {
            self.tones.current = Some((digit, 0));
        }
        let Some((digit, ticks)) = &mut self.tones.current else {
            return;
        };
        if let Some(pair) = tones::frequencies(*digit) {
            let start = *ticks as usize * samples.len();
            tones::fill(samples, start, self.codec.sample_rate(), pair);
        }
        *ticks += 1;
        if *ticks >= DTMF_TICKS {
            self.tones.finish();
        }
    }

    /// The packet of this tick: a digit that is being sent, otherwise the frame.
    pub fn next_packet(&mut self, samples: &[i16], types: PayloadTypes) -> Packet {
        if let Some(code) = self.events.next().and_then(DtmfEvent::code_of) {
            self.events.current = Some(Event {
                code,
                ticks: 0,
                timestamp: self.timestamp,
            });
        }
        let packet = match self.next_event_packet(types) {
            Some(packet) => packet,
            None => Packet {
                marker: std::mem::take(&mut self.first),
                payload_type: types.audio,
                seq: self.seq,
                timestamp: self.timestamp,
                ssrc: self.ssrc,
                payload: self.encoder.encode(samples),
            },
        };
        self.seq = self.seq.wrapping_add(1);
        packet
    }

    /// A packet without content that only keeps the NAT open: the far end ignores its payload type,
    /// because nobody agreed on it (RFC 6263 section 4.6).
    pub fn filler(&mut self, types: PayloadTypes) -> Packet {
        let packet = Packet {
            marker: false,
            payload_type: DYNAMIC_TYPES
                .rev()
                .find(|payload_type| !types.contains(*payload_type))
                .unwrap_or(*DYNAMIC_TYPES.end()),
            seq: self.seq,
            timestamp: self.timestamp,
            ssrc: self.ssrc,
            payload: Vec::new(),
        };
        self.seq = self.seq.wrapping_add(1);
        packet
    }

    fn next_event_packet(&mut self, types: PayloadTypes) -> Option<Packet> {
        let event = self.events.current.as_mut()?;
        let end = event.ticks >= DTMF_TICKS;
        let held = if end { DTMF_TICKS } else { event.ticks + 1 };
        let (payload_type, step) = match types.dtmf {
            Some(dtmf) => (dtmf.payload_type, dtmf.clock_rate * PTIME_MS / 1000),
            None => (types.audio, self.codec.timestamp_step()),
        };
        let payload = DtmfEvent {
            event: event.code,
            end,
            volume: DTMF_VOLUME,
            duration: (held * step) as u16,
        };
        let packet = Packet {
            marker: event.ticks == 0,
            payload_type,
            seq: self.seq,
            timestamp: event.timestamp,
            ssrc: self.ssrc,
            payload: payload.encode(),
        };
        event.ticks += 1;
        if event.ticks >= DTMF_TICKS + DTMF_END_REPEATS {
            self.events.finish();
        }
        Some(packet)
    }

    /// Time goes on whether or not a packet was sent.
    pub fn advance(&mut self) {
        self.timestamp = self.timestamp.wrapping_add(self.codec.timestamp_step());
    }
}
