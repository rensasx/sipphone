//! RTP packets (RFC 3550 §5.1), RFC 4733 DTMF events and a reordering jitter buffer.

use std::collections::BTreeMap;

mod payload;
mod plc;
pub mod socket;
pub use payload::PTIME_MS;
pub use plc::Plc;

const RTP_VERSION: u8 = 2;
const HEADER_LEN: usize = 12;

/// One parsed RTP packet; padding, CSRC list and header extension are already stripped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub marker: bool,
    pub payload_type: u8,
    pub seq: u16,
    pub timestamp: u32,
    pub ssrc: u32,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.push(RTP_VERSION << 6);
        out.push(u8::from(self.marker) << 7 | (self.payload_type & 0x7f));
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.extend_from_slice(&self.timestamp.to_be_bytes());
        out.extend_from_slice(&self.ssrc.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    /// Returns `None` for anything that is not a well-formed RTP v2 packet
    /// (RTCP and STUN datagrams on the same port end up here too).
    pub fn parse(data: &[u8]) -> Option<Packet> {
        if data.len() < HEADER_LEN || data[0] >> 6 != RTP_VERSION {
            return None;
        }
        let padding = data[0] & 0x20 != 0;
        let extension = data[0] & 0x10 != 0;
        let csrc = usize::from(data[0] & 0x0f);
        let mut start = HEADER_LEN + csrc * 4;
        if extension {
            let words = data.get(start + 2..start + 4)?;
            start += 4 + usize::from(u16::from_be_bytes([words[0], words[1]])) * 4;
        }
        let mut end = data.len();
        if padding {
            end = end.checked_sub(usize::from(*data.last()?))?;
        }
        if start > end {
            return None;
        }
        Some(Packet {
            marker: data[1] & 0x80 != 0,
            payload_type: data[1] & 0x7f,
            seq: u16::from_be_bytes([data[2], data[3]]),
            timestamp: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
            ssrc: u32::from_be_bytes([data[8], data[9], data[10], data[11]]),
            payload: data[start..end].to_vec(),
        })
    }
}

/// How telephone events are marked in the stream: agreed in the SDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtmfFormat {
    pub payload_type: u8,
    /// Ticks per second of the event durations.
    pub clock_rate: u32,
}

/// RFC 4733 §2.3 telephone-event payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtmfEvent {
    pub event: u8,
    pub end: bool,
    pub volume: u8,
    /// Duration so far in RTP clock ticks.
    pub duration: u16,
}

