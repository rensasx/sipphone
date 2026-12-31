//! Subscriptions (RFC 6665): the task that keeps one alive, and the router that takes the NOTIFYs to
//! them. What they are about lies above: `EventPackage` is all that is known of it here.

mod dialog;
mod package;
mod per_line;
mod router;
mod subscribe;
mod task;

use std::sync::Arc;
use std::time::Duration;

use rsipstack::platform::CancellationToken;
use rsipstack::transaction::endpoint::EndpointInnerRef;
use tokio::sync::Notify;

use super::line::LineTable;
use super::line::params::LineParams;
pub(super) use package::{
    Carrier, EventPackage, Failure, Next, NotifyBody, RequestBody, Signal, SoFar, Trouble,
    Unsupported,
};
pub(super) use per_line::PerLine;
pub(super) use router::Router;

/// Pause before a failed or ended subscription is tried again when the PBX gives no `Retry-After`.
pub(super) const RETRY_DELAY: Duration = Duration::from_secs(30);

/// Shared by every subscription of the engine.
#[derive(Clone)]
pub(super) struct SubscriptionContext {
    pub endpoint: EndpointInnerRef,
    pub router: Router,
    /// Also told what the subscriptions show about the way back from the PBX.
    pub lines: LineTable,
    pub stop_timeout: Duration,
    /// See `EngineConfig::notify_wait`.
    pub notify_wait: Duration,
}

/// Handle to the running subscriptions that belong together.
pub(super) struct SubscriptionTask {
    stop: CancellationToken,
    /// One per subscription.
    refresh: Vec<Arc<Notify>>,
    /// Ends when all of the subscriptions have ended.
    pub handle: tokio::task::JoinHandle<()>,
}

impl SubscriptionTask {
    /// One subscription for each package, until `stop`.
    pub fn start(
        params: &Arc<LineParams>,
        packages: Vec<Arc<dyn EventPackage>>,
        ctx: &SubscriptionContext,
        stop: CancellationToken,
    ) -> Self {
        let mut refresh = Vec::new();
        let mut tasks = Vec::new();
        for package in packages {
            let asked = Arc::new(Notify::new());
            let signals = (stop.clone(), Arc::clone(&asked));
            refresh.push(asked);
            let task = task::run(Arc::clone(params), package, ctx.clone(), signals);
            tasks.push(tokio::spawn(task));
        }
        let handle = tokio::spawn(async move {
            for task in tasks {
                if task.await.is_err() {
                    tracing::warn!("a subscription task panicked");
                }
            }
        });
        Self {
            stop,
            refresh,
            handle,
        }
    }

    /// Subscribes again at once, which tells the PBX our present address.
    pub fn refresh(&self) {
        for subscription in &self.refresh {
            subscription.notify_one();
        }
    }

    /// Ends the subscriptions (`Expires: 0`) and the task.
    pub fn stop(&self) {
        self.stop.cancel();
    }
}
