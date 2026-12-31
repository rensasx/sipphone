//! Streaming mono resampler (linear interpolation, boxcar low-pass when downsampling).
//! Voice-grade by design: it converts between device rates and the 8/16 kHz codec rates.

#[derive(Debug)]
pub struct Resampler {
    step: f64,
    /// Boxcar width used before decimation (1 = none).
    taps: usize,
    history: Vec<f32>,
    /// Last filtered sample of the previous call and the read position relative to it.
    prev: f32,
    pos: f64,
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        let step = f64::from(from_hz) / f64::from(to_hz);
        let taps = if step > 1.0 { step.round() as usize } else { 1 };
        Self {
            step,
            taps,
            history: Vec::new(),
            prev: 0.0,
            pos: 0.0,
        }
    }

    pub fn is_identity(&self) -> bool {
        (self.step - 1.0).abs() < f64::EPSILON
    }

    pub fn process(&mut self, input: &[i16]) -> Vec<i16> {
        if self.is_identity() {
            return input.to_vec();
        }
        // Low-pass: moving average over `taps` input samples.
        let mut buf = Vec::with_capacity(input.len() + 1);
        buf.push(self.prev);
        let mut window = std::mem::take(&mut self.history);
        for &s in input {
            window.push(f32::from(s));
            if window.len() > self.taps {
                window.remove(0);
            }
            buf.push(window.iter().sum::<f32>() / window.len() as f32);
        }
        self.history = window;

        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        while self.pos < (buf.len() - 1) as f64 {
            let i = self.pos as usize;
            let frac = (self.pos - i as f64) as f32;
            let v = buf[i] * (1.0 - frac) + buf[i + 1] * frac;
            out.push(v.round().clamp(-32768.0, 32767.0) as i16);
            self.pos += self.step;
        }
        self.pos -= (buf.len() - 1) as f64;
        self.prev = buf[buf.len() - 1];
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, ms: u32, hz: f32) -> Vec<i16> {
        (0..rate * ms / 1000)
            .map(|i| {
                (f32::sin(2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32) * 10000.0)
                    as i16
            })
            .collect()
    }

    fn peak(v: &[i16]) -> i16 {
        v.iter()
            .skip(v.len() / 4)
            .map(|s| s.abs())
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn output_length_follows_the_rate_ratio() {
        for (from, to) in [
            (8000, 16000),
            (16000, 8000),
            (48000, 8000),
            (44100, 16000),
            (8000, 48000),
        ] {
            let out = Resampler::new(from, to).process(&tone(from, 1000, 300.0));
            let want = i64::from(to);
            assert!(
                (out.len() as i64 - want).abs() <= 2,
                "{from}->{to}: {}",
                out.len()
            );
        }
    }

    #[test]
    fn speech_band_tones_keep_their_level() {
        for (from, to) in [(8000, 48000), (48000, 8000), (16000, 8000), (44100, 16000)] {
            let out = Resampler::new(from, to).process(&tone(from, 500, 400.0));
            assert!(peak(&out) > 9000, "{from}->{to}: peak {}", peak(&out));
        }
    }

    #[test]
    fn chunked_processing_matches_one_shot() {
        let input = tone(48000, 200, 500.0);
        let whole = Resampler::new(48000, 8000).process(&input);
        let mut r = Resampler::new(48000, 8000);
        let chunked: Vec<i16> = input.chunks(960).flat_map(|c| r.process(c)).collect();
        assert_eq!(whole, chunked);
    }

    #[test]
    fn same_rate_passes_through() {
        let input = tone(8000, 20, 440.0);
        assert_eq!(Resampler::new(8000, 8000).process(&input), input);
    }
}
