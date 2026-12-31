//! What is done to the sound on its way between the devices and the calls, and in which order: echo,
//! noise, gain, volume. Each has a file of its own; the settings that switch them are read for every
//! frame. Samples are `f32` on the 16-bit scale.

mod echo;
mod gain;
mod noise;
mod volume;
mod webrtc;

use tokio::sync::watch;

use crate::AudioTuning;
use echo::EchoCanceller;
use gain::AutomaticGain;
use noise::NoiseSuppressor;
pub use volume::Meter;
use volume::Volume;

pub struct Processing {
    tuning: watch::Receiver<AudioTuning>,
    /// The far end is heard in the room: it would hear itself.
    loudspeaker: bool,
    canceller: EchoCanceller,
    suppressor: NoiseSuppressor,
    automatic_gain: AutomaticGain,
    microphone_volume: Volume,
    speaker_volume: Volume,
}

impl Processing {
    pub fn new(tuning: watch::Receiver<AudioTuning>) -> Self {
        Self {
            tuning,
            loudspeaker: false,
            canceller: EchoCanceller::new(),
            suppressor: NoiseSuppressor::new(),
            automatic_gain: AutomaticGain::new(),
            microphone_volume: Volume::new(),
            speaker_volume: Volume::new(),
        }
    }

    /// Other devices: what was learned about the last ones is wrong for these. The echo depends on
    /// both, the level and the noise on the microphone only.
    pub fn devices_changed(&mut self, microphone_changed: bool, loudspeaker: bool) {
        self.loudspeaker = loudspeaker;
        self.canceller = EchoCanceller::new();
        if microphone_changed {
            self.suppressor = NoiseSuppressor::new();
            self.automatic_gain = AutomaticGain::new();
        }
    }

    /// Makes a frame of the microphone what the calls get.
    pub fn microphone(&mut self, frame: &mut [f32]) {
        let tuning = *self.tuning.borrow();
        // The echo goes first: it can only be recognized while nothing else has changed the sound.
        let cancel_echo = tuning.echo_cancellation || self.loudspeaker;
        self.canceller.apply(frame, cancel_echo);
        self.suppressor.apply(frame, tuning.noise_suppression);
        // After the noise is gone, so that it is not raised; the user's volume has the last word.
        self.automatic_gain.apply(frame, tuning.automatic_gain);
        self.microphone_volume
            .apply(frame, tuning.microphone_percent);
    }

    /// Makes the mix of all calls what the speaker gets.
    pub fn speaker(&mut self, frame: &mut [f32]) {
        let percent = self.tuning.borrow().speaker_percent;
        self.speaker_volume.apply(frame, percent);
    }

    /// What the speaker has really played, silence too: this is what may come back as an echo. Once
    /// for every frame of the microphone.
    pub fn played(&mut self, frame: &[f32]) {
        self.canceller.hear_speaker(frame);
    }
}

#[cfg(test)]
mod tests;
