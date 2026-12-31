//! The life of one subscription: SUBSCRIBE, refresh before it expires, start a new dialog when the
//! PBX ended the old one, and unsubscribe at the end.

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use rsipstack::platform::CancellationToken;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::Instant;

use super::dialog::Dialog;
use super::package::{Carrier, EventPackage, Failure, Next, Signal, SoFar, Trouble};
use super::router::Watch;
use super::subscribe::{Asked, subscribe};
use super::{RETRY_DELAY, SubscriptionContext};
use crate::Transport;
use crate::sip::line::params::LineParams;

/// A refresh is sent when this share of the granted time has passed.
const REFRESH_NUMERATOR: u64 = 3;
const REFRESH_DENOMINATOR: u64 = 4;

fn refresh_after(granted_secs: u32) -> Duration {
    (Duration::from_secs(u64::from(granted_secs)) * REFRESH_NUMERATOR as u32
        / REFRESH_DENOMINATOR as u32)
        .max(Duration::from_secs(1))
}

/// A NOTIFY that is due.
struct Expected {
    /// When the SUBSCRIBE was sent.
    since: Instant,
    until: Instant,
    /// The SUBSCRIBE opened a new dialog, which every notifier answers with a NOTIFY at once
    /// (RFC 6665 section 4.2.1.2).
    is_new: bool,
}

/// Completes at `due`, or never without one.
async fn at(due: Option<Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => pending().await,
    }
}

/// Keeps the subscription alive until `stop`; `refresh` subscribes again at once.
pub(super) async fn run(
    params: Arc<LineParams>,
    package: Arc<dyn EventPackage>,
    ctx: SubscriptionContext,
    (stop, refresh): (CancellationToken, Arc<Notify>),
) {
    let (signals, mut inbox) = unbounded_channel();
    let mut subscription = Subscription::new(params, package, ctx, signals);
    loop {
        let (due, expected) = (subscription.due, &subscription.expected);
        let notify_until = expected.as_ref().map(|expected| expected.until);
        tokio::select! {
            () = stop.cancelled() => break,
            // One the PBX does not support stays off.
            () = refresh.notified(), if due.is_some() => subscription.ask_now(),
            Some(signal) = inbox.recv() => subscription.heard(signal),
            () = at(notify_until) => subscription.check_notify(),
            () = at(due) => subscription.renew().await,
        }
    }
    subscription.end().await;
}

struct Subscription {
    /// With the way that the last SUBSCRIBE took: that of the line, or TCP instead.
    params: Arc<LineParams>,
    /// As the line was given them.
    line_params: Arc<LineParams>,
    package: Arc<dyn EventPackage>,
    ctx: SubscriptionContext,
    signals: UnboundedSender<Signal>,
    dialog: Dialog,
    /// The time to ask for, in seconds.
    requested: u32,
    /// When the next SUBSCRIBE is due; `None` waits for the owner to stop the task.
    due: Option<Instant>,
    /// The PBX keeps the subscription until then, also when it hears nothing from us.
    valid_until: Option<Instant>,
    /// The NOTIFY that must follow a SUBSCRIBE.
    expected: Option<Expected>,
    /// The line uses UDP but this subscription uses TCP, because the state did not come.
    over_tcp: bool,
    /// The PBX has sent the state since it was last asked for it anew.
    is_known: bool,
    /// When the full state was last asked for because a NOTIFY was missing.
    gap_asked: Option<Instant>,
    /// The next SUBSCRIBE is due at once; the time that a NOTIFY names must not put it off.
    is_urgent: bool,
}

impl Subscription {
    fn new(
        params: Arc<LineParams>,
        package: Arc<dyn EventPackage>,
        ctx: SubscriptionContext,
        signals: UnboundedSender<Signal>,
    ) -> Self {
        tracing::info!(line_id = %params.line_id, target = %package.target(), package = package.event(), transport = ?params.transport, "subscribing");
        let subscription = Self {
            dialog: Dialog::new(&ctx.endpoint),
            requested: params.expires_secs,
            due: Some(Instant::now()),
            valid_until: None,
            expected: None,
            over_tcp: false,
            is_known: false,
            gap_asked: None,
            is_urgent: false,
            line_params: Arc::clone(&params),
            params,
            package,
            ctx,
            signals,
        };
        subscription.open_watch();
        subscription
    }

