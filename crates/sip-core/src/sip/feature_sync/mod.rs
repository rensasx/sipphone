//! Do Not Disturb kept in step with the PBX, both ways: the `as-feature-event` package ("Device Feature
//! Key Synchronization" of BroadSoft, whose documents are those of ECMA-323). No RFC describes it, but
//! BroadWorks, FreeSWITCH, OpenSIPS and others offer it, and desk phones use it.

mod document;
mod features;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rsipstack::platform::CancellationToken;

use super::line::params::LineParams;
use super::subscription::{PerLine, SubscriptionContext};
use crate::LineId;
use crate::contract::EventSender;
use features::Features;

/// What the PBX has still to be told, by line.
#[derive(Clone, Default)]
struct Wishes(Arc<Mutex<HashMap<LineId, bool>>>);

impl Wishes {
    fn get(&self) -> MutexGuard<'_, HashMap<LineId, bool>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The subscriptions of the registered lines that want it.
pub(super) struct FeatureSync {
    lines: PerLine,
    events: EventSender,
    wishes: Wishes,
}

impl FeatureSync {
    pub fn new(ctx: SubscriptionContext, events: EventSender) -> Self {
        Self {
            lines: PerLine::new(ctx),
            events,
            wishes: Wishes::default(),
        }
    }

    pub fn start(&mut self, params: &Arc<LineParams>, registration: &CancellationToken) {
        if !params.dnd_sync {
            return;
        }
        let host = &params.server.host_with_port.host;
        let features = Features::new(
            params.line_id,
            format!("{}@{host}", params.username),
            self.events.clone(),
            self.wishes.clone(),
        );
        self.lines.start(params, registration, Arc::new(features));
    }

    /// Tells the PBX, at once or as soon as the line is registered.
    pub fn set_dnd(&self, line_id: LineId, on: bool) {
        self.wishes.get().insert(line_id, on);
        self.lines.refresh(line_id);
    }

    /// Subscribes again at once, which tells the PBX our present address.
    pub fn refresh(&self, line_id: LineId) {
        self.lines.refresh(line_id);
    }

    /// The line is not in use any more.
    pub fn stop(&mut self, line_id: LineId) {
        self.wishes.get().remove(&line_id);
        self.lines.stop(line_id);
    }
}
