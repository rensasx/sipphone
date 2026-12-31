//! The running registration of one line: start it, wake it, stop it, or replace it when the line's
//! settings have changed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rsipstack::platform::CancellationToken;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::LineContext;
use super::cycle::run;
use crate::sip::line::params::LineParams;

/// What the engine tells the task, and the other way round.
#[derive(Default)]
pub(super) struct Control {
    pub stop: CancellationToken,
    pub reconnect: Arc<Notify>,
    /// Remove the binding (`expires=0`) before the task ends.
    pub unregister: AtomicBool,
    /// Another task goes on with this line, so this one ends without a word.
    pub replaced: AtomicBool,
    /// The registrar has accepted the line and has not been out of reach since.
    pub registered: AtomicBool,
}

/// Handle to a running registration task.
pub(in crate::sip) struct LineTask {
    params: Arc<LineParams>,
    control: Arc<Control>,
    pub handle: JoinHandle<()>,
}

impl LineTask {
    pub fn spawn(params: Arc<LineParams>, ctx: LineContext) -> Self {
        Self::spawn_after(None, params, ctx)
    }

    /// Goes on with new settings. A registration that the new one does not overwrite is removed
    /// first, or the PBX would keep sending calls to it until it expires.
    pub fn replace(self, params: Arc<LineParams>, ctx: LineContext) -> Self {
        let overwritten = self.params.same_binding(&params);
        if overwritten || !self.control.registered.load(Ordering::SeqCst) {
            self.stop(false);
            self.handle.abort();
            return Self::spawn(params, ctx);
        }
        self.control.replaced.store(true, Ordering::SeqCst);
        self.stop(true);
        Self::spawn_after(Some(self.handle), params, ctx)
    }

    fn spawn_after(
        previous: Option<JoinHandle<()>>,
        params: Arc<LineParams>,
        ctx: LineContext,
    ) -> Self {
        let control = Arc::new(Control::default());
        let (own_params, own_control) = (Arc::clone(&params), Arc::clone(&control));
        let handle = tokio::spawn(async move {
            if let Some(mut previous) = previous
                && tokio::time::timeout(ctx.unregister_timeout, &mut previous)
                    .await
                    .is_err()
            {
                tracing::warn!(line_id = %own_params.line_id, "the old registration was not removed in time");
                previous.abort();
            }
            run(own_params, ctx, own_control).await;
        });
        Self {
            params,
            control,
            handle,
        }
    }

    /// Retires the line's cached stream socket and wakes the registration loop to reconnect.
    pub fn reconnect(&self) {
        self.control.reconnect.notify_one();
    }

    /// Stops refreshing and, when `unregister`, removes the binding (`expires=0`) before the task ends.
    pub fn stop(&self, unregister: bool) {
        self.control.unregister.store(unregister, Ordering::SeqCst);
        self.control.stop.cancel();
    }
}
