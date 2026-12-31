//! A volume that cannot distort, and the meter of a level. Samples are `f32` on the 16-bit scale.

use crate::contract::MAX_VOLUME_PERCENT;

/// The loudest sample a 16-bit device can play.
const FULL_SCALE: f32 = 32_767.0;
/// Samples over which a new gain fades in, so a change makes no click (5 ms at 48 kHz).
const RAMP_SAMPLES: usize = 240;
/// How much the gain may grow back per frame after a loud moment.
const RELEASE_PER_FRAME: f32 = 1.06;
/// The quietest sound a level shows, in decibels below full scale.
const LEVEL_FLOOR_DB: f32 = -60.0;

/// A volume control with a limiter: a frame that would be too loud is turned down as a whole
/// instead of being cut off.
pub struct Volume {
    gain: f32,
    /// The gain is below the wanted one because of a loud moment.
    limited: bool,
}

impl Volume {
    pub fn new() -> Self {
        Self {
            gain: 1.0,
            limited: false,
        }
    }

    pub fn apply(&mut self, frame: &mut [f32], percent: u16) {
        let wanted = f32::from(percent.min(MAX_VOLUME_PERCENT)) / 100.0;
        let loudest = frame.iter().fold(0.0f32, |max, s| max.max(s.abs()));
        let allowed = if loudest > 0.0 {
            FULL_SCALE / loudest
        } else {
            f32::MAX
        };
        let before = self.gain;
        // Only a limited gain creeps back; one the user sets takes effect at once.
        let target = if self.limited {
            wanted.min(before * RELEASE_PER_FRAME)
        } else {
            wanted
        };
        self.gain = target.min(allowed);
        self.limited = self.gain < wanted;
        for (i, sample) in frame.iter_mut().enumerate() {
            let share = ((i + 1) as f32 / RAMP_SAMPLES as f32).min(1.0);
            let gain = before + (self.gain - before) * share;
            *sample = (*sample * gain).clamp(-FULL_SCALE, FULL_SCALE);
        }
    }
}

/// The loudest sample since the last reading, as a level of 0 to 100.
#[derive(Default)]
pub struct Meter {
    peak: f32,
}

impl Meter {
    pub fn hear(&mut self, frame: &[f32]) {
        self.peak = frame.iter().fold(self.peak, |max, s| max.max(s.abs()));
    }

    pub fn read(&mut self) -> u8 {
        let peak = std::mem::take(&mut self.peak);
        if peak < 1.0 {
            return 0;
        }
        let db = 20.0 * (peak / FULL_SCALE).log10();
        ((1.0 - db / LEVEL_FLOOR_DB) * 100.0).clamp(0.0, 100.0) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 960;

    fn tone(level: f32, start: usize) -> Vec<f32> {
        (start..start + FRAME)
            .map(|i| level * (i as f32 * 0.06).sin())
            .collect()
    }

    fn loudest(frame: &[f32]) -> f32 {
        frame.iter().fold(0.0, |max, s| max.max(s.abs()))
    }

    #[test]
    fn volume_scales_and_full_volume_changes_nothing() {
        let mut volume = Volume::new();
        let mut frame = tone(8_000.0, 0);
        volume.apply(&mut frame, 100);
        assert_eq!(frame, tone(8_000.0, 0));
        volume.apply(&mut frame, 50);
        let mut settled = tone(8_000.0, 0);
        volume.apply(&mut settled, 50);
        assert!((loudest(&settled) - 4_000.0).abs() < 20.0);
        volume.apply(&mut settled, 0);
        let mut silent = tone(8_000.0, 0);
        volume.apply(&mut silent, 0);
        assert_eq!(loudest(&silent), 0.0);
        let mut back = tone(8_000.0, 0);
        volume.apply(&mut back, 100);
        assert!(loudest(&back) > 7_000.0, "it comes back at once");
    }

    #[test]
    fn a_boosted_loud_sound_is_turned_down_and_keeps_its_shape() {
        let mut volume = Volume::new();
        volume.apply(&mut tone(30_000.0, 0), 200);
        let mut frame = tone(30_000.0, FRAME);
        volume.apply(&mut frame, 200);
        assert!(loudest(&frame) <= FULL_SCALE);
        let at_limit = frame
            .iter()
            .filter(|s| s.abs() > FULL_SCALE * 0.999)
            .count();
        assert!(at_limit < FRAME / 20, "{at_limit} samples are flat");
    }

    #[test]
    fn mixed_calls_above_full_scale_are_limited_too() {
        let mut volume = Volume::new();
        volume.apply(&mut tone(60_000.0, 0), 100);
        let mut quiet = tone(1_000.0, 0);
        volume.apply(&mut quiet, 100);
        assert!(loudest(&quiet) < 700.0, "the gain grows back slowly");
        for _ in 0..40 {
            volume.apply(&mut tone(1_000.0, 0), 100);
        }
        let mut quiet = tone(1_000.0, 0);
        volume.apply(&mut quiet, 100);
        assert!(loudest(&quiet) > 990.0);

        let mut volume = Volume::new();
        volume.apply(&mut tone(30_000.0, 0), 200);
        let mut next = tone(10_000.0, 0);
        volume.apply(&mut next, 200);
        assert!(loudest(&next) < 13_000.0, "a boost does not pump either");
    }

    #[test]
    fn the_level_is_even_in_decibels_and_starts_over() {
        let mut meter = Meter::default();
        assert_eq!(meter.read(), 0);
        meter.hear(&[FULL_SCALE]);
        meter.hear(&[1.0]);
        assert_eq!(meter.read(), 100);
        assert_eq!(meter.read(), 0);
        meter.hear(&[-FULL_SCALE / 31.623]); // 30 dB below full scale
        assert!((49..=50).contains(&meter.read()));
    }
}
