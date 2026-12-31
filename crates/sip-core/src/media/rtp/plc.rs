//! Pitch-aware Packet Loss Concealment (PLC) for 20 ms narrowband/wideband PCM frames.

/// Maximum consecutive concealed frames before fading to silence (6 x 20 ms = 120 ms).
const MAX_PLC_FRAMES: u32 = 6;
/// Attenuation factor per consecutive lost frame.
const DECAY_PER_FRAME: f32 = 0.85;
/// Samples crossfaded across pitch-cycle splice boundaries.
const CROSSFADE_SAMPLES: usize = 16;

/// Smoothly conceals lost RTP audio frames using pitch-period repetition and exponential decay.
#[derive(Debug, Default)]
pub struct Plc {
    last_frame: Vec<i16>,
    lost_streak: u32,
}

impl Plc {
    /// Records a validly decoded audio frame and resets the loss streak.
    pub fn record(&mut self, frame: &[i16]) {
        self.last_frame.clear();
        self.last_frame.extend_from_slice(frame);
        self.lost_streak = 0;
    }

    /// Generates a concealment frame of `len` samples when a packet is lost.
    pub fn conceal(&mut self, len: usize) -> Vec<i16> {
        self.lost_streak = self.lost_streak.saturating_add(1);
        if self.last_frame.len() != len || self.lost_streak > MAX_PLC_FRAMES {
            return vec![0; len];
        }

        let period = estimate_pitch(&self.last_frame);
        let gain = DECAY_PER_FRAME.powi(self.lost_streak as i32);
        let start = len.saturating_sub(period);
        let cycle = &self.last_frame[start..];

        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let sample = f32::from(cycle[i % period]) * gain;
            out.push(
                sample
                    .round()
                    .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16,
            );
        }

        // Crossfade the seam between the previous frame's tail and the first concealed samples.
        let fade = CROSSFADE_SAMPLES.min(len);
        for (i, slot) in out.iter_mut().take(fade).enumerate() {
            let w = (i + 1) as f32 / (fade + 1) as f32;
            let prev = f32::from(self.last_frame[len - fade + i]) * gain;
            let cur = f32::from(*slot);
            *slot = (prev * (1.0 - w) + cur * w)
                .round()
                .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        }
        out
    }
}

/// Estimates the dominant pitch lag in `[len/8 ..= len/2]` using normalized correlation.
fn estimate_pitch(frame: &[i16]) -> usize {
    let len = frame.len();
    let min_lag = (len / 8).max(8);
    let max_lag = (len / 2).max(min_lag);
    let mut best_lag = min_lag;
    let mut best_score = f64::NEG_INFINITY;

    for lag in min_lag..=max_lag {
        let mut dot = 0.0f64;
        let mut norm = 0.0f64;
        for i in lag..len {
            let a = f64::from(frame[i]);
            let b = f64::from(frame[i - lag]);
            dot += a * b;
            norm += a * a + b * b;
        }
        let score = if norm > 1.0 { dot / norm } else { 0.0 };
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }
    best_lag.max(1)
}
