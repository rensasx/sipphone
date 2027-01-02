//! Background work: files, the call log and device lists. A job never blocks the caller; it answers
//! with the actions that follow from its result.

use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sip_core::LineId;
use tokio::task::spawn_blocking;

use crate::audio::enumerate_audio_devices;
use crate::effect::JobKind;
use crate::headset_log;
use crate::models::TlsMaterial;
use crate::models::{
    CallLogEntry, Contact, Failure, HeadsetSignal, Notice, PersistedConfig, PersistedLines,
    StoredFile,
};
use crate::recording::RecordingFolder;
use crate::state::{AppAction, now_epoch_secs};
use crate::storage::{LineSecret, Loaded, Storage};
use crate::tls_files::read_tls_material;
use crate::{AppError, AppResult};

/// Work for the shell to run on its Tokio runtime; it hands the actions back to `AppCore::handle`.
pub type Job = Pin<Box<dyn Future<Output = Vec<AppAction>> + Send>>;

/// Runs `work` on a blocking thread and turns its result into actions.
pub(super) fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) -> Vec<AppAction> + Send + 'static,
) -> Job {
    Box::pin(async move {
        match spawn_blocking(work).await {
            Ok(result) => done(result),
            Err(err) => {
                tracing::error!(%err, "a background job failed");
                Vec::new()
            }
        }
    })
}

/// The longest that a job sleeps at once: the clock may be set, and a computer that slept has lost time.
const LONGEST_SLEEP: Duration = Duration::from_secs(30);

/// Answers once the clock shows `end`, in seconds since the Unix epoch.
pub(super) fn at_time(end: u64) -> Job {
    Box::pin(async move {
        loop {
            let left = Duration::from_secs(end.saturating_sub(now_epoch_secs()));
            if left.is_zero() {
                return vec![AppAction::EndWhatIsDue];
            }
            tokio::time::sleep(left.min(LONGEST_SLEEP)).await;
        }
    })
}

/// Logs a failure and tells the user about it.
fn failed(failure: Failure, err: &AppError) -> Vec<AppAction> {
    tracing::warn!(?failure, %err, "a background job failed");
    vec![AppAction::SettingsNotice(Notice::failed(failure, err))]
}

/// Hands over what was loaded, then what the user has to know about it.
/// Whether the file was loaded, is missing, or cannot be read.
fn what_was_read<T>(
    file: StoredFile,
    read: AppResult<Option<T>>,
    loaded: fn(T) -> Vec<AppAction>,
) -> Vec<AppAction> {
    match read {
        Ok(Some(data)) => loaded(data),
        Ok(None) => vec![AppAction::FileMissing(file)],
        Err(err) => {
            tracing::error!(file = file.file_name(), %err, "failed to load file");
            vec![AppAction::FileUnreadable(file)]
        }
    }
}

fn with_notice<T>(loaded: Loaded<T>, action: fn(T) -> AppAction) -> Vec<AppAction> {
    let notice = loaded.notice.map(AppAction::SettingsNotice);
    [action(loaded.data)].into_iter().chain(notice).collect()
}

fn detect_audio_devices() -> Job {
    blocking(enumerate_audio_devices, |found| {
        vec![AppAction::SetAudioInventory {
            inputs: found.inputs,
            outputs: found.outputs,
            mobile_routing: found.is_mobile_routing,
        }]
    })
}

/// Makes the jobs that read and write the user's data.
pub(super) struct Jobs {
    storage: Arc<Storage>,
}

impl Jobs {
    pub(super) fn new(storage: Storage) -> Self {
        Self {
            storage: Arc::new(storage),
        }
    }

    /// Where recordings go when the user chose `chosen` (empty: nothing).
    pub(super) fn recording_folder(&self, chosen: String) -> RecordingFolder {
        RecordingFolder {
            chosen,
            data_dir: self.storage.data_dir().map(Path::to_path_buf),
        }
    }

