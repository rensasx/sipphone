//! What the far end sends: loss and jitter bookkeeping, and turning packets into sound.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::Instant;

use super::MediaStats;
use super::statistics::permille;
use crate::contract::{BufferStatistics, ReceivedStatistics};
use crate::line::Codec;
use crate::media::audio::codec::{self, Decoder};
use crate::media::rtp::{JitterBuffer, MIN_JITTER_DEPTH, PTIME_MS, Packet, Playout, Plc, RxStats};

pub(super) struct Incoming {
    codec: Codec,
    decoder: Box<dyn Decoder>,
    jitter: JitterBuffer,
    plc: Plc,
    /// Read by the RTCP reports.
    pub rx_stats: RxStats,
    started: Instant,
    last_packet: Option<Instant>,
    longest_silence: Duration,
    max_jitter_ms: f64,
    concealed: u64,
}

impl Incoming {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            decoder: codec::decoder(codec),
            jitter: JitterBuffer::new(MIN_JITTER_DEPTH),
            plc: Plc::default(),
            rx_stats: RxStats::default(),
            started: Instant::now(),
            last_packet: None,
            longest_silence: Duration::ZERO,
            max_jitter_ms: 0.0,
            concealed: 0,
        }
    }

    /// Counts a packet that arrived. Digits and audio share one sequence space, so both count
    /// for loss.
    pub fn count(&mut self, packet: &Packet, is_audio: bool, stats: &MediaStats) {
        let now = Instant::now();
        if let Some(previous) = self.last_packet.replace(now) {
            self.longest_silence = self.longest_silence.max(now.duration_since(previous));
        }
        let clock_rate = u128::from(self.codec.clock_rate());
        let ticks = self.started.elapsed().as_micros() * clock_rate / 1_000_000;
        self.rx_stats.update(
            (packet.ssrc, is_audio),
            packet.seq,
            packet.timestamp,
            ticks as u32,
        );
        let (expected, lost) = (self.rx_stats.expected(), self.rx_stats.lost());
        stats.packets_expected.store(expected, Ordering::Relaxed);
        stats.packets_lost_in_network.store(lost, Ordering::Relaxed);
    }

    /// Queues an audio packet for playing.
    pub fn queue(&mut self, packet: Packet, stats: &MediaStats) {
        let jitter_ms = self.rx_stats.jitter_ms(self.codec.clock_rate());
        self.max_jitter_ms = self.max_jitter_ms.max(jitter_ms);
        stats.packets_received.fetch_add(1, Ordering::Relaxed);
        stats
            .jitter_us
            .store((jitter_ms * 1000.0) as u64, Ordering::Relaxed);
        self.jitter.adapt(jitter_ms);
        self.jitter.push(packet.seq, packet.payload);
    }

    /// The stream as it arrived; the byte counts and recent values are the caller's to add.
    pub fn statistics(&self, now: Instant) -> ReceivedStatistics {
        let rx = &self.rx_stats;
        let silent_for = self.last_packet.map(|at| now.duration_since(at));
        ReceivedStatistics {
            packets: rx.received(),
            ssrc: (rx.received() > 0).then(|| rx.ssrc()),
            lost: rx.lost(),
            lost_permille: permille(rx.lost(), rx.expected()),
            out_of_order: rx.out_of_order(),
            stream_changes: rx.stream_changes(),
            jitter: millis(rx.jitter_ms(self.codec.clock_rate())),
            max_jitter: millis(self.max_jitter_ms),
            silent_for,
            longest_silence: self.longest_silence.max(silent_for.unwrap_or_default()),
            ..ReceivedStatistics::default()
        }
    }

    pub fn buffer_statistics(&self) -> BufferStatistics {
        let counters = self.jitter.counters();
        BufferStatistics {
            buffered: packets_time(self.jitter.queued()),
            target: packets_time(self.jitter.depth()),
            concealed: self.concealed,
            late: counters.late,
            duplicates: counters.duplicates,
            overflowed: counters.overflowed,
            restarts: counters.restarts,
        }
    }

    /// The next frame to play; `None` when the far end sends nothing.
    pub fn next_frame(&mut self, stats: &MediaStats) -> Option<Vec<i16>> {
        match self.jitter.pop() {
            Playout::Packet(payload) => {
                let pcm = self.decoder.decode(&payload);
                self.plc.record(&pcm);
                Some(pcm)
            }
            Playout::Lost => {
                stats.packets_lost.fetch_add(1, Ordering::Relaxed);
                self.concealed += 1;
                let restored = self.decoder.conceal(self.jitter.peek());
                Some(restored.unwrap_or_else(|| self.plc.conceal(self.codec.samples_per_packet())))
            }
            Playout::Empty => None,
        }
    }
}

fn millis(ms: f64) -> Duration {
    Duration::from_micros((ms * 1000.0) as u64)
}

/// How much sound this many packets hold.
fn packets_time(packets: usize) -> Duration {
    Duration::from_millis(packets as u64 * u64::from(PTIME_MS))
}
