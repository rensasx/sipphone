//! Backups and the recordings folder, chosen by the user in a native dialog.

use std::path::PathBuf;

use app_core::ExportBundle;
use app_core::{read_bundle, write_bundle};

use super::file_dialog::{self, FileFilter};
use crate::error::ShellResult;

const BACKUP_FILTER: FileFilter = FileFilter {
    name: "TOML Config",
    extensions: &["toml"],
};

fn backup_file_name() -> String {
    format!("{}-backup.toml", app_core::APP_NAME.to_lowercase())
}

/// Exports a selective `.toml` bundle to a user-chosen file.
pub fn export_bundle_with_dialog(bundle: &ExportBundle) -> ShellResult<Option<PathBuf>> {
    let Some(path) = file_dialog::save_file(&BACKUP_FILTER, &backup_file_name())? else {
        return Ok(None);
    };
    write_bundle(&path, bundle)?;
    Ok(Some(path))
}

/// Reads a `.toml` backup bundle (or plain `config.toml`) via native file picker.
pub fn import_bundle_with_dialog() -> ShellResult<Option<ExportBundle>> {
    let Some(path) = file_dialog::pick_file(&BACKUP_FILTER)? else {
        return Ok(None);
    };
    Ok(Some(read_bundle(&path)?))
}

/// Opens a native folder picker on desktop; returns `None` on mobile or if cancelled.
pub fn pick_recording_dir_with_dialog() -> Option<String> {
    file_dialog::pick_folder().map(|p| p.display().to_string())
}
