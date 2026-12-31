//! WebRTC's audio processing in Rust (`sonora`), as the echo canceller and the automatic gain need it: one channel at
//! the rate of the hub. Samples are `f32` on the 16-bit scale.

use sonora::{AudioProcessing, Config, StreamConfig};

use crate::media::audio::frame::HUB_RATE;

/// It works on 10 ms at a time.
const PART: usize = (HUB_RATE / 100) as usize;
/// Its samples run from -1 to 1.
const SCALE: f32 = 32_768.0;

pub(super) struct Processor(Box<AudioProcessing>);

impl Processor {
    pub fn new(config: Config) -> Self {
        let mono = StreamConfig::new(HUB_RATE, 1);
        let builder = AudioProcessing::builder().config(config);
        Self(Box::new(
            builder.capture_config(mono).render_config(mono).build(),
        ))
    }

    /// Changes a frame of the microphone.
    pub fn microphone(&mut self, frame: &mut [f32]) {
        let mut changed = [0.0f32; PART];
        for part in frame.as_chunks_mut::<PART>().0 {
            let heard = part.map(|sample| sample / SCALE);
            if let Err(err) = self.0.process_capture_f32(&[&heard], &mut [&mut changed]) {
                tracing::warn!(
                    ?err,
                    "sound processing failed; the microphone stays as it is"
                );
                return;
            }
            *part = changed.map(|sample| sample * SCALE);
        }
    }

    /// Tells it what the speaker plays.
    pub fn speaker(&mut self, frame: &[f32]) {
        let mut unused = [0.0f32; PART];
        for part in frame.as_chunks::<PART>().0 {
            let played = part.map(|sample| sample / SCALE);
            if let Err(err) = self.0.process_render_f32(&[&played], &mut [&mut unused]) {
                tracing::warn!(
                    ?err,
                    "sound processing did not get the sound of the speaker"
                );
                return;
            }
        }
    }
}
