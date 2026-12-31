//! Noise suppression: takes the steady noise of a room out of the microphone. Samples are `f32` on
//! the 16-bit scale.

use nnnoiseless::DenoiseState;

/// RNNoise. It works on 10 ms of 48 kHz sound at a time and delays it by that much.
pub struct NoiseSuppressor {
    state: Option<Box<DenoiseState<'static>>>,
}

impl NoiseSuppressor {
    pub fn new() -> Self {
        Self { state: None }
    }

    pub fn apply(&mut self, frame: &mut [f32], on: bool) {
        if !on {
            self.state = None;
            return;
        }
        let state = self.state.get_or_insert_with(DenoiseState::new);
        let mut clean = [0.0f32; DenoiseState::FRAME_SIZE];
        for part in frame.as_chunks_mut::<{ DenoiseState::FRAME_SIZE }>().0 {
            state.process_frame(&mut clean, part);
            part.copy_from_slice(&clean);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 960;

    #[test]
    fn steady_noise_fades_within_seconds_and_off_leaves_the_sound_alone() {
        let mut seed = 1u32;
        let mut noise = || -> Vec<f32> {
            (0..FRAME)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 16) as f32 / 65_536.0 * 2_000.0 - 1_000.0
                })
                .collect()
        };
        let energy = |f: &[f32]| f.iter().map(|s| s * s).sum::<f32>();
        let mut suppressor = NoiseSuppressor::new();
        let (mut before, mut after) = (0.0, 0.0);
        for i in 0..250 {
            let mut frame = noise();
            if i >= 200 {
                before += energy(&frame);
            }
            suppressor.apply(&mut frame, true);
            if i >= 200 {
                after += energy(&frame);
            }
        }
        assert!(after < before / 10.0, "{before} -> {after}");
        let frame = noise();
        let mut same = frame.clone();
        suppressor.apply(&mut same, false);
        assert_eq!(same, frame);
    }
}
