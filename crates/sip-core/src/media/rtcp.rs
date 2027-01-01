//! RTCP (RFC 3550 §6): the sender and receiver reports that let each end see how the other one
//! hears the call, and the round-trip time worked out from them.
//!
//! [`Rtcp`] only builds and reads packets and keeps the counters; the session owns the sockets,
//! the timer and the encryption (SRTCP, see `srtcp.rs`).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::rtp::RxStats;

const VERSION: u8 = 2;
const SENDER_REPORT: u8 = 200;
const RECEIVER_REPORT: u8 = 201;
const SOURCE_DESCRIPTION: u8 = 202;
const GOODBYE: u8 = 203;
const EXTENDED_REPORT: u8 = 207;
const XR_VOIP_METRICS_BLOCK: u8 = 7;
const XR_VOIP_METRICS_WORDS: u16 = 8;
const CNAME: u8 = 1;
/// Fixed part of every RTCP packet: flags, type, length and the sender's SSRC.
const HEADER_LEN: usize = 8;
const SENDER_INFO_LEN: usize = 20;
const REPORT_BLOCK_LEN: usize = 24;
/// Seconds between 1900 (NTP) and 1970 (Unix).
const NTP_UNIX_OFFSET: u64 = 2_208_988_800;
/// Middle 32 bits of an NTP time count in 1/65536 s.
const MIDDLE_UNITS_PER_SEC: u64 = 65_536;
/// A round trip longer than this is a measuring error, not a network.
const MAX_ROUND_TRIP: Duration = Duration::from_secs(10);

/// What the far end's reports say, as far as they have said it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Feedback {
    /// Time for a packet to go to the far end and its answer to come back.
    pub round_trip: Option<Duration>,
    /// Share of our packets the far end missed in its last interval, in tenths of a percent.
    pub far_loss_permille: Option<u16>,
    /// Cumulative number of our packets the far end reported as lost (clamped at 0).
    pub far_lost: Option<u64>,
    /// Jitter of our stream as the far end measures it, in ticks of the codec's RTP clock.
    pub far_jitter: Option<u32>,
}

/// RTCP state of one call.
#[derive(Debug)]
pub struct Rtcp {
    ssrc: u32,
    cname: String,
    sent_packets: u32,
    sent_octets: u32,
    last_rtp_timestamp: u32,
    /// Middle 32 bits of the NTP time in the far end's last sender report, and when it came.
    last_sender_report: Option<(u32, Instant)>,
    /// Counters at the previous report, for the loss of the interval.
    prior_expected: u64,
    prior_received: u64,
    feedback: Feedback,
}

/// NTP time (RFC 3550 §4) as 32.32 fixed point.
fn ntp(wall: SystemTime) -> u64 {
    let since_epoch = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since_epoch.as_secs() + NTP_UNIX_OFFSET;
    let fraction = (u64::from(since_epoch.subsec_nanos()) << 32) / 1_000_000_000;
    seconds << 32 | fraction
}

fn middle(ntp: u64) -> u32 {
    (ntp >> 16) as u32
}

fn units(duration: Duration) -> u32 {
    (duration.as_micros() * u128::from(MIDDLE_UNITS_PER_SEC) / 1_000_000) as u32
}

fn read_u32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// Writes the common header; the length is filled in by `finish`.
fn start(out: &mut Vec<u8>, count: u8, kind: u8, ssrc: u32) -> usize {
    let at = out.len();
    out.extend_from_slice(&[VERSION << 6 | count, kind, 0, 0]);
    out.extend_from_slice(&ssrc.to_be_bytes());
    at
}

/// Pads the packet that began at `at` to whole words and writes its length field.
fn finish(out: &mut Vec<u8>, at: usize) {
    while !(out.len() - at).is_multiple_of(4) {
        out.push(0);
    }
    let words = ((out.len() - at) / 4 - 1) as u16;
    out[at + 2..at + 4].copy_from_slice(&words.to_be_bytes());
}

impl Rtcp {
    pub fn new(ssrc: u32) -> Self {
        Self {
            ssrc,
            // A random name, so the report does not tell the far end who or where we are
            // (RFC 7022).
            cname: format!("{}-{ssrc:08x}", crate::APP_NAME),
            sent_packets: 0,
            sent_octets: 0,
            last_rtp_timestamp: 0,
            last_sender_report: None,
            prior_expected: 0,
            prior_received: 0,
            feedback: Feedback::default(),
        }
    }

    /// Counts one RTP packet we sent.
    pub fn sent(&mut self, payload_len: usize, rtp_timestamp: u32) {
        self.sent_packets = self.sent_packets.wrapping_add(1);
        self.sent_octets = self.sent_octets.wrapping_add(payload_len as u32);
        self.last_rtp_timestamp = rtp_timestamp;
    }

