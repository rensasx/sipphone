//! The SIP lines: pick one, switch it on or off, save and delete.

use super::*;

impl AppState {
    /// Handles line actions; hands back any action it does not own.
    pub(super) fn apply_lines(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        let mut changed = None;
        match action {
            AppAction::SelectLine(idx) => {
                if idx < self.lines.len() {
                    self.active_line = idx;
                }
            }
            AppAction::ToggleLineEnabled(idx) => {
                if let Some(line) = self.lines.get_mut(idx) {
                    line.enabled = !line.enabled;
                    line.reset_registration();
                    changed = Some(line.id);
                }
                self.keep_enabled_line_active();
            }
            AppAction::SaveLine { index, mut draft } => {
                changed = Some(draft.id);
                let own = index.and_then(|idx| self.lines.get(idx)).cloned();
                self.keep_told(own.as_ref(), &mut draft, out);
                self.save_line(index, *draft);
            }
            AppAction::DeleteLine(idx) => {
                if idx < self.lines.len() {
                    let line = self.lines.remove(idx);
                    self.end_dnd_at_pbx(&line, out);
                    let line_id = line.id;
                    out.push(Effect::Run(JobKind::ForgetLinePassword(line_id)));
                    out.push(Effect::Unregister(line_id));
                    if self.lines.is_empty() {
                        self.active_line = 0;
                    } else if self.active_line >= self.lines.len() {
                        self.active_line = self.lines.len() - 1;
                    } else if idx < self.active_line {
                        self.active_line -= 1;
                    }
                    self.settings_notice = Some(Notice::LineRemoved);
                }
            }
            other => return Some(other),
        }
        out.push(Effect::Save(StoredFile::Lines));
        out.extend(changed.map(Effect::Register));
        None
    }

    /// Fills the empty fields with their defaults and stores the line as a new or edited one.
    fn save_line(&mut self, index: Option<usize>, mut draft: SipLine) {
        if draft.label.trim().is_empty() {
            draft.label = format!("Line {}", self.lines.len() + 1);
        }
        name_if_unnamed(&mut draft);
        if draft.extension.trim().is_empty() {
            draft.extension = draft.username.clone();
        } else if draft.username.trim().is_empty() {
            draft.username = draft.extension.clone();
        }
        fill_if_empty(&mut draft.sip_server, &draft.domain);
        fill_if_empty(&mut draft.domain, &draft.sip_server);
        fill_if_empty(&mut draft.outbound_proxy, &draft.inbound_proxy);
        fill_if_empty(&mut draft.inbound_proxy, &draft.outbound_proxy);
        draft.has_password = !draft.password.is_empty();
        draft.turn.has_password = !draft.turn.password.is_empty();
        draft.reset_registration();

        if let Some(idx) = index
            && idx < self.lines.len()
        {
            self.lines[idx] = draft;
            self.settings_notice = Some(Notice::LineUpdated);
        } else {
            self.lines.push(draft);
            self.active_line = self.lines.len() - 1;
            self.settings_notice = Some(Notice::LineCreated);
        }
        self.keep_enabled_line_active();
    }

    /// While the active line is off, the first enabled one takes its place.
    fn keep_enabled_line_active(&mut self) {
        let active_is_off = self.lines.get(self.active_line).is_none_or(|l| !l.enabled);
        if active_is_off && let Some(next) = self.lines.iter().position(|l| l.enabled) {
            self.active_line = next;
        }
    }
}

/// A line is never without a display name: its own name stands in.
pub(super) fn name_if_unnamed(line: &mut SipLine) {
    fill_if_empty(&mut line.display_name, &line.label);
}

fn fill_if_empty(target: &mut String, fallback: &str) {
    if target.trim().is_empty() && !fallback.trim().is_empty() {
        *target = fallback.trim().to_owned();
    }
}
