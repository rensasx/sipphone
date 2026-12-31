//! The status of the user: the chooser on the display and the form in Settings.

use app_core::{SavedStatus, UserActivity};

use super::*;

/// A status that is being made or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusForm {
    /// Its place in the list; `None`: a new one.
    pub index: Option<usize>,
    pub status: SavedStatus,
}

impl ScreenState {
    /// Handles the actions about the status; hands back any action it does not own.
    pub(super) fn apply_status(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            ScreenAction::ToggleStatusMenu => {
                let open = !self.status_menu_open;
                self.close_dropdowns();
                self.status_menu_open = open;
            }
            ScreenAction::OwnStatusChanged(typed) => self.own_status = typed,
            ScreenAction::TellOwnStatus => {
                if !self.own_status.trim().is_empty() {
                    ask.push(AppAction::ChooseStatus(Some(SavedStatus {
                        activity: UserActivity::Other,
                        text: self.own_status.clone(),
                        ..SavedStatus::default()
                    })));
                }
            }
            ScreenAction::EditStatus(index) => {
                let status = match index {
                    Some(index) => app.statuses.get(index).cloned(),
                    None => Some(SavedStatus::default()),
                };
                self.status_form = status.map(|status| StatusForm { index, status });
            }
            ScreenAction::CancelStatusForm => self.status_form = None,
            ScreenAction::SaveStatusForm => {
                if let Some(StatusForm { index, status }) = self.status_form.take() {
                    ask.push(AppAction::SaveStatus { index, status });
                }
            }
            other => return self.apply_status_field(other),
        }
        None
    }

    fn apply_status_field(&mut self, action: ScreenAction) -> Option<ScreenAction> {
        let form = self.status_form.as_mut().map(|form| &mut form.status);
        match (action, form) {
            (ScreenAction::SetStatusActivity(activity), Some(form)) => form.activity = activity,
            (ScreenAction::SetStatusText(typed), Some(form)) => form.text = typed,
            (ScreenAction::ToggleStatusDnd, Some(form)) => form.dnd = !form.dnd,
            (ScreenAction::SetStatusMinutes(minutes), Some(form)) => form.minutes = minutes,
            (
                ScreenAction::SetStatusActivity(_)
                | ScreenAction::SetStatusText(_)
                | ScreenAction::ToggleStatusDnd
                | ScreenAction::SetStatusMinutes(_),
                None,
            ) => {}
            (other, _) => return Some(other),
        }
        None
    }
}
