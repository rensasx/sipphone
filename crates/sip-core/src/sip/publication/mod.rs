//! Tells the PBX what a line is doing, for the lamps of others: event state publication (RFC 3903) of
//! the `presence` package. One publication from the first REGISTER that the PBX takes until the
//! registration ends. A PBX that does not take it is left alone until the next registration.

mod document;
mod task;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rsipstack::platform::CancellationToken;
use rsipstack::transaction::endpoint::EndpointInnerRef;
use tokio::sync::{Notify, watch};

use super::call::Activity;
use super::line::LineTable;
use super::line::params::LineParams;
use crate::LineId;
use task::Publication;

/// Shared by the publications of all lines.
#[derive(Clone)]
pub(super) struct PublicationContext {
    pub endpoint: EndpointInnerRef,
    pub lines: LineTable,
    pub activity: watch::Receiver<Activity>,
    /// How long the last PUBLISH may take.
    pub stop_timeout: Duration,
}

struct Running {
    refresh: Arc<Notify>,
    /// Ends with the registration.
    registration: CancellationToken,
    stop: CancellationToken,
}

pub(super) struct Publications {
    ctx: PublicationContext,
    running: HashMap<LineId, Running>,
}

impl Publications {
    pub fn new(ctx: PublicationContext) -> Self {
        Self {
            ctx,
            running: HashMap::new(),
        }
    }

    /// Publishes once for each `registration`: the token that ends with it.
    pub fn start(&mut self, params: &Arc<LineParams>, registration: &CancellationToken) {
        let running = self.running.get(&params.line_id);
        let is_running = running.is_some_and(|line| !line.registration.is_cancelled());
        if !params.publish_state || registration.is_cancelled() || is_running {
            return;
        }
        let (stop, refresh) = (registration.child_token(), Arc::new(Notify::new()));
        let publication = Publication::new(Arc::clone(params), self.ctx.clone());
        tokio::spawn(publication.run(stop.clone(), Arc::clone(&refresh)));
        let registration = registration.clone();
        let running = Running {
            refresh,
            registration,
            stop,
        };
        self.running.insert(params.line_id, running);
    }

    /// Publishes again at once: the line has moved, perhaps to another server.
    pub fn refresh(&self, line_id: LineId) {
        if let Some(line) = self.running.get(&line_id) {
            line.refresh.notify_one();
        }
    }

    /// The line is not in use any more.
    pub fn stop(&mut self, line_id: LineId) {
        if let Some(line) = self.running.remove(&line_id) {
            line.stop.cancel();
        }
    }
}
