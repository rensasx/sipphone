//! Automatic gain: raises a voice that is too quiet to an even level, so that nobody has to set the
//! volume of the microphone by hand. A loud voice stays as it is. Samples are `f32` on the 16-bit scale.

use sonora::Config;
use sonora::config::{
    AdaptiveDigital, GainController2, HighPassFilter, MaxProcessingRate, Pipeline,
};

use super::webrtc::Processor;

/// A call starts with the voice as it is. WebRTC starts 15 dB louder, which drives an ordinary voice
/// into the limiter for the first two seconds.
const INITIAL_GAIN_DB: f32 = 0.0;

/// WebRTC's AGC2. It follows speech only, so a pause does not raise the noise of the room, and it
/// has a limiter of its own. The volume of the microphone in the system stays untouched.
pub struct AutomaticGain {
    state: Option<Processor>,
}

impl AutomaticGain {
    pub fn new() -> Self {
        Self { state: None }
    }

    pub fn apply(&mut self, frame: &mut [f32], on: bool) {
        if !on {
            self.state = None;
            return;
        }
        let state = self.state.get_or_insert_with(|| {
            Processor::new(Config {
                // At its usual 32 kHz `sonora` 0.3.0 gives the filter below the coefficients of
                // 48 kHz: it then lets a hum of 60 Hz through and most of one of 50 Hz.
                pipeline: Pipeline {
                    maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
                    ..Pipeline::default()
                },
                // The hum of the mains or an offset of the sound card counts as loudness, and a
                // quiet voice would not be raised.
                high_pass_filter: Some(HighPassFilter::default()),
                gain_controller2: Some(GainController2 {
                    adaptive_digital: Some(AdaptiveDigital {
                        initial_gain_db: INITIAL_GAIN_DB,
                        ..AdaptiveDigital::default()
                    }),
                    ..GainController2::default()
                }),
                ..Config::default()
            })
        });
        state.microphone(frame);
    }
}

#[cfg(test)]
mod tests;
