//! The headset follows the call on screen, and its buttons act on it.

use app_core::{AppAction, AppState, CallState};
use iced::Task;

use super::{Shell, ShellMessage};
use crate::backend::{Headset, HeadsetButton, HeadsetLights};

/// How far one press of a volume button moves the speaker volume.
const VOLUME_STEP_PERCENT: u16 = 10;

/// Without the headset's buttons the phone still works, so a failure is only logged.
pub(super) fn start_headset() -> Option<Headset> {
    Headset::start()
        .inspect_err(|err| tracing::warn!(%err, "the buttons of headsets cannot be used"))
        .ok()
}

impl Shell {
    pub(super) fn sync_headset(&mut self) {
        let lights = lights(self.core.state());
        if let Some(headset) = &mut self.headset {
            headset.show(lights);
            headset.report_unknown(self.core.state().audio_codecs.log_headset_signals);
        }
    }

    pub(super) fn take_headset_buttons(&mut self) -> Task<ShellMessage> {
        let mut tasks = Vec::new();
        while let Some(button) = self.headset.as_ref().and_then(Headset::take_button) {
            tasks.push(self.headset_button(button));
        }
        while let Some(signal) = self.headset.as_ref().and_then(Headset::take_unknown) {
            tasks.push(self.dispatch(AppAction::HeadsetSignal(signal)));
        }
        Task::batch(tasks)
    }

    /// A button means what it meant when it was pressed: one that was to end a call never answers
    /// the next one.
    fn headset_button(&mut self, button: HeadsetButton) -> Task<ShellMessage> {
        let volume = self.core.state().audio_codecs.speaker_volume;
        let action = match (button, &self.core.state().call_state) {
            (HeadsetButton::Answer, CallState::Incoming { .. }) => AppAction::AcceptCall,
            (HeadsetButton::HangUp, CallState::Dialing { .. } | CallState::Active { .. }) => {
                AppAction::HangupCall
            }
            (HeadsetButton::Mute, CallState::Active { .. }) => AppAction::ToggleMute,
            (HeadsetButton::Louder, CallState::Dialing { .. } | CallState::Active { .. }) => {
                return self.set_speaker_volume(volume.saturating_add(VOLUME_STEP_PERCENT));
            }
            (HeadsetButton::Quieter, CallState::Dialing { .. } | CallState::Active { .. }) => {
                return self.set_speaker_volume(volume.saturating_sub(VOLUME_STEP_PERCENT));
            }
            _ => return Task::none(),
        };
        self.dispatch(action)
    }

    /// Unlike a slider, a button is let go at once, so the volume is saved right away.
    fn set_speaker_volume(&mut self, percent: u16) -> Task<ShellMessage> {
        let set = self.dispatch(AppAction::SetSpeakerVolume(percent));
        Task::batch([set, self.dispatch(AppAction::StoreVolumes)])
    }
}

/// `None` while there is no call.
fn lights(state: &AppState) -> Option<HeadsetLights> {
    let nothing = HeadsetLights::default();
    match state.call_state {
        CallState::Idle => None,
        CallState::Incoming { .. } => Some(HeadsetLights {
            ring: state.rings_aloud(),
            ..nothing
        }),
        CallState::Dialing { .. } => Some(HeadsetLights {
            off_hook: true,
            ..nothing
        }),
        CallState::Active { muted, .. } => Some(HeadsetLights {
            off_hook: true,
            mute: muted,
            ..nothing
        }),
    }
}

#[cfg(test)]
mod tests;
