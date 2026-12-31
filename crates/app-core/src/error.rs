//! Typed application errors for storage, SQLite CDR database, OS keyring, and audio.

use thiserror::Error;

/// Unified error type returned by backend persistence, keyring, and audio operations.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("the data folder is unavailable")]
    NoDataDir,

    #[error(
        "{0} could not be read or backed up, so it was not overwritten; fix it and restart {app}",
        app = sip_core::APP_NAME
    )]
    OverwriteBlocked(&'static str),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("TOML serialization error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("TOML deserialization error: {0}")]
    TomlDeserialize(#[from] toml::de::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("SQLite mutex is poisoned")]
    DbLock,

    #[error("Keyring error: {0}")]
    Keyring(String),

    #[error("Audio error: {0}")]
    Audio(String),

    #[error("Invalid retention window: {0} days")]
    InvalidRetention(u64),
}

pub type AppResult<T> = Result<T, AppError>;
