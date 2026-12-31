//! Android: when the sound moves to another device, the streams on the old one end with an error and
//! are opened again.
//!
//! The shell gives the process its `ndk_context`, asks for the permission to record, and chooses a
//! Bluetooth headset with `AudioManager.setCommunicationDevice`.

use super::Arrivals;
use crate::AudioChoice;
use crate::error::SipResult;

/// Speakerphone routing on Android requires `AudioManager.setCommunicationDevice` from the shell.
pub(super) fn can_speakerphone(_: &AudioChoice, _: &Arrivals) -> bool {
    false
}

pub(super) fn keeps_loudspeaker() -> bool {
    true
}

/// The audio mode and the permissions are the shell's.
pub(super) fn prepare(_speakerphone: bool) -> SipResult<()> {
    Ok(())
}
