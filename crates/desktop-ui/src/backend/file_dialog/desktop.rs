//! `rfd` pickers for macOS, Windows and Linux. `None` means the user cancelled.

use std::path::PathBuf;

use super::FileFilter;
use crate::error::ShellResult;

pub fn save_file(filter: &FileFilter, suggested_name: &str) -> ShellResult<Option<PathBuf>> {
    Ok(rfd::FileDialog::new()
        .add_filter(filter.name, filter.extensions)
        .set_file_name(suggested_name)
        .save_file())
}

pub fn pick_file(filter: &FileFilter) -> ShellResult<Option<PathBuf>> {
    Ok(rfd::FileDialog::new()
        .add_filter(filter.name, filter.extensions)
        .pick_file())
}

pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}

/// A question with "OK" and "Cancel"; `true` for "OK".
pub fn confirm(title: &str, question: &str) -> bool {
    let answer = rfd::MessageDialog::new()
        .set_title(title)
        .set_description(question)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show();
    answer == rfd::MessageDialogResult::Ok
}