impl DtmfEvent {
    /// Event code of a keypad character (RFC 4733 table 3).
    pub fn code_of(digit: char) -> Option<u8> {
        match digit {
            '0'..='9' => Some(digit as u8 - b'0'),
            '*' => Some(10),
            '#' => Some(11),
            'A'..='D' => Some(12 + digit as u8 - b'A'),
            'a'..='d' => Some(12 + digit as u8 - b'a'),
            _ => None,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![self.event, u8::from(self.end) << 7 | (self.volume & 0x3f)];
        out.extend_from_slice(&self.duration.to_be_bytes());
        out
    }

    #[cfg(test)]
    pub fn parse(payload: &[u8]) -> Option<DtmfEvent> {
        let p: &[u8; 4] = payload.get(..4)?.try_into().ok()?;
        Some(DtmfEvent {
            event: p[0],
            end: p[1] & 0x80 != 0,
            volume: p[1] & 0x3f,
            duration: u16::from_be_bytes([p[2], p[3]]),
        })
    }
}

/// The most the delay of a packet is believed to change, in clock ticks: 2 s at 48 kHz, 12 s at
/// 8 kHz. Beyond it the far end has started its timestamps anew in the same stream, as a PBX may do
/// when it connects the call to another source.
const MAX_DELAY_CHANGE: u32 = 96_000;

/// Receive statistics of one RTP stream: loss (RFC 3550 appendix A.3) and interarrival jitter
/// (appendix A.8).
#[derive(Debug, Default)]
pub struct RxStats {
    /// Stream being counted; a new SSRC (the far end re-bridged the call) starts a fresh run.
    ssrc: u32,
    /// Totals of the earlier streams of this call.
    earlier_expected: u64,
    earlier_received: u64,
    received: u64,
    base_seq: u16,
    max_seq: u16,
    /// Sequence number wraps so far, already shifted into the high 16 bits.
    cycles: u64,
    /// Arrival time minus RTP timestamp of the previous packet, in clock ticks (wrapping).
    transit: Option<u32>,
    /// Smoothed jitter in clock ticks.
    jitter: f64,
    /// Packets that came after a newer one, over all streams.
    out_of_order: u64,
    /// Streams before the current one.
    earlier_streams: u64,
}

impl RxStats {
    /// Counts one packet. `arrival_ticks` is when it came, on the codec's RTP clock.
    pub fn update(
        &mut self,
        (ssrc, audio): (u32, bool),
        seq: u16,
        timestamp: u32,
        arrival_ticks: u32,
    ) {
        if self.received > 0 && ssrc != self.ssrc {
            // A new stream has its own random sequence numbers and timestamps: comparing them
            // with the old one would show a huge loss and jitter that never happened.
            self.earlier_expected += self.run_expected();
            self.earlier_received += self.received;
            *self = Self {
                earlier_expected: self.earlier_expected,
                earlier_received: self.earlier_received,
                out_of_order: self.out_of_order,
                earlier_streams: self.earlier_streams + 1,
                ..Self::default()
            };
        }
        if self.received == 0 {
            self.ssrc = ssrc;
            self.base_seq = seq;
            self.max_seq = seq;
        } else if seq.wrapping_sub(self.max_seq) < 0x8000 {
            if seq < self.max_seq {
                self.cycles += 1 << 16;
            }
            self.max_seq = seq;
        } else {
            self.out_of_order += 1;
        }
        self.received += 1;
        if !audio {
            // Digit packets repeat one timestamp, which says nothing about network jitter.
            return;
        }
        let transit = arrival_ticks.wrapping_sub(timestamp);
        if let Some(previous) = self.transit {
            let change = (transit.wrapping_sub(previous) as i32).unsigned_abs();
            if change <= MAX_DELAY_CHANGE {
                self.jitter += (f64::from(change) - self.jitter) / 16.0;
            }
        }
        self.transit = Some(transit);
    }

    pub fn received(&self) -> u64 {
        self.earlier_received + self.received
    }

    fn run_expected(&self) -> u64 {
        if self.received == 0 {
            return 0;
        }
        self.cycles + u64::from(self.max_seq) - u64::from(self.base_seq) + 1
    }

    /// Packets that should have arrived, judging by the sequence numbers.
    pub fn expected(&self) -> u64 {
        self.earlier_expected + self.run_expected()
    }

    /// Packets that never arrived (late ones count as arrived).
    pub fn lost(&self) -> u64 {
        self.expected().saturating_sub(self.received())
    }

    pub fn out_of_order(&self) -> u64 {
        self.out_of_order
    }

    pub fn stream_changes(&self) -> u64 {
        self.earlier_streams
    }

    /// SSRC of the stream being counted.
    pub fn ssrc(&self) -> u32 {
        self.ssrc
    }

    /// Highest sequence number received, with the wrap count above it (RFC 3550 A.3).
    pub fn extended_max_seq(&self) -> u32 {
        (self.cycles as u32) | u32::from(self.max_seq)
    }

    /// Interarrival jitter in clock ticks, as RTCP reports it.
    pub fn jitter_ticks(&self) -> u32 {
        self.jitter as u32
    }

    pub fn jitter_ms(&self, clock_rate: u32) -> f64 {
        self.jitter * 1000.0 / f64::from(clock_rate.max(1))
    }
}

/// What the playout clock gets for one 20 ms tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playout {
    /// The next packet in sequence.
    Packet(Vec<u8>),
    /// A packet was lost: conceal (the caller repeats or fades the last frame).
    Lost,
    /// Nothing to play yet (start of the stream or the sender paused).
    Empty,
}

/// Bounds and hysteresis for the adaptive jitter buffer (in 20 ms packets).
pub const MIN_JITTER_DEPTH: usize = 2;
pub const MAX_JITTER_DEPTH: usize = 10;
const JITTER_SHRINK_HOLD: u32 = 50;
const PACKET_MS: f64 = 20.0;

