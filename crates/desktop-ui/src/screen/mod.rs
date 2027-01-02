//! What exists only on the screen: open menus and tabs, forms, typed text, key feedback.
//!
//! Pure state: `ScreenState::apply` turns a `ScreenAction` into changes of itself and into
//! `AppAction`s for `app-core`, which alone decides about calls, lines, contacts and settings.
//! `ScreenState::follow` then adapts the screen to what `app-core` made of them.

use std::time::Instant;

use app_core::{
    AppAction, AppState, BackupSelection, CallLogEntry, CallState, Callback, Contact,
    HistoryFilter, ThemeMode,
};

mod action;
mod backup;
mod contacts;
mod dialer;
mod follow;
mod line_editor;
mod models;
mod navigation;
mod status;
mod support_info;
#[cfg(test)]
mod tests;

pub use action::{ScreenAction, SecretText};
pub use follow::CallOnScreen;
pub use models::{
    ConsoleTab, Copied, HistoryDelete, InCallPanel, LineEditorModal, LineEditorTab, NavTab,
    NumberText, PendingImport, SETTINGS_WINDOW, SettingsTab,
};
pub use status::StatusForm;
pub use support_info::support_info;

pub struct ScreenState {
    pub nav: NavTab,
    /// In their own window, or over the phone where there is only one (`SETTINGS_WINDOW`).
    pub settings_open: bool,
    pub console_tab: ConsoleTab,
    /// Whether the OS uses its dark theme.
    pub system_dark: bool,
    pub line_menu_open: bool,
    pub app_menu_open: bool,
    pub status_menu_open: bool,
    /// Typed in the status menu.
    pub own_status: String,
    /// The status that is open for editing in Settings.
    pub status_form: Option<StatusForm>,
    pub dial_context_menu: bool,
    pub dial_input: String,
    pub pressed_key: Option<(char, Instant)>,
    pub zero_hold_at: Option<Instant>,
    /// Tones sent into the call on screen.
    pub dtmf_log: String,
    pub in_call_panel: InCallPanel,
    pub transfer_input: String,
    /// When the ringing animation began.
    pub anim_epoch: Instant,
    pub contact_search: String,
    pub favorites_only: bool,
    pub show_add_contact: bool,
    /// The contact whose row is open for editing; the name and number drafts are shared with the
    /// add form.
    pub edit_contact: Option<u64>,
    pub confirm_delete_contact: Option<u64>,
    pub new_contact_name: String,
    pub new_contact_number: String,
    pub history_filter: HistoryFilter,
    pub settings_tab: SettingsTab,
    /// What an export writes and an import takes.
    pub backup_sel: BackupSelection,
    /// A file that waits for the user to agree to what it changes.
    pub pending_import: Option<Box<PendingImport>>,
    pub prune_days_input: String,
    /// A deletion that the user is being asked about.
    pub pending_delete: Option<HistoryDelete>,
    /// Cmd+Q was pressed and not yet held long enough.
    pub asking_quit: bool,
    pub line_modal: Option<LineEditorModal>,
    /// The last thing we put on the clipboard, when it was about a call.
    pub copied: Option<Copied>,
}

impl ScreenState {
    pub fn new() -> Self {
        Self {
            nav: NavTab::default(),
            settings_open: false,
            console_tab: ConsoleTab::default(),
            system_dark: true,
            line_menu_open: false,
            app_menu_open: false,
            status_menu_open: false,
            own_status: String::new(),
            status_form: None,
            dial_context_menu: false,
            dial_input: String::new(),
            pressed_key: None,
            zero_hold_at: None,
            dtmf_log: String::new(),
            in_call_panel: InCallPanel::default(),
            transfer_input: String::new(),
            anim_epoch: Instant::now(),
            contact_search: String::new(),
            favorites_only: false,
            show_add_contact: false,
            edit_contact: None,
            confirm_delete_contact: None,
            new_contact_name: String::new(),
            new_contact_number: String::new(),
            history_filter: HistoryFilter::default(),
            settings_tab: SettingsTab::default(),
            backup_sel: BackupSelection::default(),
            pending_import: None,
            prune_days_input: String::from("30"),
            pending_delete: None,
            asking_quit: false,
            line_modal: None,
            copied: None,
        }
    }

    /// Changes the screen and returns what `app-core` has to do.
    pub fn apply(&mut self, action: ScreenAction, app: &AppState) -> Vec<AppAction> {
        let mut ask = Vec::new();
        let action = match action {
            ScreenAction::App(action) => return vec![action],
            other => other,
        };
        let Some(action) = self.apply_navigation(action, app, &mut ask) else {
            return ask;
        };
        let Some(action) = self.apply_dialer(action, app, &mut ask) else {
            return ask;
        };
        let Some(action) = self.apply_contacts(action, app, &mut ask) else {
            return ask;
        };
        let Some(action) = self.apply_status(action, app, &mut ask) else {
            return ask;
        };
        let Some(action) = self.apply_backup(action, app, &mut ask) else {
            return ask;
        };
        if let Some(action) = self.apply_line_editor(action, app, &mut ask) {
            tracing::warn!(?action, "action not handled by any screen area");
        }
        ask
    }
}

/// Everything a view may draw from. Read only: a view answers with a `ScreenAction`.
#[derive(Clone, Copy)]
pub struct ViewState<'a> {
    pub app: &'a AppState,
    pub screen: &'a ScreenState,
}

impl<'a> ViewState<'a> {
    pub fn is_dark(self) -> bool {
        match self.app.theme_mode {
            ThemeMode::System => self.screen.system_dark,
            ThemeMode::DarkGlass => true,
            ThemeMode::LightFrost => false,
        }
    }

    pub fn needs_animation_frames(self) -> bool {
        self.screen.pressed_key.is_some()
            || self.screen.zero_hold_at.is_some()
            || matches!(
                self.app.call_state,
                CallState::Dialing { .. } | CallState::Incoming { .. }
            )
    }

    /// True while an active call is choosing a transfer target.
    pub fn is_transferring(self) -> bool {
        matches!(self.app.call_state, CallState::Active { .. })
            && self.screen.in_call_panel == InCallPanel::Transfer
    }

    pub fn filtered_contacts(self) -> Vec<&'a Contact> {
        self.app
            .contacts_matching(&self.screen.contact_search, self.screen.favorites_only)
    }

    pub fn transfer_matches(self) -> Vec<&'a Contact> {
        self.app.transfer_matches(&self.screen.transfer_input)
    }

    pub fn filtered_history(self) -> Vec<(&'a CallLogEntry, Option<Callback>)> {
        self.app.history_matching(self.screen.history_filter)
    }
}
