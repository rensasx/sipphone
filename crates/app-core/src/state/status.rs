//! The status of the user: what may be chosen, what holds, and when it is over.

use super::*;
use crate::models::end_after;
use sip_core::UserStatus;

impl AppState {
    /// Handles the actions of the statuses; hands back any action it does not own.
    pub(super) fn apply_status(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::ChooseStatus(chosen) => {
                self.choose_status(chosen.map(SavedStatus::tidy), now_epoch_secs());
            }
            AppAction::SaveStatus { index, status } => {
                let status = status.tidy();
                match index {
                    Some(index) => {
                        let own = self.statuses.get_mut(index)?;
                        *own = status;
                    }
                    None => self.statuses.push(status),
                }
            }
            AppAction::DeleteStatus(index) => {
                if index >= self.statuses.len() {
                    return None;
                }
                self.statuses.remove(index);
            }
            AppAction::EndWhatIsDue => {
                self.end_what_is_due(now_epoch_secs(), out);
                return None;
            }
            other => return Some(other),
        }
        out.push(Effect::Save(StoredFile::Config));
        None
    }

    fn choose_status(&mut self, chosen: Option<SavedStatus>, now: u64) {
        self.end_status();
        self.status = chosen.map(|saved| {
            let until = end_after(saved.minutes, now);
            // One that is on already is the user's own, and stays when the status goes.
            let has_dnd = saved.dnd && !self.dnd;
            if has_dnd {
                self.dnd = true;
                self.dnd_until = until;
            }
            CurrentStatus {
                activity: saved.activity,
                text: saved.text,
                until,
                has_dnd,
            }
        });
    }

    fn end_status(&mut self) {
        if self.status.take().is_some_and(|status| status.has_dnd) {
            self.dnd = false;
            self.dnd_until = None;
        }
    }

    /// What everybody who watches a line of this phone is told.
    pub(crate) fn user_status(&self) -> Option<UserStatus> {
        self.status.as_ref().map(CurrentStatus::told)
    }

    /// When the next thing ends by itself, in seconds since the Unix epoch.
    pub(crate) fn next_end(&self) -> Option<u64> {
        let of_phone = self.dnd_until.filter(|_| self.dnd);
        let of_lines = self.lines.iter().filter(|line| line.dnd.enabled);
        let of_status = self.status.as_ref().and_then(|status| status.until);
        let ends = of_lines.filter_map(|line| line.dnd.until);
        ends.chain(of_phone).chain(of_status).min()
    }

    fn end_what_is_due(&mut self, now: u64, out: &mut Vec<Effect>) {
        let is_due = |until: Option<u64>| until.is_some_and(|until| until <= now);
        let mut config = false;
        if self.dnd && is_due(self.dnd_until) {
            self.switch_dnd(false, now);
            config = true;
        }
        if self.status.as_ref().is_some_and(|s| is_due(s.until)) {
            self.end_status();
            config = true;
        }
        let mut lines = false;
        for line in &mut self.lines {
            if line.dnd.enabled && is_due(line.dnd.until) {
                (line.dnd.enabled, line.dnd.until) = (false, None);
                lines = true;
            }
        }
        out.extend(config.then_some(Effect::Save(StoredFile::Config)));
        out.extend(lines.then_some(Effect::Save(StoredFile::Lines)));
    }

    /// How the application was left, `now` being the time of its start.
    pub(super) fn begin_with(
        &mut self,
        (dnd, dnd_until): (bool, Option<u64>),
        status: Option<CurrentStatus>,
        now: u64,
    ) {
        let still = |until: Option<u64>| until.is_none_or(|until| until > now);
        (self.dnd, self.dnd_until) = match self.dnd_at_start {
            DndAtStart::On => (true, None),
            // One that ends by itself is not forgotten: it goes on.
            DndAtStart::Off if dnd_until.is_none() => (false, None),
            DndAtStart::Off | DndAtStart::AsLeft if dnd && still(dnd_until) => (true, dnd_until),
            DndAtStart::Off | DndAtStart::AsLeft => (false, None),
        };
        self.status = status.filter(|status| still(status.until));
        if let Some(status) = &mut self.status {
            status.has_dnd &= self.dnd && self.dnd_at_start != DndAtStart::On;
        }
    }
}
