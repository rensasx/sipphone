//! The user's data files: their names, versions, and what is in them.

use serde::{Deserialize, Serialize};

use super::{AppPreferences, SipLine};

/// What this version writes to `config.toml` and `lines.toml`. Raise it when an older version could
/// not read the new file, for example because a setting got one more value: the user then keeps a
/// copy of the old one.
/// 2: `accent` may be `Sky`.
/// 3: `lock_retention_settings` in place of `show_retention_settings`.
pub(crate) const CONFIG_VERSION: u32 = 3;
/// 2: `srtp` may be `Dtls`, `transport` may be `Wss`.
/// 3: `dtmf` and `transport` may be `Auto`.
pub(crate) const LINES_VERSION: u32 = 3;

/// Serializable application preferences saved to `config.toml` (no SIP lines or passwords).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedConfig {
    pub version: u32,
    #[serde(flatten)]
    pub prefs: AppPreferences,
}

/// Explains what can be changed only in the file.
const CONFIG_HEADER: &str = "\
# When a new version of the app changes this file or lines.toml, the old one is kept next to it
# as <file>.old-<date>-<time>. How many days it is kept (restart the app after a change):
#   backup_days = 30
# No copies at all:
#   backup_days = 0

";

/// User data file that must load cleanly before the app may overwrite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredFile {
    Config,
    Lines,
    Contacts,
}

impl StoredFile {
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Config => "config.toml",
            Self::Lines => "lines.toml",
            Self::Contacts => "contacts.json",
        }
    }

    /// Comments the app writes at the top of the file.
    pub(crate) const fn header(self) -> &'static str {
        match self {
            Self::Config => CONFIG_HEADER,
            Self::Lines | Self::Contacts => "",
        }
    }
}

/// Serializable SIP lines saved to `lines.toml` (passwords: OS Keychain; plaintext `password` entry only as a fallback).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedLines {
    pub version: u32,
    pub active_line: usize,
    pub lines: Vec<SipLine>,
}
