//! What the shell itself does for an action: windows, the clipboard, dialogs and native menus.

use iced::{Task, clipboard, window};

use super::tasks::{detect_system_theme_task, pick_recording_dir_task};
use super::{Shell, ShellMessage};
use crate::backend::{
    AppMenu, AppMenuLabels, Headset, export_bundle_with_dialog, import_bundle_with_dialog,
};
use crate::screen::{ConsoleTab, NavTab, PendingImport, ScreenAction, support_info};
use crate::ui::i18n;
use crate::ui::widgets::statistics::report;
use app_core::{AppAction, Failure, Notice, ThemeMode};

impl Shell {
    /// The shell's own part of a change on screen: windows, the clipboard and dialogs.
    pub(super) fn follow_screen_action(&mut self, action: &ScreenAction) -> Task<ShellMessage> {
        match action {
            ScreenAction::SetInCallPanel(_) => {
                // Picking a transfer target needs the contacts and history beside the call.
                if !self.view_state().is_transferring()
                    || !self.core.state().console_beside()
                    || self.blf_id.is_some()
                {
                    return Task::none();
                }
                self.screen.console_tab = ConsoleTab::Contacts;
                self.open_console_beside_main_task()
            }
            ScreenAction::ToggleConsoleTab(tab) => self.toggle_console(*tab),
            ScreenAction::OpenSettings | ScreenAction::OpenEditLineModal(_) => {
                self.raise_settings_task()
            }
            ScreenAction::QuitApp => self.quit_task(),
            ScreenAction::PasteToDialer => clipboard::read().map(|opt| {
                ShellMessage::Screen(ScreenAction::ApplyPastedText(opt.unwrap_or_default()))
            }),
            ScreenAction::PasteAndCall => clipboard::read().map(|opt| {
                ShellMessage::Screen(ScreenAction::ApplyPasteAndCall(opt.unwrap_or_default()))
            }),
            ScreenAction::CopyDialInput if !self.screen.dial_input.is_empty() => {
                clipboard::write(self.screen.dial_input.clone())
            }
            ScreenAction::CopyCallId(call_id) => {
                let statistics = self.core.state().call_statistics(*call_id);
                statistics.map_or_else(Task::none, |statistics| {
                    clipboard::write(statistics.sip_call_id.clone())
                })
            }
            ScreenAction::CopyStatistics(call_id) => {
                report(self.core.state(), *call_id).map_or_else(Task::none, clipboard::write)
            }
            ScreenAction::CopySupportInfo => clipboard::write(support_info(self.core.state())),
            ScreenAction::BrowseRecordingDir => pick_recording_dir_task(),
            ScreenAction::ExportSettings => {
                let bundle = self.core.state().to_export_bundle(self.screen.backup_sel);
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || export_bundle_with_dialog(&bundle))
                            .await
                            .ok()
                    },
                    |opt| match opt {
                        Some(Ok(Some(_))) => {
                            ShellMessage::Action(AppAction::SettingsNotice(Notice::BackupExported))
                        }
                        Some(Ok(None)) | None => ShellMessage::Actions(Vec::new()),
                        Some(Err(err)) => ShellMessage::Action(AppAction::SettingsNotice(
                            Notice::failed(Failure::ExportBackup, err),
                        )),
                    },
                )
            }
            ScreenAction::ImportSettings => {
                let selection = self.screen.backup_sel;
                Task::perform(
                    async {
                        tokio::task::spawn_blocking(import_bundle_with_dialog)
                            .await
                            .ok()
                    },
                    move |opt| match opt {
                        Some(Ok(Some(bundle))) => {
                            let read = PendingImport { bundle, selection };
                            ShellMessage::Screen(ScreenAction::BackupRead(Box::new(read)))
                        }
                        Some(Ok(None)) | None => ShellMessage::Actions(Vec::new()),
                        Some(Err(err)) => ShellMessage::Action(AppAction::SettingsNotice(
                            Notice::failed(Failure::ImportBackup, err),
                        )),
                    },
                )
            }
            _ => Task::none(),
        }
    }

    /// The shell's own part of an action that `app-core` has already handled.
    pub(super) fn follow_action(&mut self, action: &AppAction) -> Task<ShellMessage> {
        match action {
            AppAction::ToggleSeparateConsoleWindow => {
                if self.core.state().separate_console_window {
                    return Task::none();
                }
                self.blf_id.take().map_or_else(Task::none, window::close)
            }
            AppAction::ToggleAlwaysOnTop => {
                let level = if self.core.state().always_on_top {
                    window::Level::AlwaysOnTop
                } else {
                    window::Level::Normal
                };
                let ids = [Some(self.main_id), self.blf_id, self.settings_id];
                Task::batch(
                    ids.into_iter()
                        .flatten()
                        .chain(self.statistics_windows.values().copied())
                        .map(|id| window::set_level(id, level)),
                )
            }
            AppAction::ConfigLoaded(_) | AppAction::SetLanguage(_) => {
                self.refresh_app_menu();
                Task::none()
            }
            AppAction::SetTheme(ThemeMode::System) | AppAction::CycleThemeMode
                if self.core.state().theme_mode == ThemeMode::System =>
            {
                detect_system_theme_task()
            }
            _ => Task::none(),
        }
    }

    /// Shows a console tab: in the main window, or in the console window, which a second click closes.
    fn toggle_console(&mut self, tab: ConsoleTab) -> Task<ShellMessage> {
        if !self.core.state().console_beside() {
            let target = match tab {
                ConsoleTab::Contacts => NavTab::Contacts,
                ConsoleTab::History => NavTab::History,
                ConsoleTab::Parking => NavTab::Parking,
            };
            return self.dispatch_screen(ScreenAction::SelectNav(target));
        }
        if self.screen.console_tab == tab
            && let Some(blf) = self.blf_id.take()
        {
            return window::close(blf);
        }
        self.screen.console_tab = tab;
        if self.blf_id.is_some() {
            Task::none()
        } else {
            self.open_console_beside_main_task()
        }
    }

    /// Quits once the SIP engine has unregistered every line and the headset shows no call.
    pub(super) fn quit_task(&self) -> Task<ShellMessage> {
        let headset = self.headset.as_ref().map(Headset::stop);
        let engine = self.core.shutdown();
        let lights_out = async move {
            if let Some(headset) = headset {
                headset.await;
            }
        };
        let done = async move { tokio::join!(engine, lights_out) };
        Task::perform(done, |_| ShellMessage::Quit)
    }

    /// (Re)installs the native app menu bar in the active UI language (main thread only).
    pub(super) fn refresh_app_menu(&mut self) {
        let s = i18n::strings(self.core.state().language);
        let labels = AppMenuLabels {
            edit: s.menu_edit,
            window: s.menu_window,
        };
        match AppMenu::install(i18n::APP_NAME, labels) {
            Ok(menu) => self.app_menu = Some(menu),
            Err(err) => tracing::warn!(%err, "failed to install app menu"),
        }
    }
}
