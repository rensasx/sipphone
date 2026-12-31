//! Audio devices, ringtones and recording playback (`cpal` on desktop, OS routing on mobile).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::models::RingPlaces;
use crate::{AppResult, Ringtone};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use desktop as os;
#[cfg(any(target_os = "android", target_os = "ios"))]
use mobile as os;

pub use os::enumerate_audio_devices;

/// Available audio input/output devices or native mobile audio routes.
#[derive(Debug, Clone)]
pub struct AudioInventory {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub is_mobile_routing: bool,
}

/// Plays ringtones and recordings, each on a thread of its own. A new sound ends the one of the
/// same kind that still plays.
#[derive(Debug, Default)]
pub struct Player {
    ringtone: Turns,
    recording: Turns,
}

impl Player {
    /// Rings on all of these places at once. Looks first which devices are connected, because
    /// nobody keeps count of them between the calls.
    pub fn play_ringtone(&self, ringtone: Ringtone, places: RingPlaces) {
        start(self.ringtone.next(), move |turn| {
            for speaker in places.devices(&enumerate_audio_devices().outputs) {
                start(turn.clone(), move |turn| {
                    os::play_ringtone(ringtone, &speaker, turn)
                });
            }
            Ok(())
        });
    }

    /// Plays a WAV file made by the recorder.
    pub fn play_recording(&self, path: String, speaker: String) {
        start(self.recording.next(), move |turn| {
            os::play_recording(&path, &speaker, turn)
        });
    }

    pub fn stop_recording(&self) {
        self.recording.next();
    }
}

fn start(turn: Turn, play: impl FnOnce(&Turn) -> AppResult<()> + Send + 'static) {
    std::thread::spawn(move || {
        if !turn.is_over()
            && let Err(err) = play(&turn)
        {
            tracing::warn!(%err, "a sound could not be played");
        }
    });
}

/// Whose turn it is to play: always the sound that was started last.
#[derive(Debug, Default)]
struct Turns(Arc<AtomicU64>);

impl Turns {
    fn next(&self) -> Turn {
        Turn {
            number: self.0.fetch_add(1, Ordering::Relaxed) + 1,
            latest: Arc::clone(&self.0),
        }
    }
}

#[derive(Clone)]
struct Turn {
    number: u64,
    latest: Arc<AtomicU64>,
}

impl Turn {
    fn is_over(&self) -> bool {
        self.latest.load(Ordering::Relaxed) != self.number
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_sound_ends_only_the_one_before_it_in_the_same_player() {
        let (first, second) = (Player::default(), Player::default());
        let ring = first.ringtone.next();
        let recording = first.recording.next();
        let elsewhere = second.recording.next();
        first.stop_recording();
        assert!(recording.is_over());
        assert!(!ring.is_over() && !elsewhere.is_over());
        let louder = first.ringtone.next();
        assert!(ring.is_over() && !louder.is_over());
    }
}
