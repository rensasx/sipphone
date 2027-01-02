//! The preferences, and what is close to them: devices, sounds and the files of recordings.

use super::calls::stop_recording;
use super::*;
use crate::models::is_system_default;
use sip_core::{AudioChoice, MAX_VOLUME_PERCENT};

impl AppState {
    /// Handles preference actions; hands back any action it does not own.
    pub(super) fn apply_preference_action(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        let action = self.apply_unsaved(action)?;
        let action = self.apply_sound(action, out)?;
        let action = self.apply_recordings(action, out)?;
        let not_mine = self.apply_saved(action, out);
        if not_mine.is_none() {
            out.push(Effect::Save(StoredFile::Config));
        }
        not_mine
    }

    /// The preferences: whatever is changed here is written to `config.toml`.
    fn apply_saved(&mut self, action: AppAction, out: &mut Vec<Effect>) -> Option<AppAction> {
        let action = self.apply_appearance(action)?;
        let action = self.apply_retention(action, out)?;
        let action = self.apply_call_preference(action)?;
        self.apply_audio_preference(action, out)
    }

    /// What holds only until the application ends.
    fn apply_unsaved(&mut self, action: AppAction) -> Option<AppAction> {
        match action {
            AppAction::ToggleCallWaitingNow => {
                self.call_waiting_now = !self.call_waiting_now;
            }
            AppAction::DefaultRecordingDirDetected(dir) => {
                self.default_recording_dir = dir;
            }
            AppAction::SettingsNotice(notice) => {
                self.settings_notice = Some(notice);
            }
            AppAction::DismissNotice => {
                self.settings_notice = None;
            }
            other => return Some(other),
        }
        None
    }

    /// Theme, language and what the windows show.
    fn apply_appearance(&mut self, action: AppAction) -> Option<AppAction> {
        match action {
            AppAction::SetTheme(mode) => {
                self.theme_mode = mode;
            }
            AppAction::CycleThemeMode => {
                self.theme_mode = match self.theme_mode {
                    ThemeMode::System => ThemeMode::DarkGlass,
                    ThemeMode::DarkGlass => ThemeMode::LightFrost,
                    ThemeMode::LightFrost => ThemeMode::System,
                };
            }
            AppAction::SetLanguage(lang) => {
                self.language = lang;
            }
            AppAction::SetAccent(accent) => {
                self.accent = accent;
            }
            AppAction::SetSurfaceOpacity(opacity) => {
                self.surface_opacity = opacity;
            }
            AppAction::ToggleCompactKeypad => {
                self.compact_keypad = !self.compact_keypad;
            }
            AppAction::ToggleKeypadLetters => {
                self.show_keypad_letters = !self.show_keypad_letters;
            }
            AppAction::ToggleShowDomain => {
                self.show_domain_on_display = !self.show_domain_on_display;
            }
            AppAction::ToggleShowBlf => {
                self.show_blf = !self.show_blf;
            }
            AppAction::ToggleBlfTimer(presence) => match presence {
                Presence::Ringing => self.blf_timers.ringing = !self.blf_timers.ringing,
                Presence::Busy | Presence::Calling | Presence::OnHold => {
                    self.blf_timers.busy = !self.blf_timers.busy;
                }
                Presence::Available => self.blf_timers.available = !self.blf_timers.available,
                Presence::Unknown => {}
            },
            AppAction::SetCallStats(mode) => self.call_stats = mode,
            AppAction::ToggleSeparateConsoleWindow => {
                self.separate_console_window = !self.separate_console_window;
            }
            AppAction::ToggleDockConsole => {
                self.dock_console = !self.dock_console;
            }
            AppAction::ToggleAlwaysOnTop => {
                self.always_on_top = !self.always_on_top;
            }
            AppAction::ToggleExpertMode => self.set_expert_mode(!self.expert_mode),
            other => return Some(other),
        }
        None
    }

