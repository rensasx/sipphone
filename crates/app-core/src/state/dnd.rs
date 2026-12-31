//! Do Not Disturb: where it holds, who rings all the same, and what the PBX of each line knows of it.

use std::collections::HashSet;

use super::persistence::same_account;
use super::*;
use crate::models::{OwnState, end_after, line_owns};
use sip_core::{DndSpan, DoNotDisturb, NoPbxDnd};

/// How far the PBX of a line has been told about a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Telling {
    /// This code is being dialed.
    OnItsWay(String),
    /// A PBX that keeps in step was asked for this state, and will say what holds.
    Asked(bool),
    /// Such a PBX did not take this state: the next one is tried again.
    OutOfStep(bool),
    /// The PBX did not take it. It is not asked again until something changes.
    Refused,
}

/// What the PBX of each line knows of Do Not Disturb.
#[derive(Debug, Default)]
pub(super) struct AtPbx {
    /// The lines whose PBX is being told about it, or refused to be.
    telling: HashMap<LineId, Telling>,
    /// The lines that were to keep in step with a PBX that cannot do it. They use the codes.
    not_offered: HashSet<LineId>,
}

impl AtPbx {
    /// The PBX of this line is told by dialing.
    fn uses_codes(&self, line: &SipLine) -> bool {
        !line.dnd.sync || self.not_offered.contains(&line.id)
    }
}

