//! Mobile (iOS/Android): the OS routes the microphone and speaker (CallKit / AudioManager).
//! Previews and recording playback are not built there yet.

use super::{AudioInventory, Turn};
use crate::{AppResult, Ringtone};

pub fn enumerate_audio_devices() -> AudioInventory {
    AudioInventory {
        inputs: vec![String::from("OS Managed (Auto Mic)")],
        outputs: vec![
            String::from("OS Managed (Auto Route)"),
            String::from("Phone Earpiece"),
            String::from("Speakerphone"),
            String::from("Bluetooth / CarPlay"),
        ],
        is_mobile_routing: true,
    }
}

pub(super) fn play_ringtone(_ringtone: Ringtone, _speaker: &str, _turn: &Turn) -> AppResult<()> {
    Ok(())
}

pub(super) fn play_recording(_path: &str, _speaker: &str, _turn: &Turn) -> AppResult<()> {
    Ok(())
}
