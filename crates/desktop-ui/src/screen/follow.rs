//! How the screen adapts to what `app-core` did.

use super::*;

/// The call on screen before an action, to notice when another one takes its place.
#[derive(Debug, Clone, Copy)]
pub struct CallOnScreen {
    id: Option<u64>,
    idle: bool,
}

impl CallOnScreen {
    pub fn of(app: &AppState) -> Self {
        Self {
            id: app.call_id,
            idle: matches!(app.call_state, CallState::Idle),
        }
    }
}

impl ScreenState {
    /// Runs after `app-core` handled `action`; `before` was taken just before that.
    pub fn follow(&mut self, action: &AppAction, before: CallOnScreen, app: &AppState) {
        match action {
            AppAction::DialTarget { .. } | AppAction::PickupBlf { .. } => {
                self.nav = NavTab::Phone;
                // Also when the call failed at once: nothing typed for it may stay.
                if before.idle {
                    self.clear_call_input();
                    self.dial_input.clear();
                }
            }
            AppAction::ExecuteTransfer(target)
                if matches!(app.call_state, CallState::Active { .. })
                    && !target.trim().is_empty() =>
            {
                self.transfer_input.clear();
                self.in_call_panel = InCallPanel::Actions;
            }
            AppAction::StartAddCall if before.id != app.call_id => self.nav = NavTab::Phone,
            AppAction::SelectLine(_) => self.line_menu_open = false,
            AppAction::ChooseStatus(_) => {
                self.status_menu_open = false;
                self.own_status.clear();
            }
            // The form holds the place of a status that has moved or is gone.
            AppAction::DeleteStatus(_) | AppAction::BundleImported { .. } => {
                self.status_form = None;
            }
            AppAction::ToggleSeparateConsoleWindow
                if app.separate_console_window
                    && matches!(
                        self.nav,
                        NavTab::Contacts | NavTab::History | NavTab::Parking
                    ) =>
            {
                self.nav = NavTab::Phone;
            }
            AppAction::DeleteContact(id) if self.confirm_delete_contact == Some(*id) => {
                self.confirm_delete_contact = None;
            }
            _ => {}
        }
        if before.id != app.call_id {
            self.another_call(before, app);
        }
    }

    /// Another call, or none, is on screen now: what was typed for the previous one goes.
    fn another_call(&mut self, before: CallOnScreen, app: &AppState) {
        self.clear_call_input();
        if before.id.is_some() {
            self.dial_input.clear();
        }
        if app.call_state.is_incoming() {
            self.nav = NavTab::Phone;
            self.uncover_phone();
            self.anim_epoch = Instant::now();
        }
    }

    fn clear_call_input(&mut self) {
        self.dtmf_log.clear();
        self.transfer_input.clear();
        self.in_call_panel = InCallPanel::Actions;
    }
}
