//! The calls of one extension, put together from the documents of one subscription (RFC 4235 section 4.3).

use super::dialog_info::{Dialog, DialogInfo, Phase};
use crate::Presence;

/// The calls that have not ended.
#[derive(Debug, Default)]
pub(in crate::sip) struct Dialogs {
    version: Option<u32>,
    dialogs: Vec<Dialog>,
}

impl Dialogs {
    /// The document is not newer than the last one.
    pub fn is_stale(&self, info: &DialogInfo) -> bool {
        matches!((self.version, info.version), (Some(last), Some(now)) if now <= last)
    }

    /// Takes over a document. `false`: one before it was lost, so only the full state is right.
    #[must_use]
    pub fn apply(&mut self, info: DialogInfo) -> bool {
        let next = self.version.and_then(|last| last.checked_add(1));
        let follows = next.is_some() && info.version == next;
        self.version = info.version.or(self.version);
        if info.is_full {
            self.dialogs = info.dialogs;
        } else {
            for dialog in info.dialogs {
                self.update(dialog);
            }
        }
        self.dialogs.retain(|dialog| dialog.phase != Phase::Ended);
        info.is_full || follows
    }

    fn update(&mut self, mut dialog: Dialog) {
        let known = self.dialogs.iter().find(|known| known.id == dialog.id);
        // Section 4.1.6.2: what is not said again has not changed.
        dialog.is_held = dialog.is_held.or(known.and_then(|known| known.is_held));
        self.dialogs.retain(|known| known.id != dialog.id);
        self.dialogs.push(dialog);
    }

    /// What the extension is doing; without calls it is free.
    pub fn presence(&self) -> Presence {
        let each = self.dialogs.iter().map(Dialog::presence);
        each.fold(Presence::Available, Presence::max_busy)
    }

    /// The `Replaces` value of the first call that rings there and can be taken over.
    pub fn pickup(&self) -> Option<String> {
        self.dialogs.iter().find_map(|dialog| dialog.pickup.clone())
    }
}

#[cfg(test)]
mod tests;
