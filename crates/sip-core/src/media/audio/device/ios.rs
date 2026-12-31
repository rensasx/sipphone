//! iOS: the audio session decides where the sound goes, and moves it to a headset when one is
//! connected. `cpal` listens to its notifications.

use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    AVAudioSessionModeVoiceChat, AVAudioSessionPortBuiltInSpeaker, AVAudioSessionPortDescription,
    AVAudioSessionPortOverride,
};

use super::Arrivals;
use super::native::audio_err;
use crate::AudioChoice;
use crate::error::SipResult;

/// Whether the speakerphone port override is supported on iOS.
pub(super) fn can_speakerphone(_: &AudioChoice, _: &Arrivals) -> bool {
    true
}

/// The override of [`prepare`] ends with every change of the route. While the sound goes nowhere, as
/// during an interruption, nothing is known yet.
pub(super) fn keeps_loudspeaker() -> bool {
    // SAFETY: a constant of the system framework, never written to.
    let Some(loudspeaker) = (unsafe { AVAudioSessionPortBuiltInSpeaker }) else {
        return true;
    };
    // SAFETY: the session is a singleton whose methods may be called from any thread.
    let outputs = unsafe { AVAudioSession::sharedInstance().currentRoute().outputs() };
    outputs.is_empty()
        || outputs.iter().any(|port| {
            // SAFETY: the description of a port never changes.
            let kind = unsafe { AVAudioSessionPortDescription::portType(&port) };
            *kind == *loudspeaker
        })
}

/// Sets the session up for a call, Bluetooth headsets included, and applies the speakerphone port
/// override. A session that already plays and records was set up by the shell (`CallKit`), which
/// stays in charge of its category.
pub(super) fn prepare(speakerphone: bool) -> SipResult<()> {
    // SAFETY: constants of the system framework, never written to.
    let wanted = unsafe { AVAudioSessionCategoryPlayAndRecord.zip(AVAudioSessionModeVoiceChat) };
    let (category, mode) = wanted.ok_or_else(|| audio_err("no audio session for calls"))?;
    let port = if speakerphone {
        AVAudioSessionPortOverride::Speaker
    } else {
        AVAudioSessionPortOverride::None
    };
    // SAFETY: the session is a singleton whose methods may be called from any thread.
    unsafe {
        let session = AVAudioSession::sharedInstance();
        if *session.category() != *category {
            let options = AVAudioSessionCategoryOptions::AllowBluetoothHFP;
            session
                .setCategory_mode_options_error(category, mode, options)
                .map_err(audio_err)?;
            session.setActive_error(true).map_err(audio_err)?;
        }
        session
            .overrideOutputAudioPort_error(port)
            .map_err(audio_err)
    }
}
