//! Collects everything a session can say about itself into one [`MediaStatistics`]. The parts
//! count what they see; this file adds what only shows over time (rates, extremes, peaks).

use std::time::Duration;

use tokio::time::Instant;

use super::PayloadTypes;
use super::incoming::Incoming;
use super::outgoing::Outgoing;
use super::wire::Wire;
use crate::contract::{
    AudioStatistics, MediaPath, MediaStatistics, ReportStatistics, SentStatistics,
};
use crate::line::Codec;
use crate::media::rtcp::Feedback;
use crate::media::rtp::PTIME_MS;

/// `part` of `whole` in tenths of a percent.
pub(super) fn permille(part: u64, whole: u64) -> u16 {
    part.saturating_mul(1000)
        .checked_div(whole)
        .map_or(0, |share| share.min(1000) as u16)
}

fn bits_per_sec(bytes: u64, over: Duration) -> u64 {
    let bits = u128::from(bytes) * 8 * 1_000_000;
    bits.checked_div(over.as_micros())
        .map_or(0, |rate| rate.min(u128::from(u64::MAX)) as u64)
}

/// The totals at the previous report; "recent" values are the difference.
struct Mark {
    at: Instant,
    sent_bytes: u64,
    received_bytes: u64,
    expected: u64,
    lost: u64,
}

pub(super) struct Meter {
    mark: Mark,
    audio: AudioStatistics,
    reports_sent: u64,
    reports_received: u64,
    last_report: Option<Instant>,
    round_trips: Option<(Duration, Duration)>,
    feedback: Feedback,
}

impl Meter {
    pub fn new() -> Self {
        Self {
            mark: Mark {
                at: Instant::now(),
                sent_bytes: 0,
                received_bytes: 0,
                expected: 0,
                lost: 0,
            },
            audio: AudioStatistics::default(),
            reports_sent: 0,
            reports_received: 0,
            last_report: None,
            round_trips: None,
            feedback: Feedback::default(),
        }
    }

    pub fn microphone_gap(&mut self) {
        self.audio.microphone_gaps += 1;
    }

    pub fn speaker_drop(&mut self) {
        self.audio.speaker_drops += 1;
    }

    pub fn sending(&mut self, samples: &[i16]) {
        self.audio.sent_peak = self.audio.sent_peak.max(peak(samples));
    }

    pub fn playing(&mut self, samples: &[i16]) {
        self.audio.played_peak = self.audio.played_peak.max(peak(samples));
    }

    pub fn report_sent(&mut self) {
        self.reports_sent += 1;
    }

    pub fn report_received(&mut self) {
        self.reports_received += 1;
        self.last_report = Some(Instant::now());
    }

    /// What the far end's latest report said about our stream.
    pub fn heard_back(&mut self, feedback: Feedback) {
        self.feedback = feedback;
        if let Some(trip) = feedback.round_trip {
            let (min, max) = self.round_trips.unwrap_or((trip, trip));
            self.round_trips = Some((min.min(trip), max.max(trip)));
        }
    }

    /// Everything as it is now. The "recent" values start over.
    pub fn snapshot(
        &mut self,
        codec: Codec,
        types: PayloadTypes,
        wire: &Wire,
        incoming: &Incoming,
        outgoing: &Outgoing,
    ) -> MediaStatistics {
        let now = Instant::now();
        let over = now.duration_since(self.mark.at);
        let (expected, lost) = (incoming.rx_stats.expected(), incoming.rx_stats.lost());

        let mut received = incoming.statistics(now);
        received.bytes = wire.received_bytes;
        received.recent_bits_per_sec = bits_per_sec(
            wire.received_bytes.saturating_sub(self.mark.received_bytes),
            over,
        );
        received.recent_lost_permille = permille(
            lost.saturating_sub(self.mark.lost),
            expected.saturating_sub(self.mark.expected),
        );
        let sent = SentStatistics {
            packets: wire.sent_packets,
            bytes: wire.sent_bytes,
            recent_bits_per_sec: bits_per_sec(
                wire.sent_bytes.saturating_sub(self.mark.sent_bytes),
                over,
            ),
            ssrc: outgoing.ssrc(),
        };
        let reports = ReportStatistics {
            sent: self.reports_sent,
            received: self.reports_received,
            last_received: self.last_report.map(|at| now.duration_since(at)),
            round_trip: self.feedback.round_trip,
            min_round_trip: self.round_trips.map(|(min, _)| min),
            max_round_trip: self.round_trips.map(|(_, max)| max),
            far_lost_permille: self.feedback.far_loss_permille,
            far_lost: self.feedback.far_lost,
            far_jitter: self.feedback.far_jitter.map(|ticks| {
                Duration::from_micros(
                    u64::from(ticks) * 1_000_000 / u64::from(codec.clock_rate().max(1)),
                )
            }),
        };
        self.mark = Mark {
            at: now,
            sent_bytes: wire.sent_bytes,
            received_bytes: wire.received_bytes,
            expected,
            lost,
        };
        let audio = self.audio;
        (self.audio.sent_peak, self.audio.played_peak) = (0, 0);

        MediaStatistics {
            path: MediaPath {
                remote: wire.remote(),
                announced_remote: wire.announced_remote(),
                local_rtcp_port: wire.local_rtcp_port(),
                remote_rtcp: wire.remote_rtcp(),
                rtcp_mux: wire.rtcp_mux(),
                codec: codec.name(),
                payload_type: types.audio,
                dtmf_payload_type: types.dtmf.map(|dtmf| dtmf.payload_type),
                sample_rate: codec.sample_rate(),
                packet_ms: PTIME_MS,
                encryption: wire.encryption(),
                ice: wire.ice_state(),
            },
            sent,
            received,
            buffer: incoming.buffer_statistics(),
            reports,
            audio,
            errors: wire.errors.clone(),
        }
    }
}

fn peak(samples: &[i16]) -> u16 {
    samples
        .iter()
        .map(|sample| sample.unsigned_abs())
        .max()
        .unwrap_or(0)
}
