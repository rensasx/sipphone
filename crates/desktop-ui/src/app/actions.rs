//! What the shell itself does for an action: windows, the clipboard, dialogs and native menus.

use iced::{Task, clipboard, window};

use super::tasks::{detect_system_theme_task, pick_recording_dir_task};
use super::windows::level_of;
use super::{Shell, ShellMessage};
use crate::backend::{
    AppMenu, AppMenuLabels, Headset, export_bundle_with_dialog, import_bundle_with_dialog,
    set_quitting,
};
use crate::screen::{ConsoleTab, NavTab, PendingImport, ScreenAction, support_info};
use crate::ui::i18n;
use crate::ui::widgets::statistics::report;
use app_core::{AppAction, AppState, Failure, Language, Notice, ThemeMode};

/// The settings that the windows and the menus are made by.
#[derive(Debug, Clone, Copy)]
pub(super) struct ShellSettings {
    always_on_top: bool,
    language: Language,
    theme_mode: ThemeMode,
}

impl ShellSettings {
    pub(super) fn of(state: &AppState) -> Self {
        Self {
            always_on_top: state.always_on_top,
            language: state.language,
            theme_mode: state.theme_mode,
        }
    }
}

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
            ScreenAction::AskQuit => self.ask_quit_task(),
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

    /// What the shell has to do when a setting is no longer what it was, whatever changed it: its
    /// switch or an imported backup.
    pub(super) fn follow_settings(&mut self, before: ShellSettings) -> Task<ShellMessage> {
        let now = ShellSettings::of(self.core.state());
        let mut tasks = Vec::new();
        if now.always_on_top != before.always_on_top {
            let level = level_of(now.always_on_top);
            tasks.extend(self.app_windows().map(|id| window::set_level(id, level)));
        }
        if !self.core.state().console_beside() {
            tasks.extend(self.blf_id.take().map(window::close));
        }
        if now.language != before.language {
            self.refresh_app_menu();
        }
        if now.theme_mode != before.theme_mode && now.theme_mode == ThemeMode::System {
            tasks.push(detect_system_theme_task());
        }
        Task::batch(tasks)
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

    /// Brings the main window with the question whether to quit to the front. Mobile quits
    /// at once: there the OS closes apps.
    pub(super) fn ask_quit_task(&mut self) -> Task<ShellMessage> {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            return self.quit_task();
        }
        let shown = self.restore_all_windows_task();
        Task::batch([shown, window::gain_focus(self.main_id)])
    }

    /// Quits once the SIP engine has unregistered every line and the headset shows no call.
    pub(super) fn quit_task(&self) -> Task<ShellMessage> {
        set_quitting();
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
