//! The short beep that tells both sides that a recording has started.

/// A quarter of a second.
const BEEPS_PER_SECOND: usize = 4;
const BEEP_HZ: f32 = 1000.0;
const BEEP_LEVEL: f32 = 6000.0;

pub(super) struct Beep {
    sample_rate: u32,
    played: usize,
    length: usize,
}

impl Beep {
    /// Silent until started.
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            played: 0,
            length: 0,
        }
    }

    pub fn start(&mut self) {
        self.played = 0;
        self.length = self.sample_rate as usize / BEEPS_PER_SECOND;
    }

    /// The next `len` samples, silent after the end of the beep; `None` when it is over.
    pub fn next_frame(&mut self, len: usize) -> Option<Vec<i16>> {
        if self.played >= self.length {
            return None;
        }
        let frame = (self.played..self.played + len)
            .map(|n| {
                if n >= self.length {
                    return 0;
                }
                let t = n as f32 / self.sample_rate as f32;
                ((std::f32::consts::TAU * BEEP_HZ * t).sin() * BEEP_LEVEL) as i16
            })
            .collect();
        self.played += len;
        Some(frame)
    }
}