impl AppState {
    /// Handles the actions of Do Not Disturb; hands back any action it does not own.
    pub(super) fn apply_dnd(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::ToggleDnd => {
                self.switch_dnd(!self.dnd, now_epoch_secs());
            }
            AppAction::SetDndMinutes(minutes) => self.dnd_minutes = minutes,
            AppAction::SetDndAtStart(at_start) => self.dnd_at_start = at_start,
            AppAction::ToggleLineDnd(index) => {
                if let Some(line) = self.lines.get_mut(index) {
                    let until = end_after(self.dnd_minutes, now_epoch_secs());
                    line.dnd.enabled = !line.dnd.enabled;
                    line.dnd.until = until.filter(|_| line.dnd.enabled);
                    out.push(Effect::Save(StoredFile::Lines));
                }
                return None;
            }
            other => return Some(other),
        }
        out.push(Effect::Save(StoredFile::Config));
        None
    }

    /// Switches Do Not Disturb of the whole phone by itself: a status that brought it has no say any
    /// more.
    pub(super) fn switch_dnd(&mut self, on: bool, now: u64) {
        self.dnd = on;
        self.dnd_until = end_after(self.dnd_minutes, now).filter(|_| on);
        if let Some(status) = &mut self.status {
            status.has_dnd = false;
        }
    }

    /// Whose calls the engine has to refuse.
    pub fn do_not_disturb(&self) -> DoNotDisturb {
        let lines = self.lines.iter().filter(|line| line.dnd.enabled);
        let until = |until| DndSpan { until };
        let exceptions = self.contacts.iter().filter(|c| c.rings_in_dnd);
        DoNotDisturb {
            everywhere: self.dnd.then(|| until(self.dnd_until)),
            lines: lines.map(|line| (line.id, until(line.dnd.until))).collect(),
            exceptions: exceptions.map(|c| c.number.clone()).collect(),
        }
    }

    /// The lines in use that have Do Not Disturb of their own.
    pub fn lines_in_dnd(&self) -> impl Iterator<Item = &SipLine> {
        let in_use = self.lines.iter().filter(|line| line.enabled);
        in_use.filter(|line| line.dnd.enabled)
    }

    /// The lamps of the lines of this phone show what holds here: no PBX has to tell us that.
    pub(super) fn show_own_lines(&mut self) {
        let status = self.user_status();
        let everywhere = self.dnd;
        for contact in &mut self.contacts {
            let mut lines = self.lines.iter().filter(|line| line.enabled);
            let own = lines.find(|line| line_owns(line, &contact.number));
            contact.own = own.map(|line| OwnState {
                is_in_dnd: everywhere || line.dnd.enabled,
                status: status.clone(),
            });
        }
    }

    /// Whether the call on screen is to be heard: it rings, and neither Silence nor Do Not Disturb
    /// keeps it quiet. A call that came before Do Not Disturb is not refused, only quiet.
    pub fn rings_aloud(&self) -> bool {
        self.is_loud(self.call_line, &self.call_state)
    }

    pub(super) fn is_loud(&self, line_id: Option<LineId>, state: &CallState) -> bool {
        let CallState::Incoming {
            number,
            silenced: false,
            ..
        } = state
        else {
            return false;
        };
        !line_id.is_some_and(|line_id| self.do_not_disturb().refuses(line_id, number))
    }

    /// Tells the PBX of every line that does not know yet what holds on it now: by itself where the
    /// two keep in step, else with the code.
    pub(super) fn tell_pbx_of_dnd(&mut self, out: &mut Vec<Effect>) {
        for line in &self.lines {
            let on = self.dnd || line.dnd.enabled;
            let telling = self.dnd_at_pbx.telling.get(&line.id);
            if let Some(Telling::Asked(last) | Telling::OutOfStep(last)) = telling
                && *last != on
            {
                self.dnd_at_pbx.telling.insert(line.id, Telling::Asked(on));
                out.push(ask_pbx(line.id, on));
                continue;
            }
            if on == line.dnd.told {
                // The next change is a new one: whatever was refused before is tried again.
                forget_refusal(&mut self.dnd_at_pbx.telling, line.id);
                continue;
            }
            let reachable = line.enabled && line.status == LineStatus::Registered;
            if !reachable || self.dnd_at_pbx.telling.contains_key(&line.id) {
                continue;
            }
            if !self.dnd_at_pbx.uses_codes(line) {
                self.dnd_at_pbx.telling.insert(line.id, Telling::Asked(on));
                out.push(ask_pbx(line.id, on));
            } else if let Some(code) = line.dnd.code_for(on) {
                let telling = Telling::OnItsWay(code.to_owned());
                self.dnd_at_pbx.telling.insert(line.id, telling);
                out.push(dial_code(line, code));
            }
        }
    }

    /// The PBX took the code, or did not.
    pub(super) fn on_feature_code(
        &mut self,
        line_id: LineId,
        code: &str,
        outcome: Result<(), String>,
        out: &mut Vec<Effect>,
    ) {
        if let Err(why) = &outcome {
            tracing::warn!(%line_id, code, why, "the PBX was not told about do not disturb");
            self.call_notice = Some(CallNotice {
                line_id: Some(line_id),
                text: format!("DND code {code} failed: {why}"),
            });
        }
        // One that nobody waits for told the PBX that an old setting is over.
        let waited_for = matches!(self.dnd_at_pbx.telling.get(&line_id), Some(Telling::OnItsWay(sent)) if sent == code);
        if !waited_for {
            return;
        }
        self.dnd_at_pbx.telling.remove(&line_id);
        let Some(line) = self.lines.iter_mut().find(|line| line.id == line_id) else {
            return;
        };
        if outcome.is_ok() {
            line.dnd.told = !line.dnd.told;
            out.push(Effect::Save(StoredFile::Lines));
        } else {
            self.dnd_at_pbx.telling.insert(line_id, Telling::Refused);
        }
    }

    /// A PBX that keeps in step says what holds there, or why it does not say it.
    ///
    /// A change that somebody made there, or on another phone, is taken over by the line. It does not
    /// end Do Not Disturb of the whole phone, and the PBX is not talked out of it either: two phones
    /// would go on doing that for ever.
    pub(super) fn on_pbx_dnd(
        &mut self,
        line_id: LineId,
        state: Result<bool, NoPbxDnd>,
        out: &mut Vec<Effect>,
    ) {
        let on = match state {
            Ok(on) => on,
            Err(NoPbxDnd::NotOffered(why)) => {
                self.pbx_has_no_dnd(line_id, &why);
                return;
            }
            Err(NoPbxDnd::Refused(why)) => {
                self.pbx_refused_dnd(line_id, &why);
                return;
            }
        };
        // Until now it was told by dialing, or not at all: what it says is only where it begins.
        let is_first = self.dnd_at_pbx.not_offered.remove(&line_id);
        let Some(line) = self.lines.iter_mut().find(|line| line.id == line_id) else {
            return;
        };
        let asked = match self.dnd_at_pbx.telling.get(&line_id) {
            Some(Telling::Asked(asked)) => Some(*asked),
            _ => None,
        };
        let is_theirs = asked.map_or(on != line.dnd.told, |asked| asked != on);
        line.dnd.told = on;
        if is_theirs && !is_first {
            (line.dnd.enabled, line.dnd.until) = (on, None);
            self.dnd_at_pbx.telling.insert(line_id, Telling::Refused);
        } else if asked.is_some() {
            self.dnd_at_pbx.telling.remove(&line_id);
        }
        out.push(Effect::Save(StoredFile::Lines));
    }

    /// That is no fault, and the codes take its place where the line has them.
    fn pbx_has_no_dnd(&mut self, line_id: LineId, why: &str) {
        if self.dnd_at_pbx.not_offered.insert(line_id) {
            tracing::info!(%line_id, why, "the PBX does not keep do not disturb in step");
        }
        let on_its_way = matches!(
            self.dnd_at_pbx.telling.get(&line_id),
            Some(Telling::OnItsWay(_) | Telling::Refused)
        );
        if !on_its_way {
            self.dnd_at_pbx.telling.remove(&line_id);
        }
    }

    fn pbx_refused_dnd(&mut self, line_id: LineId, why: &str) {
        tracing::warn!(%line_id, why, "do not disturb is not in step with the PBX");
        let Some(line) = self.lines.iter().find(|line| line.id == line_id) else {
            return;
        };
        let holds = Telling::OutOfStep(self.dnd || line.dnd.enabled);
        let before = self.dnd_at_pbx.telling.insert(line_id, holds);
        if !matches!(before, Some(Telling::OutOfStep(_))) {
            self.call_notice = Some(CallNotice {
                line_id: Some(line_id),
                text: format!("DND is not in step with the PBX: {why}"),
            });
        }
    }

    /// `line` takes the place of `own`, or is new here. What the PBX was told stays true for the same
    /// account; one that is left, or whose codes are gone, hears that it is over.
    pub(super) fn keep_told(
        &mut self,
        own: Option<&SipLine>,
        line: &mut SipLine,
        out: &mut Vec<Effect>,
    ) {
        line.dnd.told = false;
        let Some(own) = own else {
            return;
        };
        if !matches!(
            self.dnd_at_pbx.telling.get(&own.id),
            Some(Telling::OnItsWay(_))
        ) {
            self.dnd_at_pbx.telling.remove(&own.id);
        }
        let can_say_so = !self.dnd_at_pbx.uses_codes(line) || line.dnd.code_for(false).is_some();
        if same_account(own, line) && own.dnd.sync == line.dnd.sync && can_say_so {
            line.dnd.told = own.dnd.told;
        } else {
            self.end_dnd_at_pbx(own, out);
        }
    }

    /// The same for the lines of a backup that took the place of `before`.
    pub(super) fn keep_told_of(&mut self, before: &[SipLine], out: &mut Vec<Effect>) {
        let mut lines = std::mem::take(&mut self.lines);
        for line in &mut lines {
            let own = before.iter().find(|own| own.id == line.id);
            self.keep_told(own, line, out);
        }
        for gone in before {
            if !lines.iter().any(|line| line.id == gone.id) {
                self.end_dnd_at_pbx(gone, out);
            }
        }
        self.lines = lines;
    }

    /// Before `line` goes, or can no longer say so itself, its PBX is told that Do Not Disturb is
    /// over: nothing else here would ever switch it off again. One that keeps in step has other phones
    /// that show it and can end it.
    pub(super) fn end_dnd_at_pbx(&mut self, line: &SipLine, out: &mut Vec<Effect>) {
        self.dnd_at_pbx.telling.remove(&line.id);
        if let Some(code) = line.dnd.code_for(false)
            && line.dnd.told
            && self.dnd_at_pbx.uses_codes(line)
        {
            out.push(dial_code(line, code));
        }
        self.dnd_at_pbx.not_offered.remove(&line.id);
    }

    /// Nobody will say what became of what the engine was doing.
    pub(super) fn forget_dnd_at_pbx(&mut self) {
        self.dnd_at_pbx = AtPbx::default();
    }
}

fn forget_refusal(telling: &mut HashMap<LineId, Telling>, line_id: LineId) {
    if telling.get(&line_id) == Some(&Telling::Refused) {
        telling.remove(&line_id);
    }
}

fn ask_pbx(line_id: LineId, on: bool) -> Effect {
    Effect::engine(SipCommand::SetPbxDnd { line_id, on })
}

fn dial_code(line: &SipLine, code: &str) -> Effect {
    Effect::engine(SipCommand::DialFeatureCode {
        line: line.clone(),
        code: code.to_owned(),
    })
}
