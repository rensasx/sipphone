//! Settings → Data: what goes in or out, and clearing old calls.

use super::*;

impl ScreenState {
    /// Handles backup actions; hands back any action it does not own.
    pub(super) fn apply_backup(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            ScreenAction::ToggleBackupSettings => flip(&mut self.backup_sel.settings),
            ScreenAction::ToggleBackupLines => flip(&mut self.backup_sel.sip_lines),
            ScreenAction::ToggleBackupPasswords => flip(&mut self.backup_sel.passwords),
            ScreenAction::ToggleBackupContacts => flip(&mut self.backup_sel.contacts),
            // The shell opens the file dialog.
            ScreenAction::ExportSettings => {}
            ScreenAction::ImportSettings | ScreenAction::CancelImport => self.pending_import = None,
            ScreenAction::BackupRead(import) => {
                if app.import_risks(&import.bundle, import.selection).any() {
                    self.pending_import = Some(import);
                } else {
                    ask.push(import.into_action());
                }
            }
            ScreenAction::ConfirmImport => {
                ask.extend(
                    self.pending_import
                        .take()
                        .map(|import| import.into_action()),
                );
            }
            ScreenAction::UpdatePruneDaysInput(typed) => {
                self.prune_days_input = typed.chars().filter(char::is_ascii_digit).collect();
            }
            ScreenAction::PruneOldCallsNow => {
                if let Ok(days) = self.prune_days_input.parse()
                    && days > 0
                {
                    ask.push(AppAction::PruneCalls(days));
                }
            }
            other => return Some(other),
        }
        None
    }
}

fn flip(on: &mut bool) {
    *on = !*on;
}
