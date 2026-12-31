//! Which call rings where, for a directed pickup.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::LineId;

/// The RFC 3891 `Replaces` value of the call that rings at each extension. The lamps write it, whether
/// they come one by one or as a list.
#[derive(Clone, Default)]
pub(in crate::sip) struct PickupTargets(Arc<Mutex<HashMap<(LineId, String), String>>>);

/// The key of an extension: a line has one PBX, so the host in `target` adds nothing.
fn key(line_id: LineId, target: &str) -> (LineId, String) {
    let user = target.split('@').next().unwrap_or(target);
    (line_id, user.to_ascii_lowercase())
}

impl PickupTargets {
    fn ringing(&self) -> MutexGuard<'_, HashMap<(LineId, String), String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the `Replaces` value of the call that rings at `target`, or that none does.
    pub fn remember(&self, line_id: LineId, target: &str, replaces: Option<String>) {
        let key = key(line_id, target);
        let mut ringing = self.ringing();
        match replaces {
            Some(replaces) => ringing.insert(key, replaces),
            None => ringing.remove(&key),
        };
    }

    /// The call that rings at `target`, when the PBX has said which one it is.
    pub fn ringing_at(&self, line_id: LineId, target: &str) -> Option<String> {
        self.ringing().get(&key(line_id, target)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: LineId = LineId::from_u128(1);
    const OTHER: LineId = LineId::from_u128(2);

    fn ringing() -> Option<String> {
        Some(String::from("c1;to-tag=l1;from-tag=r1"))
    }

    #[test]
    fn a_ringing_call_is_known_until_it_no_longer_rings() {
        let pickups = PickupTargets::default();
        pickups.remember(LINE, "101@pbx.example", ringing());
        assert_eq!(pickups.ringing_at(LINE, "101@pbx.example"), ringing());
        pickups.remember(LINE, "101", None);
        assert_eq!(pickups.ringing_at(LINE, "101@pbx.example"), None);
    }

    #[test]
    fn an_extension_is_known_by_its_user_within_its_line() {
        let pickups = PickupTargets::default();
        pickups.remember(LINE, "Desk@pbx.example", ringing());
        assert!(pickups.ringing_at(LINE, "desk@192.0.2.1").is_some());
        assert!(pickups.ringing_at(LINE, "desk").is_some());
        assert!(pickups.ringing_at(LINE, "102").is_none());
        assert!(pickups.ringing_at(OTHER, "desk").is_none());
    }
}
