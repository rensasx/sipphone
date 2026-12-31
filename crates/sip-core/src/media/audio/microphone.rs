//! Reads the microphone in step with the clock of the hub. The two clocks are not the same, and a
//! busy computer skips ticks of the hub, so frames may pile up in between. Whatever lies there
//! delays every word the far end hears, and would do so until the end of the call.

use tokio::sync::mpsc::Receiver;

/// Frames between two looks at what has piled up (1 s). A device that hands over several frames
/// at a time empties the queue many times in that time.
const WATCHED_FRAMES: u32 = 50;
/// Frames that may stay behind: a cushion against small differences between the clocks.
const CUSHION: usize = 1;

pub(super) struct Microphone {
    /// The fewest frames that were left behind since the last look.
    fewest_left: usize,
    frames: u32,
}

impl Microphone {
    pub fn new() -> Self {
        Self {
            fewest_left: usize::MAX,
            frames: 0,
        }
    }

    /// The next frame; `None` when the device has none yet.
    pub fn next(&mut self, device: &mut Receiver<Vec<i16>>) -> Option<Vec<i16>> {
        let frame = device.try_recv().ok();
        self.fewest_left = self.fewest_left.min(device.len());
        self.frames += 1;
        if self.frames < WATCHED_FRAMES {
            return frame;
        }
        // Frames that were there all the time are nothing but delay: the oldest go.
        let late = self.fewest_left.saturating_sub(CUSHION);
        *self = Self::new();
        if late == 0 {
            return frame;
        }
        tracing::debug!(frames = late, "the microphone was behind; caught up");
        (0..late).fold(frame, |last, _| device.try_recv().ok().or(last))
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn what_piled_up_during_a_stall_does_not_delay_the_rest_of_the_call() {
        let (device, mut frames) = mpsc::channel(16);
        let mut microphone = Microphone::new();
        // The hub stood still for ten frames; from then on both run at the same speed.
        for number in 0..10 {
            device.try_send(vec![number]).expect("room");
        }
        let mut delay = 0;
        for now in 10..10 + 2 * WATCHED_FRAMES as i16 {
            device.try_send(vec![now]).expect("room");
            delay = now - microphone.next(&mut frames).expect("a frame")[0];
        }
        assert_eq!(delay, CUSHION as i16);
    }

    #[test]
    fn a_device_that_hands_over_several_frames_at_a_time_loses_none() {
        let (device, mut frames) = mpsc::channel(16);
        let mut microphone = Microphone::new();
        let mut heard = Vec::new();
        for tick in 0..6 * WATCHED_FRAMES as i16 {
            if tick % 3 == 0 {
                for number in tick..tick + 3 {
                    device.try_send(vec![number]).expect("room");
                }
            }
            heard.extend(microphone.next(&mut frames).expect("a frame"));
        }
        assert!(heard.iter().copied().eq(0..6 * WATCHED_FRAMES as i16));
    }

    #[test]
    fn a_silent_device_gives_nothing() {
        let (_device, mut frames) = mpsc::channel(16);
        let mut microphone = Microphone::new();
        for _ in 0..2 * WATCHED_FRAMES {
            assert_eq!(microphone.next(&mut frames), None);
        }
    }
}
