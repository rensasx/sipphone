//! Echo cancellation: takes what the speaker plays back out of the microphone, so that the far end
//! does not hear itself when no headset is worn. Samples are `f32` on the 16-bit scale.

use sonora::Config;
use sonora::config::EchoCanceller as Aec3;

use super::webrtc::Processor;

/// WebRTC's AEC3. It finds the delay between the speaker and the microphone by itself and keeps
/// adapting to the room.
pub struct EchoCanceller {
    state: Option<Processor>,
}

impl EchoCanceller {
    pub fn new() -> Self {
        Self { state: None }
    }

    /// Cleans a frame of the microphone.
    pub fn apply(&mut self, frame: &mut [f32], on: bool) {
        if !on {
            self.state = None;
            return;
        }
        let state = self.state.get_or_insert_with(|| {
            Processor::new(Config {
                echo_canceller: Some(Aec3::default()),
                ..Config::default()
            })
        });
        state.microphone(frame);
    }

    /// Learns what the speaker plays. It has to be told every frame, silence too: the two sides are
    /// matched by their place in time.
    pub fn hear_speaker(&mut self, frame: &[f32]) {
        if let Some(state) = self.state.as_mut() {
            state.speaker(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 960;
    /// Three frames (60 ms) from the speaker to the microphone.
    const DELAY: usize = 3 * FRAME;

    /// Noise in syllables, as speech is: 200 ms of sound, 100 ms of silence.
    fn voice(seconds: usize, seed: u32) -> Vec<f32> {
        let (mut seed, mut smooth) = (seed, 0.0f32);
        (0..seconds * 48_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 16) as f32 / 65_536.0 - 0.5;
                smooth += 0.2 * (noise - smooth);
                if i % 14_400 < 9_600 {
                    smooth * 30_000.0
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn energy(samples: &[f32]) -> f32 {
        samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32
    }

    /// What is left of the microphone when the speaker plays `far` and `near` speaks into it.
    fn cleaned(far: &[f32], near: &[f32], on: bool) -> (Vec<f32>, Vec<f32>) {
        let microphone: Vec<f32> = near
            .iter()
            .enumerate()
            .map(|(i, near)| near + i.checked_sub(DELAY).map_or(0.0, |at| far[at] * 0.4))
            .collect();
        let mut canceller = EchoCanceller::new();
        let mut out = microphone.clone();
        for (frame, played) in out.chunks_mut(FRAME).zip(far.chunks(FRAME)) {
            canceller.apply(frame, on);
            canceller.hear_speaker(played);
        }
        (microphone, out)
    }

    #[test]
    fn what_the_speaker_plays_is_gone_from_the_microphone() {
        let far = voice(4, 1);
        let (microphone, out) = cleaned(&far, &vec![0.0; far.len()], true);
        let settled = 2 * 48_000;
        let (before, after) = (energy(&microphone[settled..]), energy(&out[settled..]));
        assert!(after < before / 1_000.0, "30 dB less: {before} -> {after}");
    }

    #[test]
    fn the_voice_of_the_user_stays_when_the_speaker_is_silent() {
        let near = voice(4, 7);
        let (microphone, out) = cleaned(&vec![0.0; near.len()], &near, true);
        let settled = 2 * 48_000;
        let (before, after) = (energy(&microphone[settled..]), energy(&out[settled..]));
        assert!(
            after > before / 2.0,
            "at most 3 dB less: {before} -> {after}"
        );
    }

    #[test]
    fn switched_off_it_leaves_the_sound_alone() {
        let far = voice(1, 3);
        let (microphone, out) = cleaned(&far, &voice(1, 5), false);
        assert_eq!(microphone, out);
    }
}