    fn open_watch(&self) {
        let watch = Watch::new(
            self.params.line_id,
            self.dialog.local_tag.clone(),
            Arc::clone(&self.package),
            self.signals.clone(),
        );
        self.ctx.router.open(self.dialog.call_id.value(), watch);
    }

    fn forget_watch(&self) {
        self.ctx.router.forget(self.dialog.call_id.value());
    }

    /// Starts a fresh dialog, to be opened after `pause` (`None`: never). The old watch is dropped and
    /// the new one opened before anything is sent.
    fn restart(&mut self, pause: Option<Duration>) {
        self.forget_watch();
        self.dialog = Dialog::new(&self.ctx.endpoint);
        self.open_watch();
        self.due = pause.map(|pause| Instant::now() + pause);
        self.valid_until = None;
    }

    fn so_far(&self) -> SoFar {
        let carrier = match self.params.transport {
            Transport::Udp => Carrier::Udp,
            _ if self.over_tcp => Carrier::TcpInstead,
            _ => Carrier::Stream,
        };
        SoFar {
            is_known: self.is_known,
            carrier,
        }
    }

    /// There is no state: the package says how to go on.
    fn in_trouble(&mut self, trouble: &Trouble) {
        tracing::info!(target = %self.package.target(), package = self.package.event(), reason = %trouble.reason(), "no subscription");
        let next = self.package.after(trouble, self.so_far());
        self.go_on(next);
    }

    fn go_on(&mut self, next: Next) {
        match next {
            Next::Again(pause) => self.restart(Some(pause)),
            Next::Never => self.restart(None),
            Next::OverTcp => {
                tracing::info!(target = %self.package.target(), "nothing came over UDP; asking over TCP");
                self.over_tcp = true;
                self.follow_line();
                self.restart(Some(Duration::ZERO));
            }
            Next::Instead { package, after } => {
                self.over_tcp = false;
                self.follow_line();
                self.is_known = false;
                self.package = package;
                self.restart(Some(after));
            }
        }
    }

    /// The PBX has granted `secs` more; the refresh is due before they are over.
    fn granted(&mut self, secs: u32) {
        let now = Instant::now();
        self.valid_until = Some(now + Duration::from_secs(secs.into()));
        if !self.is_urgent {
            self.due = Some(now + refresh_after(secs));
        }
    }

    fn ask_now(&mut self) {
        self.is_urgent = true;
        self.due = Some(Instant::now());
    }

    fn heard(&mut self, signal: Signal) {
        match signal {
            Signal::Expires(left) => self.granted(left),
            Signal::Known => self.is_known = true,
            Signal::Incomplete => self.close_gap(),
            Signal::Unreadable => self.in_trouble(&Trouble::Unreadable),
            Signal::Ended {
                reason,
                resubscribe,
            } => {
                self.is_known = false;
                self.in_trouble(&Trouble::Ended {
                    reason,
                    resubscribe,
                });
            }
        }
    }

    /// Asks for the full state, but not again and again when the PBX always counts wrongly.
    fn close_gap(&mut self) {
        let now = Instant::now();
        if self
            .gap_asked
            .is_none_or(|asked| now - asked >= RETRY_DELAY)
        {
            self.gap_asked = Some(now);
            self.ask_now();
        }
    }

    /// The time for the NOTIFY is up: without one the way back from the PBX may be closed.
    fn check_notify(&mut self) {
        let Some(Expected { since, is_new, .. }) = self.expected.take() else {
            return;
        };
        if let Some(next) = self.package.not_notified(self.so_far()) {
            self.go_on(next);
            return;
        }
        let (lines, line_id) = (&self.ctx.lines, self.params.line_id);
        if lines.was_heard_since(line_id, since) {
            return;
        }
        if is_new || lines.is_silent(line_id) {
            lines.missed(line_id);
            self.due = Some(Instant::now() + RETRY_DELAY);
        } else {
            // Some PBXs answer a refresh without a NOTIFY; only a new dialog is a proof.
            self.restart(Some(Duration::ZERO));
        }
    }

