//! Mobile (iOS/Android): the OS routes the microphone and speaker (CallKit / AudioManager).
//! There is no list of devices to choose from: these are the routes the shell offers.

use super::AudioInventory;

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