    /// How calls behave, how they are recorded and how long the history is kept.
    fn apply_call_preference(&mut self, action: AppAction) -> Option<AppAction> {
        match action {
            AppAction::ToggleCallWaiting => {
                self.call_waiting = !self.call_waiting;
                self.call_waiting_now = self.call_waiting;
            }
            AppAction::SetMediaTimeout(secs) => self.media_timeout_secs = secs,
            AppAction::ToggleAutoAnswer => {
                self.audio_codecs.auto_answer = !self.audio_codecs.auto_answer;
            }
            AppAction::SetRecordingDir(dir) => {
                self.recording_dir = dir;
            }
            AppAction::ClearRecordingDir => {
                self.recording_dir.clear();
            }
            AppAction::ToggleRecordingBeep => {
                self.recording_beep = !self.recording_beep;
            }
            other => return Some(other),
        }
        None
    }

    /// The connected devices, the volumes while a slider moves, and what is only to be heard.
    fn apply_sound(&mut self, action: AppAction, out: &mut Vec<Effect>) -> Option<AppAction> {
        match action {
            AppAction::SetAudioInventory {
                inputs,
                outputs,
                mobile_routing,
            } => {
                let audio = &mut self.audio_codecs;
                audio.mobile_audio_routing = mobile_routing;
                list_devices(&mut audio.mic_device, &mut audio.mic_options, inputs);
                list_devices(
                    &mut audio.speaker_device,
                    &mut audio.speaker_options,
                    outputs,
                );
                out.push(Effect::FindDevicesInUse);
            }
            AppAction::RefreshAudioDevices => out.push(Effect::Run(JobKind::DetectAudioDevices)),
            AppAction::HeadsetSignal(signal) => {
                if self.audio_codecs.log_headset_signals {
                    out.push(Effect::Run(JobKind::LogHeadsetSignal(signal)));
                }
            }
            AppAction::Ring => self.ring(out),
            AppAction::PreviewRingtone => out.push(Effect::Play(Sound::Ringtone)),
            AppAction::SetMicrophoneVolume(percent) => {
                self.audio_codecs.microphone_volume = percent.min(MAX_VOLUME_PERCENT);
            }
            AppAction::SetSpeakerVolume(percent) => {
                self.audio_codecs.speaker_volume = percent.min(MAX_VOLUME_PERCENT);
            }
            other => return Some(other),
        }
        None
    }

