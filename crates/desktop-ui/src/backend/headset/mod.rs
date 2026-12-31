//! The buttons and lights of USB headsets (USB HID, telephony page): `hidapi` on desktop, nothing
//! on mobile, where the OS hands the buttons to the call itself.
//!
//! `descriptor` finds the controls in what the headset says about itself, and `buttons` tells a
//! press from a headset that only repeats what it was told.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod buttons;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod descriptor;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod fallback;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::Headset;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use fallback::Headset;

/// What the user asked for on the headset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "mobile has nothing that makes one")]
pub enum HeadsetButton {
    Answer,
    HangUp,
    Mute,
    Louder,
    Quieter,
}

/// What the headset shows during a call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(dead_code, reason = "mobile has nothing that reads it")]
pub struct HeadsetLights {
    pub ring: bool,
    pub off_hook: bool,
    pub mute: bool,
}
