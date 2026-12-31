//! The address book and the call history.

use super::*;
use crate::models::user_of;

impl AppState {
    /// Handles contact actions; hands back any action it does not own.
    pub(super) fn apply_contacts(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::AddContact { name, number } => {
                let (name, number) = (name.trim(), number.trim());
                if !name.is_empty() && !number.is_empty() {
                    self.insert_contact(name.to_owned(), number.to_owned(), "SIP Contact");
                }
            }
            AppAction::ChangeContact { id, name, number } => {
                let (name, number) = (name.trim(), number.trim());
                if !name.is_empty()
                    && !number.is_empty()
                    && let Some(c) = self.contacts.iter_mut().find(|c| c.id == id)
                {
                    if c.number != number {
                        c.forget_state();
                    }
                    c.name = name.to_owned();
                    // What the user changes is the user's own from now on.
                    c.from_pbx = false;
                    c.listed = c.listed && c.number == number;
                    c.blf_subscribe = number.contains('@');
                    c.number = number.to_owned();
                    self.join_twins();
                }
            }
            AppAction::ToggleFavoriteContact(id) => {
                if let Some(c) = self.contacts.iter_mut().find(|c| c.id == id) {
                    c.favorite = !c.favorite;
                    c.from_pbx = false;
                }
            }
            AppAction::ToggleRingsInDnd(id) => {
                if let Some(c) = self.contacts.iter_mut().find(|c| c.id == id) {
                    c.rings_in_dnd = !c.rings_in_dnd;
                    c.from_pbx = false;
                }
            }
            AppAction::DeleteContact(id) => {
                self.contacts.retain(|c| c.id != id || c.locked || c.listed);
                // The PBX still has this extension: only what the user made of it goes.
                if let Some(c) = self.contacts.iter_mut().find(|c| c.id == id && !c.locked) {
                    c.name = user_of(&c.number).to_owned();
                    c.favorite = false;
                    c.rings_in_dnd = false;
                    c.from_pbx = true;
                }
            }
            AppAction::SaveHistoryContact(number) => {
                if !self
                    .contacts
                    .iter()
                    .any(|c| c.number.eq_ignore_ascii_case(&number))
                {
                    self.insert_contact(number.clone(), number, "Saved from History");
                }
            }
            other => return Some(other),
        }
        out.push(Effect::Save(StoredFile::Contacts));
        None
    }

    /// Handles history actions; hands back any action it does not own.
    pub(super) fn apply_history(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        out.push(Effect::Run(match action {
            AppAction::DeleteHistoryEntry(id) => {
                self.history.retain(|e| e.id != id);
                JobKind::RemoveCall(id)
            }
            AppAction::ClearHistory => {
                self.history.clear();
                JobKind::RemoveAllCalls
            }
            other => return Some(other),
        }));
        None
    }

    /// Adds a contact at the top of the list; a number with `@` is watched for BLF.
    fn insert_contact(&mut self, name: String, number: String, role: &str) {
        let blf_subscribe = number.contains('@');
        self.contacts.insert(
            0,
            Contact {
                id: self.next_contact_id,
                name,
                role: String::from(role),
                number,
                favorite: false,
                rings_in_dnd: false,
                locked: false,
                blf_subscribe,
                presence: Presence::Unknown,
                presence_since: None,
                blf_note: None,
                reach: Reach::default(),
                status: None,
                own: None,
                from_pbx: false,
                listed: false,
            },
        );
        self.next_contact_id += 1;
        self.join_twins();
    }

    /// The user's own contact takes the place of the one the PBX named for the same number.
    fn join_twins(&mut self) {
        let (shown, own): (Vec<_>, Vec<_>) = std::mem::take(&mut self.contacts)
            .into_iter()
            .partition(|c| c.from_pbx);
        let known = own.iter().filter(|c| c.listed).cloned().collect::<Vec<_>>();
        self.contacts = Contact::merge(own, [known, shown].concat());
    }
}
