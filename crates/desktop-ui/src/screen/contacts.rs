//! Search, the contact form and its confirmations, and the history filter.

use super::*;

impl ScreenState {
    /// Handles contact and history actions; hands back any action it does not own.
    pub(super) fn apply_contacts(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            ScreenAction::ContactSearchChanged(query) => self.contact_search = query,
            ScreenAction::ToggleFavoritesOnly => self.favorites_only = !self.favorites_only,
            ScreenAction::ToggleAddContactForm => {
                let open = !self.show_add_contact;
                self.close_contact_form();
                self.show_add_contact = open;
            }
            ScreenAction::CancelContactForm => self.close_contact_form(),
            ScreenAction::EditContact(id) => {
                if let Some(contact) = app.contacts.iter().find(|c| c.id == id) {
                    self.close_contact_form();
                    self.confirm_delete_contact = None;
                    self.new_contact_name = contact.name.clone();
                    self.new_contact_number = contact.number.clone();
                    self.edit_contact = Some(id);
                }
            }
            ScreenAction::NewContactNameChanged(name) => self.new_contact_name = name,
            ScreenAction::NewContactNumberChanged(number) => self.new_contact_number = number,
            ScreenAction::SaveNewContact => {
                if let Some((name, number)) = self.take_contact_form() {
                    ask.push(AppAction::AddContact { name, number });
                }
            }
            ScreenAction::SaveContactEdit => {
                if let Some(id) = self.edit_contact
                    && let Some((name, number)) = self.take_contact_form()
                {
                    ask.push(AppAction::ChangeContact { id, name, number });
                }
            }
            ScreenAction::RequestDeleteContact(id) => {
                if app.contacts.iter().any(|c| c.id == id && !c.locked) {
                    self.confirm_delete_contact = Some(id);
                }
            }
            ScreenAction::CancelDeleteContact => self.confirm_delete_contact = None,
            ScreenAction::SetHistoryFilter(filter) => self.history_filter = filter,
            other => return Some(other),
        }
        None
    }

    /// The name and number once both are filled in, which also closes the form.
    fn take_contact_form(&mut self) -> Option<(String, String)> {
        let name = self.new_contact_name.trim().to_owned();
        let number = self.new_contact_number.trim().to_owned();
        if name.is_empty() || number.is_empty() {
            return None;
        }
        self.close_contact_form();
        Some((name, number))
    }

    /// Closes the add form and the in-place editor, and clears their shared draft.
    fn close_contact_form(&mut self) {
        self.show_add_contact = false;
        self.edit_contact = None;
        self.new_contact_name.clear();
        self.new_contact_number.clear();
    }
}
