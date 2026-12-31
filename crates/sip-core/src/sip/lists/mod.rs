//! Lists of the PBX (RFC 4662): one subscription that tells the state of many extensions.

mod members;
pub(super) mod resource_list;
mod watched;

use std::sync::Arc;

use rsipstack::platform::CancellationToken;

use super::blf::PickupTargets;
use super::line::params::LineParams;
use super::subscription::{EventPackage, SubscriptionContext, SubscriptionTask};
use crate::PbxList;
use crate::contract::EventSender;
use members::About;
use watched::WatchedList;

/// Follows lists of the PBX.
pub(super) struct Lists {
    pub ctx: SubscriptionContext,
    pub events: EventSender,
    /// Told which call rings where.
    pub pickups: PickupTargets,
}

impl Lists {
    /// Follows the list that the PBX calls `name` until the task is stopped.
    pub fn follow(&self, params: &Arc<LineParams>, list: PbxList, name: &str) -> SubscriptionTask {
        let packages = self.packages(params, list, name);
        SubscriptionTask::start(params, packages, &self.ctx, CancellationToken::new())
    }

    /// One NOTIFY of a list tells one event package.
    pub(in crate::sip) fn packages(
        &self,
        params: &LineParams,
        list: PbxList,
        name: &str,
    ) -> Vec<Arc<dyn EventPackage>> {
        let named = format!("{name}@{}", params.server.host_with_port.host);
        let about: &[About] = match list {
            PbxList::Extensions => &[About::Lamps, About::Reachability],
            // A place is taken or free; there is nothing to reach.
            PbxList::Parking => &[About::Lamps],
        };
        let package = |about: &About| -> Arc<dyn EventPackage> {
            Arc::new(WatchedList {
                line_id: params.line_id,
                list,
                about: *about,
                target: named.clone(),
                named: named.clone(),
                events: self.events.clone(),
                lines: self.ctx.lines.clone(),
                pickups: self.pickups.clone(),
                heard: Arc::default(),
            })
        };
        about.iter().map(package).collect()
    }
}
