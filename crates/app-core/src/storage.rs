//! The data folder of one app: `config.toml`, `lines.toml`, `contacts.json`, OS Keychain (`keyring-core`) secrets, and TOML export/import.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use chrono::NaiveDateTime;
use serde::de::DeserializeOwned;
use tracing::warn;
use zeroize::Zeroizing;

use crate::calls_db::CallsDb;
use crate::models::DEFAULT_BACKUP_DAYS;
use crate::old_copies;
use crate::outside_file;
use crate::private_file;
use crate::upgrade::{self, Upgraded};
use crate::{AppError, AppResult};
use crate::{
    Contact, ExportBundle, Failure, LineId, Notice, PersistedConfig, PersistedLines, StoredFile,
};

mod keychain;
mod secrets;

use keychain::Keychain;
use secrets::{FileSecrets, lines_toml, secrets_in_file};
pub(crate) use secrets::{LineSecret, secrets_of};

/// A backup with tens of thousands of contacts is smaller.
const MAX_BUNDLE_BYTES: u64 = 32 * 1024 * 1024;

/// The folder of this OS where the app keeps its data, unless the shell names another one.
pub fn default_data_dir() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", sip_core::APP_NAME)?;
    Some(dirs.config_dir().to_path_buf())
}

/// The place of a save among all others. Background jobs finish in any order, so it is taken when the
/// data is copied from the state, not when the job runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SaveTicket(u64);

/// What was read from a file, and what the user has to know about it.
#[derive(Debug)]
pub(crate) struct Loaded<T> {
    pub(crate) data: T,
    pub(crate) notice: Option<Notice>,
}

/// One file of the user. Refuses to save it until it has loaded cleanly, so an unreadable file is
/// never overwritten with defaults.
struct StoreGuard {
    file: StoredFile,
    path: Option<PathBuf>,
    loaded: AtomicBool,
    /// The newest save that has had its turn. Held while the file is written.
    newest: Mutex<Option<SaveTicket>>,
}

impl StoreGuard {
    fn new(file: StoredFile, data_dir: Option<&Path>) -> Self {
        Self {
            file,
            path: data_dir.map(|dir| dir.join(file.file_name())),
            loaded: AtomicBool::new(false),
            newest: Mutex::new(None),
        }
    }

    fn path(&self) -> AppResult<&Path> {
        self.path.as_deref().ok_or(AppError::NoDataDir)
    }

    /// Reads and parses the file; `Ok(None)` means it does not exist yet.
    fn load<T>(&self, parse: impl FnOnce(&str) -> AppResult<T>) -> AppResult<Option<T>> {
        // `lines.toml` may hold passwords.
        let result = match fs::read_to_string(self.path()?).map(Zeroizing::new) {
            Ok(raw) => parse(&raw).map(Some),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        };
        self.loaded.store(result.is_ok(), Ordering::SeqCst);
        result
    }

    /// Like `load`, for a TOML file that another version of the app may have written. It is brought to
    /// this version on the disk too, once a copy of it is safe (`backup_days`; 0: no copy is wanted).
    /// When that fails the data is still used, but the file stays as it is.
    fn load_upgraded<T>(
        &self,
        upgrade: fn(&str) -> AppResult<Option<Upgraded>>,
        parse: impl FnOnce(&str) -> AppResult<T>,
        backup_days: u32,
    ) -> AppResult<Option<Loaded<T>>> {
        // No save comes between reading the old file and writing the new one.
        let _turn = self.lock();
        let read = self.load(|raw| match upgrade(raw)? {
            Some(new) => {
                let data = parse(&new.text)?;
                Ok((data, Some((Zeroizing::new(raw.to_owned()), new))))
            }
            None => Ok((parse(raw)?, None)),
        })?;
        let now = chrono::Local::now().naive_local();
        if let Err(err) = old_copies::remove_older(self.path()?, backup_days, now)
            && !matches!(&err, AppError::Io(io) if io.kind() == ErrorKind::NotFound)
        {
            warn!(file = self.file.file_name(), %err, "old copies not removed");
        }
        let copied_at = (backup_days > 0).then_some(now);
        Ok(read.map(|(data, upgraded)| Loaded {
            data,
            notice: upgraded.and_then(|(old, new)| self.replace(&old, &new, copied_at)),
        }))
    }

    /// Keeps `old` in a copy, if one is wanted, and writes `new` in its place. The answer is for the
    /// user.
    fn replace(
        &self,
        old: &str,
        new: &Upgraded,
        copied_at: Option<NaiveDateTime>,
    ) -> Option<Notice> {
        let file = self.file.file_name();
        let write = || {
            let path = self.path()?;
            let backup = copied_at
                .map(|now| old_copies::keep(path, old, now))
                .transpose()?;
            self.save(&new.text)?;
            Ok::<_, AppError>(backup)
        };
        match write() {
            Ok(backup) => {
                tracing::info!(file, ?backup, reset = ?new.reset, "file upgraded");
                (!new.reset.is_empty()).then_some(Notice::ValuesReset {
                    file: self.file,
                    backup,
                })
            }
            Err(err) => {
                self.loaded.store(false, Ordering::SeqCst);
                warn!(file, reset = ?new.reset, %err, "file not upgraded");
                let failure = match self.file {
                    StoredFile::Config => Failure::SaveSettings,
                    StoredFile::Lines => Failure::SaveLines,
                    StoredFile::Contacts => Failure::SaveContacts,
                };
                Some(Notice::failed(failure, err))
            }
        }
    }

