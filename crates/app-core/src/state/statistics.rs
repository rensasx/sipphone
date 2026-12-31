//! Expert mode and the statistics windows: one per call, open until that call ends.

use super::*;

impl AppState {
    /// True when the call screen offers the statistics window (desktop, expert mode on).
    pub fn offers_statistics(&self) -> bool {
        self.expert_mode && !cfg!(any(target_os = "ios", target_os = "android"))
    }

    /// Calls whose statistics window is open.
    pub fn statistics_calls(&self) -> impl Iterator<Item = u64> {
        self.statistics.keys().copied()
    }

    pub fn has_statistics_window(&self, call_id: u64) -> bool {
        self.statistics.contains_key(&call_id)
    }

    /// True while the call on screen has its statistics window open.
    pub fn shows_statistics(&self) -> bool {
        self.call_id
            .is_some_and(|call_id| self.has_statistics_window(call_id))
    }

    /// The latest figures of a call whose window is open; `None` before the first report.
    pub fn call_statistics(&self, call_id: u64) -> Option<&CallStatistics> {
        self.statistics.get(&call_id)?.as_ref()
    }

    /// Who call `call_id` is with: the contact's name, or else the number.
    pub fn call_party(&self, call_id: u64) -> Option<&str> {
        let state = if self.call_id == Some(call_id) {
            &self.call_state
        } else {
            let call = self.other_calls.iter().find(|c| c.call_id == call_id)?;
            &call.state
        };
        match state {
            CallState::Idle => None,
            CallState::Dialing {
                number,
                contact_name,
                ..
            }
            | CallState::Incoming {
                number,
                contact_name,
                ..
            }
            | CallState::Active {
                number,
                contact_name,
                ..
            } => Some(contact_name.as_deref().unwrap_or(number)),
        }
    }

    /// How often the engine should report statistics: only while a window shows them.
    pub fn statistics_interval(&self) -> Option<Duration> {
        (!self.statistics.is_empty()).then(|| {
            let secs = self.statistics_interval_secs;
            Duration::try_from_secs_f64(secs).unwrap_or_else(|err| {
                tracing::warn!(secs, %err, "statistics_interval_secs is not a duration");
                Duration::from_secs_f64(DEFAULT_STATISTICS_INTERVAL_SECS)
            })
        })
    }

    pub(super) fn set_expert_mode(&mut self, on: bool) {
        self.expert_mode = on;
        if !self.offers_statistics() {
            self.statistics.clear();
        }
    }

    /// Handles statistics actions; hands back any action it does not own.
    pub(super) fn apply_statistics(&mut self, action: AppAction) -> Option<AppAction> {
        match action {
            AppAction::ToggleStatistics => {
                if let Some(call_id) = self.call_id
                    && self.statistics.remove(&call_id).is_none()
                    && self.offers_statistics()
                    && matches!(self.call_state, CallState::Active { .. })
                {
                    self.statistics.insert(call_id, None);
                }
            }
            AppAction::CloseStatistics(call_id) => {
                self.statistics.remove(&call_id);
            }
            other => return Some(other),
        }
        None
    }
}
