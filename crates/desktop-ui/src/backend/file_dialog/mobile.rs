//! Mobile has no file pickers yet: choosing a file is an error the user sees.

use std::path::PathBuf;

use super::FileFilter;
use crate::error::{ShellError, ShellResult};

fn unsupported() -> ShellError {
    ShellError::Io(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "File export and import are not supported on mobile yet",
    ))
}

pub fn save_file(_filter: &FileFilter, _suggested_name: &str) -> ShellResult<Option<PathBuf>> {
    Err(unsupported())
}

pub fn pick_file(_filter: &FileFilter) -> ShellResult<Option<PathBuf>> {
    Err(unsupported())
}

pub fn pick_folder() -> Option<PathBuf> {
    None
}

/// No dialogs here either, so nothing is agreed to.
pub fn confirm(_title: &str, _question: &str) -> bool {
    false
}
