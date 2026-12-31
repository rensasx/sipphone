//! Lamps: what each watched extension is doing (RFC 4235) and whether it can be reached (RFC 3856).

pub(super) mod dialog_info;
pub(super) mod dialogs;
mod lamp;
mod pickup;
pub(super) mod pidf;
mod reachability;

use std::sync::{Arc, Mutex};

use rsipstack::platform::CancellationToken;

use super::line::params::LineParams;
use super::subscription::{EventPackage, SubscriptionContext, SubscriptionTask};
use crate::contract::EventSender;
use lamp::Lamp;
pub(super) use pickup::PickupTargets;
use reachability::Reachability;

/// Watches single extensions.
pub(super) struct Lamps {
    pub ctx: SubscriptionContext,
    pub events: EventSender,
    /// Told which call rings where.
    pub pickups: PickupTargets,
}

impl Lamps {
    /// Follows the extension `target` (`user@host`) until the task is stopped.
    pub fn watch(&self, params: &Arc<LineParams>, target: &str) -> SubscriptionTask {
        let packages = self.packages(params, target);
        SubscriptionTask::start(params, packages, &self.ctx, CancellationToken::new())
    }

    pub(in crate::sip) fn packages(
        &self,
        params: &LineParams,
        target: &str,
    ) -> Vec<Arc<dyn EventPackage>> {
        let line_id = params.line_id;
        vec![
            Arc::new(Lamp {
                line_id,
                target: target.to_owned(),
                events: self.events.clone(),
                pickups: self.pickups.clone(),
                dialogs: Mutex::default(),
            }),
            Arc::new(Reachability {
                line_id,
                target: target.to_owned(),
                events: self.events.clone(),
            }),
        ]
    }
}