/// Reorders by sequence number and releases one packet per playout tick, after
/// `depth` packets have been collected to absorb network jitter.
#[derive(Debug)]
pub struct JitterBuffer {
    depth: usize,
    /// Consecutive low-jitter observations below `self.depth` before shrinking.
    low_jitter_streak: u32,
    /// Extended (32-bit) sequence number of the next packet to release.
    next: Option<u32>,
    highest: u32,
    queue: BTreeMap<u32, Vec<u8>>,
    counters: BufferCounters,
}

/// Packets the jitter buffer did not play.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BufferCounters {
    pub late: u64,
    pub duplicates: u64,
    pub overflowed: u64,
    pub restarts: u64,
}

/// Packets further than this behind or ahead of the playout point restart the stream.
const RESYNC_DISTANCE: u32 = 200;

impl JitterBuffer {
    pub fn new(depth: usize) -> Self {
        Self {
            depth: depth.max(1),
            low_jitter_streak: 0,
            next: None,
            highest: 0,
            queue: BTreeMap::new(),
            counters: BufferCounters::default(),
        }
    }

    pub fn counters(&self) -> BufferCounters {
        self.counters
    }

    /// Packets waiting to be played.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Current target buffering depth in packets.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Adjusts the target depth to absorb `jitter_ms`: grows immediately, shrinks after sustained calm.
    pub fn adapt(&mut self, jitter_ms: f64) {
        let target = ((jitter_ms * 2.0 / PACKET_MS).ceil() as usize + 1)
            .clamp(MIN_JITTER_DEPTH, MAX_JITTER_DEPTH);
        if target > self.depth {
            self.depth = target;
            self.low_jitter_streak = 0;
        } else if target < self.depth {
            self.low_jitter_streak = self.low_jitter_streak.saturating_add(1);
            if self.low_jitter_streak >= JITTER_SHRINK_HOLD {
                self.depth = self.depth.saturating_sub(1).max(MIN_JITTER_DEPTH);
                self.low_jitter_streak = 0;
            }
        } else {
            self.low_jitter_streak = 0;
        }
    }

    pub fn push(&mut self, seq: u16, payload: Vec<u8>) {
        let ext = match self.next {
            None => u32::from(seq),
            Some(_) => self.extend(seq),
        };
        match self.next {
            None => {
                self.next = Some(ext);
                self.highest = ext;
            }
            Some(next) if ext.abs_diff(next) > RESYNC_DISTANCE => {
                self.counters.restarts += 1;
                self.queue.clear();
                self.next = Some(ext);
                self.highest = ext;
            }
            Some(next) if ext < next => {
                // Too late: already played or skipped.
                self.counters.late += 1;
                return;
            }
            Some(_) => self.highest = self.highest.max(ext),
        }
        if self.queue.insert(ext, payload).is_some() {
            self.counters.duplicates += 1;
        }
        while self.queue.len() > MAX_JITTER_DEPTH + 4 {
            if let Some((&oldest, _)) = self.queue.first_key_value() {
                self.queue.remove(&oldest);
                self.counters.overflowed += 1;
                self.next = Some(oldest + 1);
            }
        }
    }

    /// Extends a 16-bit sequence number to the 32-bit value closest to `highest`.
    fn extend(&self, seq: u16) -> u32 {
        let base = self.highest & !0xffff;
        [
            base.wrapping_sub(0x1_0000),
            base,
            base.wrapping_add(0x1_0000),
        ]
        .into_iter()
        .map(|b| b.wrapping_add(u32::from(seq)))
        .min_by_key(|c| c.abs_diff(self.highest))
        .unwrap_or(u32::from(seq))
    }

    /// The packet that is played next, if it has arrived. After [`Playout::Lost`] it is the one
    /// behind the gap.
    pub fn peek(&self) -> Option<&[u8]> {
        self.queue.get(&self.next?).map(Vec::as_slice)
    }

    pub fn pop(&mut self) -> Playout {
        let Some(next) = self.next else {
            return Playout::Empty;
        };
        if let Some(payload) = self.queue.remove(&next) {
            self.next = Some(next + 1);
            return Playout::Packet(payload);
        }
        // Wait for the buffer to fill at stream start and after a pause.
        if self.queue.len() < self.depth {
            return Playout::Empty;
        }
        self.next = Some(next + 1);
        Playout::Lost
    }
}

#[cfg(test)]
mod tests;
