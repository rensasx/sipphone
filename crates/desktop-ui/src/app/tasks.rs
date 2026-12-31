//! Work off the UI thread: the jobs of `app-core`, and OS questions only the shell asks.

use crate::screen::ScreenAction;
use app_core::{AppAction, Job};
use iced::{Task, system};

use super::{ShellMessage, is_mode_dark};
use crate::backend::{
    ASKS_OS_THEME, pick_recording_dir_with_dialog, query_os_dark_mode, query_tray_visible,
};

/// Runs the jobs side by side; each answers with the actions that follow from it.
pub(super) fn run_jobs(jobs: Vec<Job>) -> Task<ShellMessage> {
    Task::batch(
        jobs.into_iter()
            .map(|job| Task::perform(job, ShellMessage::Actions)),
    )
}

pub(super) fn pick_recording_dir_task() -> Task<ShellMessage> {
    Task::perform(
        async { tokio::task::spawn_blocking(pick_recording_dir_with_dialog).await },
        |picked| {
            let dir = picked.ok().flatten();
            ShellMessage::Actions(dir.map(AppAction::SetRecordingDir).into_iter().collect())
        },
    )
}

pub(super) fn detect_system_theme_task() -> Task<ShellMessage> {
    if ASKS_OS_THEME {
        Task::perform(
            async {
                tokio::task::spawn_blocking(query_os_dark_mode)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(true)
            },
            |dark| ShellMessage::Screen(ScreenAction::SystemThemeChanged(dark)),
        )
    } else {
        system::theme()
            .map(|mode| ShellMessage::Screen(ScreenAction::SystemThemeChanged(is_mode_dark(mode))))
    }
}

pub(super) fn check_tray_task() -> Task<ShellMessage> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(query_tray_visible)
                .await
                .ok()
                .flatten()
        },
        ShellMessage::TrayVisibilityChecked,
    )
}
