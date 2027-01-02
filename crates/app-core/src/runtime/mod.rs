//! The running application: applies each action to the state, tells the engine what follows from it,
//! and says which background work has to be done. No shell decides any of this again.

use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use sip_core::{LineId, SipEvent, SipHandle};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::audio::Player;
use crate::effect::{Effect, JobKind, Sound};
use crate::models::{StoredFile, TlsMaterial};
use crate::state::{AppAction, AppState};
use crate::storage::{Storage, secrets_of};

mod calls;
mod engine;
mod jobs;
mod recording;
#[cfg(test)]
mod tests;

pub use jobs::Job;
use jobs::Jobs;

/// The state, the engine and everything that keeps the two together.
pub struct AppCore {
    state: AppState,
    jobs: Jobs,
    player: Player,
    /// Starts once `config.toml` is settled, because it holds the request timeout.
    sip: Option<SipHandle>,
    /// Events of a newly started engine, until the shell takes them.
    events: Option<UnboundedReceiver<SipEvent>>,
    engine_started: Option<Instant>,
    sip_start_failed: bool,
    tls_material: TlsMaterial,
    contacts_mtime: Option<SystemTime>,
    recordings: recording::Recordings,
    /// Background work that follows from the action at hand, until the shell takes it.
    due: Vec<Job>,
    /// The time that a job waits for, because something ends then.
    waits_until: Option<u64>,
    /// What the engine was last told; a new one was told nothing.
    told: Option<engine::Wanted>,
    /// The line whose lamps and lists the engine follows.
    watching: Option<LineId>,
    /// Every command meant for the engine, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub command_log: Vec<sip_core::SipCommand>,
    /// Every sound that was asked for.
    #[cfg(test)]
    sound_log: Vec<Sound>,
}

impl AppCore {
    /// The core with the settings of `data_dir` (`default_data_dir` is the usual one) already in
    /// force, and the jobs that load everything else. A shell draws nothing and starts nothing
    /// before the user's choices are known.
    pub fn new(data_dir: Option<PathBuf>) -> (Self, Vec<Job>) {
        let mut core = Self {
            state: AppState::new(),
            jobs: Jobs::new(Storage::new(data_dir)),
            player: Player::default(),
            sip: None,
            events: None,
            engine_started: None,
            sip_start_failed: false,
            tls_material: TlsMaterial::default(),
            contacts_mtime: None,
            recordings: recording::Recordings::new(),
            due: Vec::new(),
            waits_until: None,
            told: None,
            watching: None,
            #[cfg(any(test, feature = "test-support"))]
            command_log: Vec::new(),
            #[cfg(test)]
            sound_log: Vec::new(),
        };
        let mut load = vec![
            core.jobs.of(JobKind::CheckContactsFile),
            core.jobs.load_saved_lines(),
            core.jobs.of(JobKind::LoadContacts),
            core.jobs.load_saved_history(),
            core.jobs.detect_default_recording_dir(),
            core.jobs.of(JobKind::DetectAudioDevices),
        ];
        let read = core.jobs.read_saved_config();
        if matches!(read.first(), Some(AppAction::ConfigLoaded(_))) {
            for action in read {
                load.extend(core.handle(action));
            }
        } else {
            // The defaults hold already; what follows may start the engine, which needs a runtime.
            load.push(Box::pin(std::future::ready(read)));
        }
        (core, load)
    }

    /// What a shell draws. It changes only through `handle`.
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Lets a test put the state where it needs it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn state_mut(&mut self) -> &mut AppState {
        &mut self.state
    }

    /// The events of an engine that has just started. The shell passes each of them back as
    /// `AppAction::SipEvent`.
    pub fn take_events(&mut self) -> Option<UnboundedReceiver<SipEvent>> {
        self.events.take()
    }

    /// Finishes once the engine has unregistered every line (bounded by its unregister timeout).
    pub fn shutdown(&self) -> impl Future<Output = ()> + Send + use<> {
        let engine = self.sip.clone();
        async move {
            if let Some(engine) = engine {
                engine.shutdown().await;
            }
        }
    }

    /// Applies one action and does everything that follows from it.
    pub fn handle(&mut self, action: AppAction) -> Vec<Job> {
        if matches!(action, AppAction::EndWhatIsDue) {
            self.waits_until = None;
        }
        self.perform(action);
        self.tell_engine();
        self.wait_for_next_end();
        std::mem::take(&mut self.due)
    }

    /// Something of the state ends by itself: a job says when it is time.
    fn wait_for_next_end(&mut self) {
        let end = self.state.next_end();
        if let Some(end) = end
            && self.waits_until != Some(end)
        {
            self.due.push(jobs::at_time(end));
        }
        self.waits_until = end;
    }

    /// Takes what is not a part of the state, and hands everything else to it.
    fn perform(&mut self, action: AppAction) {
        match action {
            AppAction::ContactsFileChecked(mtime) => {
                if mtime != self.contacts_mtime {
                    self.contacts_mtime = mtime;
                    self.carry_out(Effect::Run(JobKind::LoadContacts));
                }
            }
            AppAction::ContactsSaved(mtime) => self.contacts_mtime = mtime,
            AppAction::TlsMaterialLoaded(material) => {
                self.tls_material = material;
                self.start_sip();
            }
            other => self.apply(other),
        }
    }

    /// Changes the state and carries out what follows from it. The state decides, this only does.
    fn apply(&mut self, action: AppAction) {
        for effect in self.state.apply(action) {
            self.carry_out(effect);
        }
    }

    fn carry_out(&mut self, effect: Effect) {
        match effect {
            Effect::Engine(command) => self.command(*command),
            Effect::StartEngine => self.start_sip(),
            Effect::RestartEngine => self.on_engine_stopped(),
            Effect::FindDevicesInUse => self.ask_for_devices(),
            Effect::Dial { number, pickup } => self.dial(number, pickup),
            Effect::Register(line_id) => self.register_sip_line(line_id),
            Effect::RegisterAll { previous } => self.sync_sip_lines(&previous),
            Effect::Unregister(line_id) => self.unregister_sip_line(line_id),
            Effect::Record(call_id) => self.record(call_id),
            Effect::CompleteRecording(call_id) => drop(self.recordings.remove(&call_id)),
            Effect::Save(file) => self.due.push(self.save(file)),
            Effect::Run(kind) => self.due.push(self.jobs.of(kind)),
            Effect::Play(sound) => self.play(sound),
        }
    }

    /// Writes the file with what the state holds now.
    fn save(&self, file: StoredFile) -> Job {
        let state = &self.state;
        match file {
            StoredFile::Config => self.jobs.store_config(state.to_persisted()),
            StoredFile::Lines => {
                let passwords = secrets_of(&state.lines);
                self.jobs.store_lines(state.to_persisted_lines(), passwords)
            }
            StoredFile::Contacts => self.jobs.store_contacts(state.own_contacts()),
        }
    }

    /// Makes a sound; in the tests of this crate it is only written down.
    fn play(&mut self, sound: Sound) {
        #[cfg(test)]
        self.sound_log.push(sound.clone());
        if cfg!(test) {
            return;
        }
        let audio = &self.state.audio_codecs;
        match sound {
            Sound::Ringtone => self
                .player
                .play_ringtone(audio.ringtone, audio.ring_places()),
            Sound::Recording(path) => {
                self.player
                    .play_recording(path, audio.speaker_device.clone());
            }
            Sound::NoRecording => self.player.stop_recording(),
        }
    }
}
