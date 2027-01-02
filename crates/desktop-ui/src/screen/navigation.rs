//! Tabs, menus and the order in which Escape closes things.

use app_core::Notice;

use super::*;

impl ScreenState {
    /// Handles navigation actions; hands back any action it does not own.
    pub(super) fn apply_navigation(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            // The shell does these: windows, dialogs and quitting.
            ScreenAction::QuitApp | ScreenAction::BrowseRecordingDir => {}
            ScreenAction::AskQuit => self.asking_quit = true,
            ScreenAction::CancelQuit => self.asking_quit = false,
            // The shell shows the tab, in this window or beside it.
            ScreenAction::ToggleConsoleTab(_) => self.close_dropdowns(),
            ScreenAction::SystemThemeChanged(dark) => self.system_dark = dark,
            ScreenAction::SetConsoleTab(tab) => self.console_tab = tab,
            ScreenAction::SelectNav(tab) => {
                self.nav = tab;
                self.uncover_phone();
                self.close_dropdowns();
            }
            ScreenAction::ToggleLineMenu => {
                let open = !self.line_menu_open;
                self.close_dropdowns();
                self.line_menu_open = open;
            }
            ScreenAction::ToggleAppMenu => {
                let open = !self.app_menu_open;
                self.close_dropdowns();
                self.dial_context_menu = false;
                self.app_menu_open = open;
            }
            ScreenAction::DismissMenus => self.close_dropdowns(),
            ScreenAction::EscapePressed => self.escape(app, ask),
            ScreenAction::SetInCallPanel(panel) => {
                self.in_call_panel = if self.in_call_panel == panel {
                    InCallPanel::Actions
                } else {
                    panel
                };
            }
            ScreenAction::TransferTargetChanged(typed) => self.transfer_input = typed,
            ScreenAction::OpenSettings => self.open_settings(ask),
            ScreenAction::EditStatusList => {
                self.settings_tab = SettingsTab::Calls;
                self.open_settings(ask);
            }
            ScreenAction::SelectSettingsTab(tab) => {
                self.settings_tab = tab;
                self.keep_settings_open();
                ask.push(AppAction::DismissNotice);
            }
            ScreenAction::CloseSettings => {
                self.close_settings(ask);
            }
            ScreenAction::CopyCallId(call_id) => {
                self.note_copied(app, call_id, Copied::CallId(call_id));
            }
            ScreenAction::CopyStatistics(call_id) => {
                self.note_copied(app, call_id, Copied::Statistics(call_id));
            }
            ScreenAction::CopySupportInfo => {
                self.copied = None;
                ask.push(AppAction::SettingsNotice(Notice::SupportInfoCopied));
            }
            ScreenAction::SettingsEscapePressed => self.escape_settings(ask),
            other => return Some(other),
        }
        None
    }

    /// Without a report of the call there was nothing to copy.
    fn note_copied(&mut self, app: &AppState, call_id: u64, what: Copied) {
        if app.call_statistics(call_id).is_some() {
            self.copied = Some(what);
        }
    }

    pub(super) fn close_dropdowns(&mut self) {
        self.line_menu_open = false;
        self.app_menu_open = false;
        self.status_menu_open = false;
    }

    fn open_settings(&mut self, ask: &mut Vec<AppAction>) {
        self.close_dropdowns();
        self.keep_settings_open();
        if !self.settings_open {
            self.settings_open = true;
            ask.push(AppAction::DismissNotice);
        }
    }

    /// Settings that share the window with the phone make room for it.
    pub(super) fn uncover_phone(&mut self) {
        self.settings_open &= SETTINGS_WINDOW;
    }

    /// Whether keys typed into the main window are not meant for the dial pad.
    pub fn phone_is_covered(&self) -> bool {
        self.nav != NavTab::Phone || (self.settings_open && !SETTINGS_WINDOW)
    }

    /// Settings opened only for the line editor are used for more now.
    fn keep_settings_open(&mut self) {
        if let Some(modal) = &mut self.line_modal {
            modal.opened_settings = false;
        }
    }

    fn close_settings(&mut self, ask: &mut Vec<AppAction>) {
        self.line_modal = None;
        self.pending_import = None;
        self.pending_delete = None;
        self.status_form = None;
        self.settings_open = false;
        ask.push(AppAction::DismissNotice);
    }

    fn escape_settings(&mut self, ask: &mut Vec<AppAction>) {
        if self.line_editor_shown() {
            self.close_line_editor();
        } else {
            self.close_settings(ask);
        }
    }

    /// Closes the topmost thing. Only when nothing is open does Escape end a call that is not
    /// answered yet; an answered one it never ends.
    fn escape(&mut self, app: &AppState, ask: &mut Vec<AppAction>) {
        if self.confirm_delete_contact.is_some() {
            self.confirm_delete_contact = None;
        } else if self.dial_context_menu {
            self.dial_context_menu = false;
        } else if self.app_menu_open {
            self.app_menu_open = false;
        } else if self.line_menu_open || self.status_menu_open {
            self.close_dropdowns();
        } else if self.settings_open && !SETTINGS_WINDOW {
            self.escape_settings(ask);
        } else if self.nav != NavTab::Phone {
            self.nav = NavTab::Phone;
        } else {
            match app.call_state {
                CallState::Idle => self.dial_input.clear(),
                CallState::Active { .. } => self.in_call_panel = InCallPanel::Actions,
                CallState::Dialing { .. } | CallState::Incoming { .. } => {
                    ask.push(AppAction::HangupCall);
                }
            }
        }
    }
}