    /// Runs `work` on the stored data, on a blocking thread.
    fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Storage) -> T + Send + 'static,
        done: impl FnOnce(T) -> Vec<AppAction> + Send + 'static,
    ) -> Job {
        let storage = Arc::clone(&self.storage);
        blocking(move || work(&storage), done)
    }

    /// Loads a user data file and reports whether it was loaded, missing, or unreadable.
    fn load_file<T: Send + 'static>(
        &self,
        file: StoredFile,
        load: fn(&Storage) -> AppResult<Option<T>>,
        loaded: fn(T) -> Vec<AppAction>,
    ) -> Job {
        let storage = Arc::clone(&self.storage);
        Box::pin(async move {
            match spawn_blocking(move || load(&storage)).await {
                Ok(read) => what_was_read(file, read, loaded),
                Err(err) => {
                    tracing::error!(file = file.file_name(), %err, "file load job failed");
                    vec![AppAction::FileUnreadable(file)]
                }
            }
        })
    }

    /// The work that follows from an action.
    pub(super) fn of(&self, kind: JobKind) -> Job {
        match kind {
            JobKind::DetectAudioDevices => detect_audio_devices(),
            JobKind::LoadTls {
                ca_path,
                cert_path,
                key_path,
            } => self.load_tls_material(ca_path, cert_path, key_path),
            JobKind::CheckContactsFile => self.check_contacts_file(),
            JobKind::LoadContacts => self.load_saved_contacts(),
            JobKind::StoreCalls(oldest_first) => self.store_calls(oldest_first),
            JobKind::StoreRecordingPath { stored_id, path } => {
                self.store_recording_path(stored_id, path)
            }
            JobKind::RemoveCall(id) => self.remove_call(id),
            JobKind::RemoveAllCalls => self.remove_all_calls(),
            JobKind::PruneCalls(days) => self.prune_calls(days),
            JobKind::MeasureCallsDb => self.refresh_db_stats(),
            JobKind::ForgetLinePassword(line_id) => self.forget_line_password(line_id),
            JobKind::LogHeadsetSignal(signal) => self.log_headset_signal(signal),
        }
    }

    fn check_contacts_file(&self) -> Job {
        self.blocking(Storage::contacts_modified_time, |mtime| {
            vec![AppAction::ContactsFileChecked(mtime)]
        })
    }

    /// A failure is only logged: nobody waits for this file.
    fn log_headset_signal(&self, signal: HeadsetSignal) -> Job {
        self.blocking(
            move |storage| headset_log::append(storage.data_dir(), &signal),
            |result| {
                if let Err(err) = result {
                    tracing::warn!(%err, "the signal of a headset could not be written down");
                }
                Vec::new()
            },
        )
    }

    pub(super) fn store_config(&self, cfg: PersistedConfig) -> Job {
        let ticket = self.storage.ticket();
        self.blocking(
            move |storage| storage.save_config(ticket, &cfg),
            |result| match result {
                Ok(()) => Vec::new(),
                Err(err) => failed(Failure::SaveSettings, &err),
            },
        )
    }

    pub(super) fn store_lines(&self, lines: PersistedLines, passwords: Vec<LineSecret>) -> Job {
        let ticket = self.storage.ticket();
        self.blocking(
            move |storage| storage.save_lines_and_passwords(ticket, &lines, passwords),
            |result| match result {
                Ok(()) => Vec::new(),
                Err(err) => failed(Failure::SaveLines, &err),
            },
        )
    }

    /// Make it before the job that stores the lines without this one: it puts off older saves only.
    fn forget_line_password(&self, line_id: LineId) -> Job {
        let ticket = self.storage.ticket();
        self.blocking(
            move |storage| storage.delete_line_password(ticket, line_id),
            move |result| {
                if let Err(err) = result {
                    tracing::warn!(%line_id, %err, "failed to remove deleted line password");
                }
                Vec::new()
            },
        )
    }

    pub(super) fn store_contacts(&self, contacts: Vec<Contact>) -> Job {
        let ticket = self.storage.ticket();
        self.blocking(
            move |storage| {
                storage.save_contacts(ticket, &contacts)?;
                Ok::<_, AppError>(storage.contacts_modified_time())
            },
            |result| match result {
                Ok(mtime) => vec![AppAction::ContactsSaved(mtime)],
                Err(err) => failed(Failure::SaveContacts, &err),
            },
        )
    }

    /// Writes finished calls one after another, so the rows keep the order the calls ended in.
    fn store_calls(&self, oldest_first: Vec<CallLogEntry>) -> Job {
        self.blocking(
            move |storage| {
                oldest_first
                    .into_iter()
                    .map(|entry| (entry.id, storage.calls.insert(&entry)))
                    .collect::<Vec<_>>()
            },
            |results| {
                results
                    .into_iter()
                    .flat_map(|(local_id, result)| match result {
                        Ok(stored_id) => vec![AppAction::CallStored {
                            local_id,
                            stored_id,
                        }],
                        Err(err) => failed(Failure::SaveCall, &err),
                    })
                    .collect()
            },
        )
    }

    fn remove_call(&self, id: u64) -> Job {
        self.blocking(
            move |storage| {
                if let Err(err) = storage.calls.delete(id) {
                    tracing::warn!(id, %err, "failed to delete call from calls.db");
                }
                storage.calls.stats()
            },
            |stats| vec![AppAction::CallsDbStatsUpdated(stats)],
        )
    }

    fn remove_all_calls(&self) -> Job {
        self.blocking(
            |storage| {
                if let Err(err) = storage.calls.clear() {
                    tracing::warn!(%err, "failed to clear calls.db");
                }
                storage.calls.stats()
            },
            |stats| vec![AppAction::CallsDbStatsUpdated(stats)],
        )
    }

    fn prune_calls(&self, days: u64) -> Job {
        self.blocking(
            move |storage| {
                let removed = storage.calls.prune_older_than(days)?;
                Ok::<_, AppError>((removed, storage.calls.load()?))
            },
            move |result| match result {
                Ok((removed, history)) => {
                    tracing::info!(removed, days, "pruned old call records");
                    vec![AppAction::HistoryLoaded(history)]
                }
                Err(err) => failed(Failure::PruneCalls, &err),
            },
        )
    }

    fn refresh_db_stats(&self) -> Job {
        self.blocking(
            |storage| storage.calls.stats(),
            |stats| vec![AppAction::CallsDbStatsUpdated(stats)],
        )
    }

    /// `config.toml`, read here and now: only for the start, before there is anything to block.
    pub(super) fn read_saved_config(&self) -> Vec<AppAction> {
        let read = self.storage.load_config();
        what_was_read(StoredFile::Config, read, |config| {
            with_notice(config, |config| AppAction::ConfigLoaded(Box::new(config)))
        })
    }

    pub(super) fn load_saved_lines(&self) -> Job {
        self.load_file(
            StoredFile::Lines,
            Storage::load_lines_and_passwords,
            |lines| with_notice(lines, AppAction::LinesLoaded),
        )
    }

    fn load_saved_contacts(&self) -> Job {
        self.load_file(StoredFile::Contacts, Storage::load_contacts, |contacts| {
            vec![AppAction::ContactsLoaded(contacts)]
        })
    }

    pub(super) fn load_saved_history(&self) -> Job {
        self.blocking(
            |storage| storage.calls.load(),
            |result| match result {
                Ok(history) => vec![AppAction::HistoryLoaded(history)],
                Err(err) => {
                    tracing::warn!(%err, "failed to load calls.db");
                    Vec::new()
                }
            },
        )
    }

    /// At startup: creates the OS default recordings folder if missing and keeps it for display.
    pub(super) fn detect_default_recording_dir(&self) -> Job {
        let folder = self.recording_folder(String::new());
        blocking(
            move || folder.prepare(),
            |result| match result {
                Ok(dir) => vec![AppAction::DefaultRecordingDirDetected(
                    dir.display().to_string(),
                )],
                Err(err) => {
                    tracing::warn!(%err, "cannot resolve the default recordings folder");
                    Vec::new()
                }
            },
        )
    }

    fn store_recording_path(&self, stored_id: u64, path: String) -> Job {
        self.blocking(
            move |storage| storage.calls.set_recording(stored_id, &path),
            |result| {
                if let Err(err) = result {
                    tracing::warn!(%err, "failed to save recording path to calls.db");
                }
                Vec::new()
            },
        )
    }

    /// Always answers, because the engine starts only once the TLS files are settled.
    fn load_tls_material(&self, ca_path: String, cert_path: String, key_path: String) -> Job {
        let storage = Arc::clone(&self.storage);
        Box::pin(async move {
            let read =
                move || read_tls_material(storage.data_dir(), &ca_path, &cert_path, &key_path);
            let material = spawn_blocking(read).await.unwrap_or_else(|err| {
                tracing::error!(%err, "reading the TLS files failed");
                TlsMaterial::default()
            });
            vec![AppAction::TlsMaterialLoaded(material)]
        })
    }
}

#[cfg(test)]
mod tests;