    /// Takes the way to the PBX that the line has found; returns whether there is one.
    fn follow_line(&mut self) -> bool {
        let Some(params) = self.ctx.lines.found_way(&self.line_params) else {
            return false;
        };
        // What goes over a connection anyway needs no other one.
        self.over_tcp &= params.transport == Transport::Udp;
        self.params = Arc::new(if self.over_tcp {
            params.over_tcp()
        } else {
            params
        });
        true
    }

    /// Sends the SUBSCRIBE that is due.
    async fn renew(&mut self) {
        self.is_urgent = false;
        if !self.follow_line() {
            // The news that the line has registered comes sooner.
            self.due = Some(Instant::now() + RETRY_DELAY);
            return;
        }
        let (is_new, since) = (!self.dialog.is_established(), Instant::now());
        match self.subscribe(self.requested).await {
            Ok(0) => self.in_trouble(&Trouble::NoTime),
            Ok(granted) => {
                let (call_id, remote_tag) = (&self.dialog.call_id, &self.dialog.remote_tag);
                let router = &self.ctx.router;
                router.established(call_id.value(), remote_tag.as_ref());
                self.expected = Some(Expected {
                    since,
                    until: Instant::now() + self.ctx.notify_wait,
                    is_new,
                });
                self.granted(granted);
            }
            Err(failure) => self.failed(failure),
        }
    }

    async fn subscribe(&mut self, expires: u32) -> Result<u32, Failure> {
        let asked = Asked {
            params: &self.params,
            package: self.package.as_ref(),
            over_tcp: self.over_tcp,
        };
        subscribe(&self.ctx, &asked, &mut self.dialog, expires).await
    }

    fn failed(&mut self, failure: Failure) {
        // RFC 3261 §21.4.17: 423 names the shortest interval the PBX accepts.
        if failure.status == Some(423)
            && let Some(min) = failure.min_expires.filter(|min| *min > self.requested)
        {
            self.requested = min;
            self.due = Some(Instant::now());
            return;
        }
        // RFC 6665 section 4.1.2.2: only 481 ends a subscription before its time. Without an answer
        // the way to the PBX may be gone for a moment, so the same dialog is refreshed later.
        if failure.status.is_none() && self.valid_until.is_some_and(|end| Instant::now() < end) {
            tracing::debug!(target = %self.package.target(), reason = %failure.reason, "a refresh got no answer; the subscription stays");
            self.due = Some(Instant::now() + RETRY_DELAY);
            return;
        }
        // RFC 6665 §4.1.2.2: 481 on a refresh means the dialog is gone; subscribe anew at once.
        if failure.status == Some(481) && self.dialog.is_established() {
            tracing::info!(target = %self.package.target(), "the PBX has forgotten the subscription; asking anew");
            self.restart(Some(Duration::ZERO));
            return;
        }
        self.in_trouble(&Trouble::Refused(failure));
    }

    /// Unsubscribes (`Expires: 0`) from what the PBX still runs.
    async fn end(mut self) {
        if !self.dialog.is_established() {
            self.forget_watch();
            return;
        }
        match tokio::time::timeout(self.ctx.stop_timeout, self.subscribe(0)).await {
            Ok(Ok(_)) => {
                let call_id = self.dialog.call_id.value().to_owned();
                self.ctx.router.close(call_id);
                return;
            }
            // RFC 6665 §4.1.2.2: the PBX already ended the subscription, which is what the
            // unsubscribe wanted.
            Ok(Err(failure)) if failure.status == Some(481) => {
                tracing::debug!(target = %self.package.target(), "the subscription was already gone at unsubscribe");
            }
            Ok(Err(failure)) => {
                tracing::warn!(target = %self.package.target(), reason = %failure.reason, "unsubscribe failed");
            }
            Err(_) => tracing::warn!(target = %self.package.target(), "unsubscribe timed out"),
        }
        self.forget_watch();
    }
}

#[cfg(test)]
mod tests;
