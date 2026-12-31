//! Mixes both sides of a call into chunks for the shell's [`RecordingSink`].

use tokio::sync::mpsc::error::TrySendError;

use crate::contract::{RecordedAudio, RecordingSink};

/// Adds `other` to `samples`, sample by sample, without wrapping around.
pub(super) fn mix_into(samples: &mut [i16], other: &[i16]) {
    for (sample, &add) in samples.iter_mut().zip(other) {
        *sample = sample.saturating_add(add);
    }
}

pub(super) struct Recorder {
    sink: Option<RecordingSink>,
    sample_rate: u32,
    chunk: Vec<i16>,
}

impl Recorder {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sink: None,
            sample_rate,
            chunk: Vec::new(),
        }
    }

    /// Records into `sink` from now on; what was recorded so far goes to the previous one.
    pub fn set_sink(&mut self, sink: Option<RecordingSink>) {
        self.flush();
        self.sink = sink;
    }

    /// Records one frame of both sides.
    pub fn record(&mut self, local: &[i16], remote: Option<&[i16]>) {
        if self.sink.is_none() {
            return;
        }
        let start = self.chunk.len();
        self.chunk.extend_from_slice(local);
        if let (Some(remote), Some(frame)) = (remote, self.chunk.get_mut(start..)) {
            mix_into(frame, remote);
        }
        // One second at a time.
        if self.chunk.len() >= self.sample_rate as usize {
            self.flush();
        }
    }

    /// Hands over what is recorded. It never waits: a shell that cannot keep up loses audio of
    /// the recording, never of the call.
    pub fn flush(&mut self) {
        let samples = std::mem::take(&mut self.chunk);
        let Some(sink) = self.sink.as_ref().filter(|_| !samples.is_empty()) else {
            return;
        };
        let chunk = RecordedAudio {
            sample_rate: self.sample_rate,
            samples,
        };
        match sink.try_send(chunk) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!("the recording cannot keep up; a chunk was dropped");
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!("recording receiver dropped; stopping recording");
                self.sink = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_sink_loses_a_chunk_and_the_recording_goes_on() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut recorder = Recorder::new(2);
        recorder.set_sink(Some(tx));
        recorder.record(&[1, i16::MAX], Some(&[2, 5]));
        recorder.record(&[7, 7], None);
        assert_eq!(rx.try_recv().expect("first").samples, [3, i16::MAX]);
        recorder.record(&[9], None);
        recorder.set_sink(None);
        assert_eq!(rx.try_recv().expect("tail").samples, [9]);
        assert!(rx.try_recv().is_err(), "the sink is closed");
    }
}