    /// Devices, volumes and the ringtone.
    fn apply_audio_preference(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::SelectMicDevice(dev) => {
                self.audio_codecs.mic_device = dev;
                self.use_chosen_devices(out);
            }
            AppAction::SelectSpeakerDevice(dev) => {
                self.audio_codecs.speaker_device = dev;
                self.use_chosen_devices(out);
            }
            AppAction::TogglePreferHeadset => {
                self.audio_codecs.prefer_headset = !self.audio_codecs.prefer_headset;
                self.use_chosen_devices(out);
            }
            AppAction::ToggleSwitchToNewHeadset => {
                self.audio_codecs.switch_to_new_headset = !self.audio_codecs.switch_to_new_headset;
                self.use_chosen_devices(out);
            }
            AppAction::SelectLoudspeaker(dev) => {
                self.audio_codecs.loudspeaker_device = dev;
                self.use_chosen_devices(out);
            }
            AppAction::SelectRingDevice(dev) => {
                self.audio_codecs.ring_device = dev;
            }
            AppAction::ToggleRingOnCallDevice => {
                self.audio_codecs.ring_on_call_device = !self.audio_codecs.ring_on_call_device;
            }
            AppAction::SelectRingtone(ringtone) => {
                self.audio_codecs.ringtone = ringtone;
                out.push(Effect::Play(Sound::Ringtone));
            }
            // The slider has set them already.
            AppAction::StoreVolumes => {}
            AppAction::ToggleNoiseSuppression => {
                self.audio_codecs.noise_suppression = !self.audio_codecs.noise_suppression;
            }
            AppAction::ToggleEchoCancellation => {
                self.audio_codecs.echo_cancellation = !self.audio_codecs.echo_cancellation;
            }
            AppAction::ToggleAutomaticGain => {
                self.audio_codecs.automatic_gain = !self.audio_codecs.automatic_gain;
            }
            other => return Some(other),
        }
        None
    }

    /// The files of recorded calls, and calls that are too old to be kept.
    fn apply_recordings(&mut self, action: AppAction, out: &mut Vec<Effect>) -> Option<AppAction> {
        match action {
            AppAction::RecordingSaved { call_id, path } => {
                // The file is complete only after the call has ended, so its entry is there.
                if let Some(entry) = self.recorded_entry(call_id) {
                    entry.recorded = true;
                    entry.recording_path = Some(path.clone());
                    entry.recording_exists = true;
                    let stored_id = entry.id;
                    out.push(Effect::Run(JobKind::StoreRecordingPath { stored_id, path }));
                }
            }
            // The call must not look recorded.
            AppAction::RecordingFailed { call_id, reason } => {
                out.push(Effect::CompleteRecording(call_id));
                out.push(Effect::engine(stop_recording(call_id)));
                self.settings_notice = Some(Notice::failed(Failure::RecordCall, reason));
            }
            AppAction::PlayRecording(id, path) => {
                self.playing_recording_id = Some(id);
                out.push(Effect::Play(Sound::Recording(path)));
            }
            AppAction::StopRecordingPlayback => {
                self.playing_recording_id = None;
                out.push(Effect::Play(Sound::NoRecording));
            }
            AppAction::PruneCalls(0) => {}
            AppAction::PruneCalls(days) => out.push(Effect::Run(JobKind::PruneCalls(days))),
            other => return Some(other),
        }
        None
    }

    /// A new period holds at once: older calls go now, not only at the next start.
    fn apply_retention(&mut self, action: AppAction, out: &mut Vec<Effect>) -> Option<AppAction> {
        let AppAction::SetHistoryRetention(retention) = action else {
            return Some(action);
        };
        self.history_retention = retention;
        if let Some(days) = retention.days() {
            out.push(Effect::Run(JobKind::PruneCalls(days)));
        }
        None
    }

    /// The devices to use were changed: the call on screen moves to them.
    fn use_chosen_devices(&self, out: &mut Vec<Effect>) {
        out.push(Effect::Run(JobKind::DetectAudioDevices));
        if let Some(call_id) = self.active_call() {
            let audio = self.audio_choice();
            out.push(Effect::engine(SipCommand::StartAudio { call_id, audio }));
        }
    }

    /// The wanted devices. The engine itself takes the default ones while these are not connected.
    pub(crate) fn audio_choice(&self) -> AudioChoice {
        let audio = &self.audio_codecs;
        // Without the name of the device that is the default just now, which may change.
        let wanted = |chosen: &str| {
            let name = if is_system_default(chosen) {
                SYSTEM_DEFAULT
            } else {
                chosen
            };
            name.to_owned()
        };
        AudioChoice {
            microphone: wanted(&audio.mic_device),
            speaker: wanted(&audio.speaker_device),
            prefer_headset: audio.prefer_headset,
            switch_to_new_headset: audio.switch_to_new_headset,
            loudspeaker: audio.loudspeaker_device.clone(),
        }
    }
}

/// Takes over the connected devices; the first one stands for the default. A device that was chosen
/// and is not among them stays chosen. On a phone the names are routes, not devices to wait for.
fn list_devices(chosen: &mut String, options: &mut Vec<String>, found: Vec<String>) {
    let Some(default) = found.first() else {
        return;
    };
    let is_route = !is_system_default(default);
    if is_system_default(chosen) || (is_route && !found.contains(chosen)) {
        chosen.clone_from(default);
    }
    *options = found;
}