    fn ensure_loaded(&self) -> AppResult<()> {
        if self.loaded.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(AppError::OverwriteBlocked(self.file.file_name()))
        }
    }

    /// Waits for the other saves of this file. `None`: a newer one has had its turn, so this one is
    /// out of date and must write nothing.
    fn turn(&self, ticket: SaveTicket) -> Option<MutexGuard<'_, Option<SaveTicket>>> {
        let mut newest = self.lock();
        if *newest > Some(ticket) {
            return None;
        }
        *newest = Some(ticket);
        Some(newest)
    }

    /// Waits for the other saves of this file, and makes those older than `ticket` out of date.
    fn supersede(&self, ticket: SaveTicket) -> MutexGuard<'_, Option<SaveTicket>> {
        let mut newest = self.lock();
        *newest = (*newest).max(Some(ticket));
        newest
    }

    /// A save that panicked leaves a valid ticket behind, so the later ones go on.
    fn lock(&self) -> MutexGuard<'_, Option<SaveTicket>> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saves the file unless a newer save was there first.
    fn save_in_turn(&self, ticket: SaveTicket, text: &str) -> AppResult<()> {
        match self.turn(ticket) {
            Some(_turn) => self.save(text),
            None => Ok(()),
        }
    }

    /// Writes the file atomically (temp file + rename). Only for the one whose turn it is.
    fn save(&self, text: &str) -> AppResult<()> {
        self.ensure_loaded()?;
        let text = Zeroizing::new([self.file.header(), text].concat());
        let path = self.path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut tmp_path = path.as_os_str().to_owned();
        tmp_path.push(".tmp");
        private_file::write(Path::new(&tmp_path), &text)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

/// Everything kept in one data folder. Nothing here is global: two of them never meet.
pub(crate) struct Storage {
    data_dir: Option<PathBuf>,
    config: StoreGuard,
    lines: StoreGuard,
    contacts: StoreGuard,
    last_ticket: AtomicU64,
    pub(crate) calls: CallsDb,
    keychain: Keychain,
}

impl Storage {
    /// Touches no disk. Without a folder every load and save reports `AppError::NoDataDir`.
    pub(crate) fn new(data_dir: Option<PathBuf>) -> Self {
        let dir = data_dir.as_deref();
        Self {
            config: StoreGuard::new(StoredFile::Config, dir),
            lines: StoreGuard::new(StoredFile::Lines, dir),
            contacts: StoreGuard::new(StoredFile::Contacts, dir),
            last_ticket: AtomicU64::new(0),
            calls: CallsDb::new(dir),
            keychain: Keychain::default(),
            data_dir,
        }
    }

    pub(crate) fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// The next place in the order of saves.
    pub(crate) fn ticket(&self) -> SaveTicket {
        SaveTicket(self.last_ticket.fetch_add(1, Ordering::SeqCst))
    }

    /// How long the user wants copies of older files to stay. Read from the file itself, because the
    /// files are loaded side by side.
    fn backup_days(&self) -> u32 {
        let stored = self.config.path().ok().and_then(|path| {
            let config: toml::Table = toml::from_str(&fs::read_to_string(path).ok()?).ok()?;
            u32::try_from(config.get("backup_days")?.as_integer()?).ok()
        });
        stored.unwrap_or(DEFAULT_BACKUP_DAYS)
    }

    /// Loads preferences from `config.toml`, also one of another version.
    pub(crate) fn load_config(&self) -> AppResult<Option<Loaded<PersistedConfig>>> {
        self.config
            .load_upgraded(upgrade::config, parse_toml, self.backup_days())
    }

    /// Saves preferences atomically to `config.toml`.
    pub(crate) fn save_config(&self, ticket: SaveTicket, cfg: &PersistedConfig) -> AppResult<()> {
        self.config
            .save_in_turn(ticket, &toml::to_string_pretty(cfg)?)
    }

    /// Loads SIP lines from `lines.toml`, also one of another version, and their passwords.
    pub(crate) fn load_lines_and_passwords(&self) -> AppResult<Option<Loaded<PersistedLines>>> {
        let parse = |raw: &str| Ok((parse_toml::<PersistedLines>(raw)?, secrets_in_file(raw)?));
        let days = self.backup_days();
        let read = self.lines.load_upgraded(upgrade::lines, parse, days)?;
        let Some(Loaded {
            data: (mut data, file_passwords),
            notice,
        }) = read
        else {
            return Ok(None);
        };

        for line in &mut data.lines {
            secrets::restore(&self.keychain, line, &file_passwords);
        }

        Ok(Some(Loaded { data, notice }))
    }

    /// Removes a deleted SIP line's stored passwords from the OS Keychain.
    /// Refused while `lines.toml` is unreadable: its line IDs may still own that password.
    /// A save older than `ticket` still knows the line and would store the password again, so it is
    /// made out of date.
    pub(crate) fn delete_line_password(
        &self,
        ticket: SaveTicket,
        line_id: LineId,
    ) -> AppResult<()> {
        self.lines.ensure_loaded()?;
        let _turn = self.lines.supersede(ticket);
        secrets::forget(&self.keychain, line_id)
    }

    /// The passwords that are currently kept in `lines.toml`.
    fn in_lines_file(&self) -> FileSecrets {
        let stored = self
            .lines
            .path()
            .and_then(|path| Ok(Zeroizing::new(fs::read_to_string(path)?)))
            .and_then(|raw| secrets_in_file(&raw));
        stored.unwrap_or_default()
    }

    /// Saves SIP lines to `lines.toml` and their passwords. A line that already keeps its password in
    /// that file stays there (the Keychain is not touched); every other password goes to the OS
    /// Keychain, and one the Keychain refuses is written to the file as plaintext (mode 0600 on Unix).
    /// An out-of-date save touches neither.
    pub(crate) fn save_lines_and_passwords(
        &self,
        ticket: SaveTicket,
        data: &PersistedLines,
        passwords: Vec<LineSecret>,
    ) -> AppResult<()> {
        let Some(_turn) = self.lines.turn(ticket) else {
            return Ok(());
        };
        let in_file = self.in_lines_file();
        let (mut for_file, for_keychain): (Vec<_>, Vec<_>) = passwords
            .into_iter()
            .partition(|secret| in_file.contains_key(&(secret.line_id, secret.kind)));
        for_file.extend(secrets::save_to_keyring(&self.keychain, for_keychain));
        let text = Zeroizing::new(lines_toml(data, &for_file)?);
        self.lines.save(&text)
    }

    /// Returns the last-modified timestamp of `contacts.json`, if it exists.
    pub(crate) fn contacts_modified_time(&self) -> Option<SystemTime> {
        let path = self.contacts.path().ok()?;
        fs::metadata(path).ok()?.modified().ok()
    }

    /// Loads contacts from `contacts.json`.
    pub(crate) fn load_contacts(&self) -> AppResult<Option<Vec<Contact>>> {
        self.contacts.load(parse_json)
    }

    /// Saves contacts atomically to `contacts.json`.
    pub(crate) fn save_contacts(&self, ticket: SaveTicket, contacts: &[Contact]) -> AppResult<()> {
        self.contacts
            .save_in_turn(ticket, &serde_json::to_string_pretty(contacts)?)
    }
}

fn parse_toml<T: DeserializeOwned>(raw: &str) -> AppResult<T> {
    Ok(toml::from_str(raw)?)
}

fn parse_json<T: DeserializeOwned>(raw: &str) -> AppResult<T> {
    Ok(serde_json::from_str(raw)?)
}

/// Writes a backup bundle, readable only by its owner because it may hold passwords.
pub fn write_bundle(path: &Path, bundle: &ExportBundle) -> AppResult<()> {
    let text = Zeroizing::new(toml::to_string_pretty(bundle)?);
    private_file::write(path, &text)
}

/// How a UTF-16 unit is put together from its two bytes.
type UnitOrder = fn([u8; 2]) -> u16;

/// The text of a file that was brought from elsewhere: UTF-8, or UTF-16 with its byte order mark,
/// which Windows tools write when they save a copy.
fn decode_text(bytes: &[u8]) -> AppResult<Zeroizing<String>> {
    let (rest, unit): (&[u8], UnitOrder) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => (rest, u16::from_be_bytes),
        _ => {
            let text = std::str::from_utf8(bytes).map_err(not_text)?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            return Ok(Zeroizing::new(text.to_owned()));
        }
    };
    let (pairs, odd) = rest.as_chunks::<2>();
    if !odd.is_empty() {
        return Err(not_text("a UTF-16 file of an odd length").into());
    }
    let units = Zeroizing::new(pairs.iter().map(|pair| unit(*pair)).collect::<Vec<_>>());
    Ok(Zeroizing::new(
        String::from_utf16(&units).map_err(not_text)?,
    ))
}

fn not_text(err: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, err)
}

/// Reads a `.toml` backup bundle, or a plain `config.toml` as a bundle of settings only.
pub fn read_bundle(path: &Path) -> AppResult<ExportBundle> {
    let bytes = Zeroizing::new(outside_file::read(path, MAX_BUNDLE_BYTES)?);
    let text = decode_text(&bytes)?;
    let raw = text.as_str();

    if let Ok(bundle) = toml::from_str::<ExportBundle>(raw)
        && (bundle.settings.is_some()
            || bundle.lines.is_some()
            || bundle.contacts.is_some()
            || !bundle.passwords.is_empty()
            || !bundle.turn_passwords.is_empty())
    {
        return Ok(bundle);
    }

    let plain: PersistedConfig = toml::from_str(raw)?;
    Ok(ExportBundle {
        version: plain.version,
        settings: Some(plain.prefs),
        lines: None,
        passwords: Vec::new(),
        turn_passwords: Vec::new(),
        contacts: None,
    })
}

#[cfg(test)]
mod tests;
