//! Errors of the desktop shell itself; everything below it reports `app_core::AppError`.

use thiserror::Error;

/// What the OS integrations and the file pickers can fail with.
#[derive(Debug, Error)]
pub enum ShellError {
    #[error(transparent)]
    App(#[from] app_core::AppError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Tray error: {0}")]
    Tray(String),
}

pub type ShellResult<T> = Result<T, ShellError>;
