//! How call audio sounds on this computer, and how loud it is.

/// The loudest a volume can be set, in percent; 100 leaves the sound as it is.
pub const MAX_VOLUME_PERCENT: u16 = 200;

/// Settings of the sound itself; they apply to every call at once, also a running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTuning {
    /// 0 to [`MAX_VOLUME_PERCENT`]; louder values are clamped.
    pub microphone_percent: u16,
    pub speaker_percent: u16,
    /// Takes steady background noise out of the microphone.
    pub noise_suppression: bool,
    /// Takes what the speaker plays out of the microphone.
    pub echo_cancellation: bool,
    /// Raises a quiet voice to an even level, before the volume of the microphone.
    pub automatic_gain: bool,
}

impl Default for AudioTuning {
    fn default() -> Self {
        Self {
            microphone_percent: 100,
            speaker_percent: 100,
            noise_suppression: false,
            echo_cancellation: false,
            automatic_gain: false,
        }
    }
}

/// Loudness right now, after the volume: 0 is silence, 100 the loudest possible. The steps are
/// even to the ear (decibels).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioLevels {
    /// What the microphone picks up, also while a call is muted.
    pub microphone: u8,
    pub speaker: u8,
}

/// What the system calls the devices of the calls. They differ from the wanted ones while those are
/// not connected or a headset goes first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceNames {
    pub microphone: String,
    pub speaker: String,
}

/// Whether call audio is routed to the loudspeaker, and whether switching it has an effect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeakerphoneState {
    pub active: bool,
    pub available: bool,
}