    fn report_block(&mut self, rx: &RxStats, now: Instant, out: &mut Vec<u8>) {
        let expected = rx.expected();
        let received = rx.received();
        let expected_interval = expected.saturating_sub(self.prior_expected);
        let received_interval = received.saturating_sub(self.prior_received);
        let lost_interval = expected_interval.saturating_sub(received_interval);
        let fraction = (lost_interval << 8)
            .checked_div(expected_interval)
            .map_or(0, |share| share.min(255) as u8);
        self.prior_expected = expected;
        self.prior_received = received;
        // Signed 24 bits: a duplicate-heavy stream can show fewer lost than none.
        let lost = (expected as i64 - received as i64).clamp(-0x80_0000, 0x7f_ffff);
        let (last_sr, delay) = self.last_sender_report.map_or((0, 0), |(sr, arrived)| {
            (sr, units(now.saturating_duration_since(arrived)))
        });
        out.extend_from_slice(&rx.ssrc().to_be_bytes());
        out.push(fraction);
        out.extend_from_slice(&(lost as i32).to_be_bytes()[1..]);
        out.extend_from_slice(&rx.extended_max_seq().to_be_bytes());
        out.extend_from_slice(&rx.jitter_ticks().to_be_bytes());
        out.extend_from_slice(&last_sr.to_be_bytes());
        out.extend_from_slice(&delay.to_be_bytes());
    }

    /// A compound packet for the far end: a sender report (receiver report while we have sent
    /// nothing) with our view of its stream, and our name.
    pub fn report(&mut self, rx: &RxStats, now: Instant, wall: SystemTime) -> Vec<u8> {
        let has_block = rx.received() > 0;
        let mut out = Vec::new();
        let at = if self.sent_packets > 0 {
            let at = start(&mut out, u8::from(has_block), SENDER_REPORT, self.ssrc);
            out.extend_from_slice(&ntp(wall).to_be_bytes());
            out.extend_from_slice(&self.last_rtp_timestamp.to_be_bytes());
            out.extend_from_slice(&self.sent_packets.to_be_bytes());
            out.extend_from_slice(&self.sent_octets.to_be_bytes());
            at
        } else {
            start(&mut out, u8::from(has_block), RECEIVER_REPORT, self.ssrc)
        };
        if has_block {
            self.report_block(rx, now, &mut out);
        }
        finish(&mut out, at);

        let at = start(&mut out, 1, SOURCE_DESCRIPTION, self.ssrc);
        out.extend_from_slice(&[CNAME, self.cname.len() as u8]);
        out.extend_from_slice(self.cname.as_bytes());
        // The item list ends with a zero byte, then pads to a word.
        out.push(0);
        finish(&mut out, at);

        if rx.received() > 0 {
            self.write_xr_voip_metrics(rx, &mut out);
        }
        out
    }

    /// Appends an RFC 3611 §4.7 VoIP Metrics Extended Report (`PT=207`, `BT=7`).
    fn write_xr_voip_metrics(&self, rx: &RxStats, out: &mut Vec<u8>) {
        let at = start(out, 0, EXTENDED_REPORT, self.ssrc);
        out.push(XR_VOIP_METRICS_BLOCK);
        out.push(0);
        out.extend_from_slice(&XR_VOIP_METRICS_WORDS.to_be_bytes());
        out.extend_from_slice(&rx.ssrc().to_be_bytes());
        let expected = rx.expected();
        let lost = rx.lost();
        let loss_rate = (lost * 256)
            .checked_div(expected)
            .map_or(0, |v| v.min(255) as u8);
        out.extend_from_slice(&[loss_rate, 0, 0, 0]);
        out.extend_from_slice(&0u16.to_be_bytes()); // burst duration
        out.extend_from_slice(&0u16.to_be_bytes()); // gap duration
        let rtt_ms = self
            .feedback
            .round_trip
            .map_or(0, |d| d.as_millis().min(u128::from(u16::MAX)) as u16);
        out.extend_from_slice(&rtt_ms.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes()); // end system delay
        out.extend_from_slice(&[127, 127, 127, 16]); // signal, noise, RERL, Gmin
        out.extend_from_slice(&[127, 127, 127, 127]); // R, ext R, MOS-LQ, MOS-CQ
        out.extend_from_slice(&[0, 0]); // RX_config, reserved
        out.extend_from_slice(&40u16.to_be_bytes()); // JB nominal (ms)
        out.extend_from_slice(&200u16.to_be_bytes()); // JB maximum (ms)
        out.extend_from_slice(&200u16.to_be_bytes()); // JB abs max (ms)
        finish(out, at);
    }

