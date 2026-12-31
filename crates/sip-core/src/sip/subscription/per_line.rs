//! One subscription of a kind for each line: from the first REGISTER that the PBX takes until the
//! registration ends.

use std::collections::HashMap;
use std::sync::Arc;

use rsipstack::platform::CancellationToken;

use super::{EventPackage, SubscriptionContext, SubscriptionTask};
use crate::LineId;
use crate::sip::line::params::LineParams;

pub(in crate::sip) struct PerLine {
    pub ctx: SubscriptionContext,
    running: HashMap<LineId, Running>,
}

struct Running {
    task: SubscriptionTask,
    /// Ends with the registration, before anybody here hears of it.
    registration: CancellationToken,
}

impl PerLine {
    pub fn new(ctx: SubscriptionContext) -> Self {
        Self {
            ctx,
            running: HashMap::new(),
        }
    }

    pub fn is_running(&self, line_id: LineId) -> bool {
        let running = self.running.get(&line_id);
        running.is_some_and(|line| !line.registration.is_cancelled())
    }

    /// Subscribes once for each `registration`: the token that ends with it, and ends the subscription
    /// too. News of one that has ended meanwhile starts nothing.
    pub fn start(
        &mut self,
        params: &Arc<LineParams>,
        registration: &CancellationToken,
        package: Arc<dyn EventPackage>,
    ) {
        let line_id = params.line_id;
        if registration.is_cancelled() || self.is_running(line_id) {
            return;
        }
        let stop = registration.child_token();
        let task = SubscriptionTask::start(params, vec![package], &self.ctx, stop);
        let registration = registration.clone();
        self.running.insert(line_id, Running { task, registration });
    }

    /// Subscribes again at once, which tells the PBX our present address and what the package has to say.
    pub fn refresh(&self, line_id: LineId) {
        if let Some(line) = self.running.get(&line_id) {
            line.task.refresh();
        }
    }

    /// The line is not in use any more.
    pub fn stop(&mut self, line_id: LineId) {
        if let Some(line) = self.running.remove(&line_id) {
            line.task.stop();
        }
    }
}
