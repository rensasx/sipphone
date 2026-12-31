//! Microphone and speaker streams for a call, as channels of mono 20 ms PCM frames at the codec rate.
//!
//! The streams are the same everywhere (`native.rs`). Each OS file has `prepare`, what the OS needs
//! before a device opens, `pair`, the microphone and the speaker to use, and tells whether a call can
//! be taken to a loudspeaker and is still there.

#[cfg(target_os = "android")]
mod android;
#[cfg_attr(
    any(target_os = "android", target_os = "ios"),
    allow(dead_code, reason = "the system itself moves the sound to a headset")
)]
mod arrivals;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod connection;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod headset;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod loudspeaker;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;
mod native;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::mpsc;

#[cfg(target_os = "android")]
use android::{can_speakerphone, keeps_loudspeaker, prepare};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use desktop::{can_speakerphone, keeps_loudspeaker, pair, prepare};
#[cfg(target_os = "ios")]
use ios::{can_speakerphone, keeps_loudspeaker, prepare};
#[cfg(any(target_os = "android", target_os = "ios"))]
use mobile::pair;
use native::{names, open};

pub use arrivals::Arrivals;

#[cfg(test)]
use crate::error::SipError;
use crate::error::SipResult;
use crate::{AudioBackend, AudioChoice, DeviceNames};

/// Frames buffered between a device and the session (each 20 ms).
const CHANNEL_FRAMES: usize = 16;

impl AudioBackend {
    /// Opens the streams for a call; blocks briefly, so call it from `spawn_blocking`.
    pub fn open(
        self,
        codec_rate: u32,
        frame_samples: usize,
        choice: &AudioChoice,
        speakerphone: bool,
        arrivals: &Arrivals,
    ) -> SipResult<Devices> {
        match self {
            Self::System => open(codec_rate, frame_samples, choice, speakerphone, arrivals),
            #[cfg(test)]
            Self::Silent => Ok(Devices::silent()),
            #[cfg(test)]
            Self::Failing => Err(SipError::Audio(String::from("simulated audio failure"))),
            #[cfg(test)]
            Self::Stub { open, .. } => open(choice, speakerphone, arrivals),
        }
    }

    /// The devices [`AudioBackend::open`] would open now; `None` when there are none. Blocks
    /// briefly too.
    pub fn names(
        self,
        choice: &AudioChoice,
        speakerphone: bool,
        arrivals: &Arrivals,
    ) -> Option<DeviceNames> {
        match self {
            Self::System => names(choice, speakerphone, arrivals),
            #[cfg(test)]
            Self::Silent | Self::Failing => Some(DeviceNames::default()),
            #[cfg(test)]
            Self::Stub { names, .. } => names(choice, speakerphone, arrivals),
        }
    }

    /// Whether toggling speakerphone would change the active audio output route.
    pub fn can_speakerphone(self, choice: &AudioChoice, arrivals: &Arrivals) -> bool {
        match self {
            Self::System => can_speakerphone(choice, arrivals),
            #[cfg(test)]
            Self::Silent | Self::Failing => false,
            #[cfg(test)]
            Self::Stub { names, .. } => {
                let normal = names(choice, false, arrivals).map(|d| d.speaker);
                let loud = names(choice, true, arrivals).map(|d| d.speaker);
                normal.is_some() && loud.is_some() && normal != loud
            }
        }
    }

    /// Whether a call that was taken to the loudspeaker is still there: a phone moves the sound to a
    /// headset that is connected without asking.
    pub fn keeps_loudspeaker(self) -> bool {
        match self {
            Self::System => keeps_loudspeaker(),
            #[cfg(test)]
            Self::Silent | Self::Failing => true,
            #[cfg(test)]
            Self::Stub {
                keeps_loudspeaker, ..
            } => keeps_loudspeaker(),
        }
    }
}

/// Set once a device is gone or its streams no longer work.
#[derive(Debug, Clone, Default)]
pub struct Lost(Arc<AtomicBool>);

impl Lost {
    pub fn report(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_reported(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// The microphone and the speaker of the system, open.
pub struct Devices {
    pub streams: AudioStreams,
    pub names: DeviceNames,
    pub lost: Lost,
}

impl Devices {
    pub fn silent() -> Self {
        Self {
            streams: AudioStreams::silent(),
            names: DeviceNames::default(),
            lost: Lost::default(),
        }
    }
}

/// Open audio devices; dropping it closes them.
pub struct AudioStreams {
    pub mic: mpsc::Receiver<Vec<i16>>,
    pub speaker: mpsc::Sender<Vec<i16>>,
    /// Dropping the sender ends the thread that owns the streams.
    pub stop: std::sync::mpsc::Sender<()>,
}

impl AudioStreams {
    /// No devices: silence in, output discarded. A call runs on it while its audio is stopped.
    pub fn silent() -> Self {
        let (_, mic) = mpsc::channel(CHANNEL_FRAMES);
        let (speaker, _) = mpsc::channel(CHANNEL_FRAMES);
        let (stop, _) = std::sync::mpsc::channel();
        Self { mic, speaker, stop }
    }

    /// Closes the devices and returns once they are closed: their streams then let go of the
    /// other ends of both channels.
    pub async fn close(self) {
        let Self {
            mut mic,
            speaker,
            stop,
        } = self;
        drop(stop);
        speaker.closed().await;
        while mic.recv().await.is_some() {}
    }
}