    /// The last packet of the call: a final report and a goodbye.
    pub fn goodbye(&mut self, rx: &RxStats, now: Instant, wall: SystemTime) -> Vec<u8> {
        let mut out = self.report(rx, now, wall);
        let at = start(&mut out, 1, GOODBYE, self.ssrc);
        finish(&mut out, at);
        out
    }

    /// Reads a compound packet from the far end. Returns the new feedback when it carried a
    /// report about our stream. Damaged packets are ignored whole.
    pub fn read(&mut self, data: &[u8], now: Instant, wall: SystemTime) -> Option<Feedback> {
        let mut found = false;
        let mut rest = data;
        while rest.len() >= HEADER_LEN {
            if rest[0] >> 6 != VERSION {
                return None;
            }
            let length = (usize::from(u16::from_be_bytes([rest[2], rest[3]])) + 1) * 4;
            let packet = rest.get(..length)?;
            let blocks = usize::from(packet[0] & 0x1f);
            let first_block = match packet[1] {
                SENDER_REPORT => {
                    if packet.len() < HEADER_LEN + SENDER_INFO_LEN {
                        return None;
                    }
                    let (seconds, fraction) = (read_u32(packet, 8), read_u32(packet, 12));
                    let sent_at = u64::from(seconds) << 32 | u64::from(fraction);
                    self.last_sender_report = Some((middle(sent_at), now));
                    Some(HEADER_LEN + SENDER_INFO_LEN)
                }
                RECEIVER_REPORT => Some(HEADER_LEN),
                EXTENDED_REPORT => {
                    if self.read_xr(packet) {
                        found = true;
                    }
                    None
                }
                _ => None,
            };
            if let Some(first) = first_block {
                for n in 0..blocks {
                    let at = first + n * REPORT_BLOCK_LEN;
                    let block = packet.get(at..at + REPORT_BLOCK_LEN)?;
                    if read_u32(block, 0) == self.ssrc {
                        self.read_block(block, wall);
                        found = true;
                    }
                }
            }
            rest = &rest[length..];
        }
        found.then_some(self.feedback)
    }

    fn read_block(&mut self, block: &[u8], wall: SystemTime) {
        self.feedback.far_loss_permille = Some((u32::from(block[4]) * 1000 / 256) as u16);
        let raw_lost = ((i32::from(block[5]) << 24)
            | (i32::from(block[6]) << 16)
            | (i32::from(block[7]) << 8))
            >> 8;
        self.feedback.far_lost = Some(raw_lost.max(0) as u64);
        self.feedback.far_jitter = Some(read_u32(block, 12));
        let (last_sr, delay) = (read_u32(block, 16), read_u32(block, 20));
        // No sender report of ours reached it yet: nothing to measure a trip with.
        if last_sr == 0 {
            return;
        }
        // Everything between our report leaving and this one arriving, minus what the far end
        // sat on it (RFC 3550 §6.4.1). All three are our own clock's, so the clocks need not agree.
        let trip = middle(ntp(wall)).wrapping_sub(last_sr).wrapping_sub(delay);
        let trip = Duration::from_micros(u64::from(trip) * 1_000_000 / MIDDLE_UNITS_PER_SEC);
        // A "negative" trip wraps around to a huge one.
        self.feedback.round_trip = (trip <= MAX_ROUND_TRIP).then_some(trip);
    }

    fn read_xr(&mut self, packet: &[u8]) -> bool {
        let mut found = false;
        let mut pos = HEADER_LEN;
        while let Some(hdr) = packet.get(pos..pos + 4) {
            let block_type = hdr[0];
            let block_words = usize::from(u16::from_be_bytes([hdr[2], hdr[3]]));
            let block_end = pos + 4 + block_words * 4;
            let Some(block) = packet.get(pos..block_end) else {
                break;
            };
            if block_type == XR_VOIP_METRICS_BLOCK
                && block.len() >= 20
                && read_u32(block, 4) == self.ssrc
            {
                let loss_rate = block[8];
                self.feedback.far_loss_permille = Some((u32::from(loss_rate) * 1000 / 256) as u16);
                let rtt_ms = u16::from_be_bytes([block[16], block[17]]);
                if rtt_ms > 0 {
                    let trip = Duration::from_millis(u64::from(rtt_ms));
                    if trip <= MAX_ROUND_TRIP {
                        self.feedback.round_trip = Some(trip);
                    }
                }
                found = true;
            }
            pos = block_end;
        }
        found
    }
}

#[cfg(test)]
mod tests;
