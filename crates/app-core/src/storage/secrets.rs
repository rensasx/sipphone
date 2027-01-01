//! The passwords of the lines: in the OS Keychain, or in `lines.toml` when the Keychain refuses them.

use std::collections::HashMap;

use keyring_core::Entry;
use tracing::warn;
use zeroize::Zeroizing;

use super::keychain::Keychain;
use crate::{AppError, AppResult, LineId, PersistedLines, SipLine};

const KEYRING_SERVICE: &str = sip_core::APP_NAME;

/// Which password of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SecretKind {
    /// Of the SIP account.
    Sip,
    /// Of the TURN server.
    Turn,
}

impl SecretKind {
    pub const ALL: [Self; 2] = [Self::Sip, Self::Turn];

    /// Where the line has it, and whether one is saved.
    pub fn of(self, line: &mut SipLine) -> (&mut String, &mut bool) {
        match self {
            Self::Sip => (&mut line.password, &mut line.has_password),
            Self::Turn => (&mut line.turn.password, &mut line.turn.has_password),
        }
    }

    /// The table of `[[lines]]` that has its plaintext `password`, when a file has one.
    fn table(self, line: &toml::Value) -> Option<&toml::Table> {
        match self {
            Self::Sip => line.as_table(),
            Self::Turn => line.get("turn")?.as_table(),
        }
    }

    fn table_mut(self, line: &mut toml::Value) -> Option<&mut toml::Table> {
        match self {
            Self::Sip => line.as_table_mut(),
            Self::Turn => line.get_mut("turn")?.as_table_mut(),
        }
    }

    fn keyring_entry(self, keychain: &Keychain, line_id: LineId) -> AppResult<Entry> {
        let name = match self {
            Self::Sip => format!("line-{line_id}"),
            Self::Turn => format!("line-{line_id}-turn"),
        };
        keychain.entry(KEYRING_SERVICE, &name).map_err(in_keyring)
    }
}

/// One password of one line. `Debug` is left out so that it never reaches a log.
#[derive(Clone)]
pub(crate) struct LineSecret {
    pub line_id: LineId,
    pub kind: SecretKind,
    pub text: Zeroizing<String>,
}

fn in_keyring(err: keyring_core::Error) -> AppError {
    AppError::Keyring(err.to_string())
}

/// All passwords that the lines have.
pub(crate) fn secrets_of(lines: &[SipLine]) -> Vec<LineSecret> {
    let mut found = Vec::new();
    for line in lines {
        for (kind, text) in [
            (SecretKind::Sip, &line.password),
            (SecretKind::Turn, &line.turn.password),
        ] {
            if !text.is_empty() {
                found.push(LineSecret {
                    line_id: line.id,
                    kind,
                    text: Zeroizing::new(text.clone()),
                });
            }
        }
    }
    found
}

pub(super) type FileSecrets = HashMap<(LineId, SecretKind), Zeroizing<String>>;

/// Reads the optional plaintext passwords of every `[[lines]]` entry.
pub(super) fn secrets_in_file(raw: &str) -> AppResult<FileSecrets> {
    let value: toml::Value = toml::from_str(raw)?;
    let lines = value.get("lines").and_then(toml::Value::as_array);
    let mut found = FileSecrets::new();
    for line in lines.into_iter().flatten() {
        let Some(id) = stored_line_id(line) else {
            continue;
        };
        for kind in SecretKind::ALL {
            let table = kind.table(line);
            let password = table.and_then(|table| table.get("password")?.as_str());
            if let Some(password) = password.filter(|password| !password.is_empty()) {
                found.insert((id, kind), Zeroizing::new(password.to_owned()));
            }
        }
    }
    Ok(found)
}

/// The `id` of one `[[lines]]` entry.
fn stored_line_id(line: &toml::Value) -> Option<LineId> {
    LineId::parse_str(line.get("id")?.as_str()?).ok()
}

/// Gives a loaded line its passwords. One that the file has is used and the Keychain is not touched.
pub(super) fn restore(keychain: &Keychain, line: &mut SipLine, in_file: &FileSecrets) {
    let id = line.id;
    for kind in SecretKind::ALL {
        let (password, is_saved) = kind.of(line);
        if let Some(secret) = in_file.get(&(id, kind)) {
            password.clone_from(secret);
            *is_saved = true;
        } else if *is_saved {
            let entry = kind.keyring_entry(keychain, id);
            match entry.and_then(|entry| entry.get_password().map_err(in_keyring)) {
                Ok(secret) => *password = secret,
                Err(err) => warn!(line_id = %id, ?kind, %err, "failed to load a password"),
            }
        }
    }
}

/// Stores each password in the OS Keychain and returns the ones it could not store.
pub(super) fn save_to_keyring(keychain: &Keychain, secrets: Vec<LineSecret>) -> Vec<LineSecret> {
    let mut failed = Vec::new();
    for secret in secrets {
        let entry = secret.kind.keyring_entry(keychain, secret.line_id);
        let stored = entry.and_then(|entry| entry.set_password(&secret.text).map_err(in_keyring));
        if let Err(err) = stored {
            let (line_id, kind) = (secret.line_id, secret.kind);
            warn!(%line_id, ?kind, %err, "a password goes to lines.toml: the OS keyring refused it");
            failed.push(secret);
        }
    }
    failed
}

/// Removes the passwords of a line from the OS Keychain. All are tried; the first refusal is told.
pub(super) fn forget(keychain: &Keychain, line_id: LineId) -> AppResult<()> {
    let mut result = Ok(());
    for kind in SecretKind::ALL {
        let deleted = kind.keyring_entry(keychain, line_id).and_then(|entry| {
            match entry.delete_credential() {
                Err(keyring_core::Error::NoEntry) => Ok(()),
                deleted => deleted.map_err(in_keyring),
            }
        });
        if let Err(err) = deleted {
            warn!(%line_id, ?kind, %err, "failed to delete a password from OS keyring");
            result = result.and(Err(err));
        }
    }
    result
}

/// Serializes the lines, adding a plaintext `password` entry for each given password.
pub(super) fn lines_toml(data: &PersistedLines, secrets: &[LineSecret]) -> AppResult<String> {
    let mut value = toml::Value::try_from(data)?;
    let lines = value.get_mut("lines").and_then(toml::Value::as_array_mut);
    for line in lines.into_iter().flatten() {
        let id = stored_line_id(line);
        for secret in secrets.iter().filter(|secret| Some(secret.line_id) == id) {
            if let Some(table) = secret.kind.table_mut(line) {
                let text = toml::Value::String(secret.text.to_string());
                table.insert(String::from("password"), text);
            }
        }
    }
    Ok(toml::to_string_pretty(&value)?)
}
