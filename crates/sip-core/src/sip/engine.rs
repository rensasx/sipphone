//! SIP worker loop: owns the endpoint and one registration task per enabled line.

mod watched_line;

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use self::watched_line::{WatchedLine, watched_line};
use super::Command;
use super::blf::{Lamps, PickupTargets};
use super::call::CallHub;
use super::feature_sync::FeatureSync;
use super::incoming;
use super::line::LineTable;
use super::line::params::LineParams;
use super::lists::Lists;
use super::mwi::Mailboxes;
use super::publication::{PublicationContext, Publications};
use super::registration::{LineContext, LineTask, Registered};
use super::subscription::{Router, SubscriptionContext};
use super::transport::{self, Peers, Transports};
use crate::config::EngineConfig;
use crate::contract::{EventSender, tell};
use crate::error::SipResult;
use crate::{
    AudioChoice, CallEnd, CallEvent, LineId, PbxList, RegistrationState, SipEvent, Transport,
};

/// Runs until the client is dropped or a `Shutdown` command arrives.
pub(super) async fn run(
    mut commands: UnboundedReceiver<Command>,
    events: EventSender,
    config: EngineConfig,
    call_ids: Arc<AtomicU64>,
) {
    let peers = Peers::default();
    let transports = match transport::start(
        config.tls_trust.clone(),
        config.tls_client_identity.clone(),
        &config.tls_spki_pins,
        config.request_timeout,
        Arc::new(AtomicU32::new(config.session_timer_secs)),
        peers.view(),
        config.network.clone(),
    )
    .await
    {
        Ok(transports) => transports,
        Err(err) => {
            tracing::error!(%err, "SIP engine could not start");
            reject_everything(commands, events, err.to_string()).await;
            return;
        }
    };
    let (news, mut registered) = unbounded_channel();
    let known = LineTable::new(peers, events.clone(), config.network.clone());
    let mut engine = Engine::new(transports, known, events, &config, call_ids, news);
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else {
                    break;
                };
                if engine.perform(command).await.is_break() {
                    return;
                }
            }
            Some(line) = registered.recv() => engine.line_registered(&line),
        }
    }
    engine.transports.shutdown();
}

fn registration_failed(line_id: LineId, reason: String) -> SipEvent {
    SipEvent::Registration {
        line_id,
        state: RegistrationState::Failed { reason },
    }
}

fn call_failed(call_id: u64, reason: String) -> SipEvent {
    SipEvent::Call {
        call_id,
        event: CallEvent::Ended(CallEnd::Failed(reason)),
    }
}

fn code_dialed(line_id: LineId, code: String, outcome: Result<(), String>) -> SipEvent {
    SipEvent::FeatureCode {
        line_id,
        code,
        outcome,
    }
}

/// Waits for a task that was told to stop; returns whether it ended in time.
async fn ends_within(limit: Duration, task: JoinHandle<()>) -> bool {
    tokio::time::timeout(limit, task).await.is_ok()
}

/// What the worker loop owns: the transports, the lines and their subscriptions, and the calls.
struct Engine {
    transports: Transports,
    events: EventSender,
    /// How long a line or a subscription may take to say goodbye.
    stop_timeout: Duration,
    lamps: Lamps,
    lists: Lists,
    line_ctx: LineContext,
    pickups: PickupTargets,
    calls: CallHub,
    /// What is known of the lines, shared by all of these.
    known: LineTable,
    lines: HashMap<LineId, LineTask>,
    watched: HashMap<LineId, WatchedLine>,
    mailboxes: Mailboxes,
    features: FeatureSync,
    publications: Publications,
}

impl Engine {
    fn new(
        mut transports: Transports,
        known: LineTable,
        events: EventSender,
        config: &EngineConfig,
        call_ids: Arc<AtomicU64>,
        news: UnboundedSender<Registered>,
    ) -> Self {
        let router = Router::new(known.clone());
        let pickups = PickupTargets::default();
        let subscriptions = SubscriptionContext {
            endpoint: transports.endpoint.clone(),
            router: router.clone(),
            lines: known.clone(),
            stop_timeout: config.unregister_timeout,
            notify_wait: config.notify_wait,
        };
        let line_ctx = LineContext {
            endpoint: transports.endpoint.clone(),
            events: events.clone(),
            tls: transports.secured.tls.clone(),
            websocket: transports.secured.websocket.clone(),
            lines: known.clone(),
            our_address: Arc::clone(&transports.our_address),
            unregister_timeout: config.unregister_timeout,
            server_check_interval: config.server_check_interval,
            watch_network: config.watch_network,
            news,
        };
        if let Err(reason) = &line_ctx.tls {
            tracing::warn!(%reason, "TLS lines will report this reason");
        }
        let calls = CallHub::new(
            transports.endpoint.clone(),
            events.clone(),
            known.clone(),
            Arc::clone(&transports.our_address),
            (call_ids, Arc::clone(&transports.session_timer)),
            transports.secured.turn.clone(),
            config,
        );
        if let Some(requests) = transports.incoming.take() {
            incoming::spawn(requests, known.clone(), router, calls.clone());
        }
        Self {
            transports,
            stop_timeout: config.unregister_timeout,
            mailboxes: Mailboxes::new(subscriptions.clone(), events.clone()),
            features: FeatureSync::new(subscriptions.clone(), events.clone()),
            publications: Publications::new(PublicationContext {
                endpoint: subscriptions.endpoint.clone(),
                lines: known.clone(),
                activity: calls.activity(),
                stop_timeout: config.unregister_timeout,
            }),
            lamps: Lamps {
                ctx: subscriptions.clone(),
                events: events.clone(),
                pickups: pickups.clone(),
            },
            lists: Lists {
                ctx: subscriptions,
                events: events.clone(),
                pickups: pickups.clone(),
            },
            events,
            line_ctx,
            pickups,
            calls,
            known,
            lines: HashMap::new(),
            watched: HashMap::new(),
        }
    }

    /// Carries out one command; breaks once the engine has shut down.
    async fn perform(&mut self, command: Command) -> ControlFlow<()> {
        match command {
            Command::Register(params) => self.register(*params).await,
            Command::Unregister { line_id } => self.unregister(line_id),
            Command::WatchBlf { params, targets } => self.watch(*params, targets).await,
            Command::WatchLists { params, lists } => self.watch_lists(*params, &lists).await,
            Command::Dial {
                call_id,
                params,
                target,
                audio,
                pickup,
            } => self.dial(call_id, *params, target, audio, pickup).await,
            Command::Call { call_id, action } => self.calls.act(call_id, action),
            Command::AudioTuning(tuning) => self.calls.audio.set_tuning(tuning),
            Command::FindAudioDevices(choice) => self.calls.audio.report_devices(choice),
            Command::Speakerphone(on) => self.calls.audio.set_speakerphone(on),
            Command::Statistics(every) => self.calls.set_statistics(every),
            Command::CallWaiting(enabled) => self.calls.set_call_waiting(enabled),
            Command::DoNotDisturb(dnd) => self.calls.set_do_not_disturb(dnd),
            Command::UserStatus(status) => self.calls.set_user_status(status),
            Command::DialFeatureCode { params, code } => {
                self.dial_feature_code(*params, code).await;
            }
            Command::PbxDnd { line_id, on } => self.features.set_dnd(line_id, on),
            Command::AutoAnswer(audio) => self.calls.set_auto_answer(audio),
            Command::CallTimers {
                media_timeout_secs,
                session_timer_secs,
            } => self
                .calls
                .set_timers(media_timeout_secs, session_timer_secs),
            Command::NetworkChanged => self.network_changed(),
            Command::Shutdown { done } => {
                self.shut_down().await;
                if done.send(()).is_err() {
                    tracing::debug!("shutdown requester is gone");
                }
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// Opens the UDP listener when a line that uses it needs one.
    async fn ensure_transport(&mut self, params: &LineParams) -> SipResult<()> {
        let opened = match params.transport {
            Transport::Auto | Transport::Udp => self.transports.ensure_udp().await,
            Transport::Tls | Transport::Tcp | Transport::Wss => Ok(()),
        };
        match opened {
            Err(err) if params.transport == Transport::Auto => {
                tracing::warn!(%err, "the server is looked for without UDP");
                Ok(())
            }
            opened => opened,
        }
    }

    async fn register(&mut self, params: LineParams) {
        let line_id = params.line_id;
        if let Err(err) = self.ensure_transport(&params).await {
            tell(&self.events, registration_failed(line_id, err.to_string()));
            return;
        }
        let params = Arc::new(params);
        self.known.starts(Arc::clone(&params));
        let ctx = self.line_ctx.clone();
        let task = match self.lines.remove(&line_id) {
            Some(previous) => previous.replace(params, ctx),
            None => LineTask::spawn(params, ctx),
        };
        self.lines.insert(line_id, task);
    }

    fn unregister(&mut self, line_id: LineId) {
        if let Some(task) = self.lines.get(&line_id) {
            task.stop(true);
        }
        self.known.stopped(line_id);
        self.mailboxes.stop(line_id);
        self.features.stop(line_id);
        self.publications.stop(line_id);
        if let Some(line) = self.watched.remove(&line_id) {
            line.stop_all();
        }
    }

    async fn watch(&mut self, params: LineParams, targets: Vec<String>) {
        if let Err(err) = self.ensure_transport(&params).await {
            tracing::warn!(%err, "cannot open UDP listener for BLF");
            return;
        }
        watched_line(&mut self.watched, params).watch(targets, &self.lamps);
    }

    async fn watch_lists(&mut self, params: LineParams, lists: &[PbxList]) {
        if let Err(err) = self.ensure_transport(&params).await {
            tracing::warn!(%err, "cannot open UDP listener for the lists of the PBX");
            return;
        }
        let names = [
            (PbxList::Extensions, params.extension_list.clone()),
            (PbxList::Parking, params.parking_list.clone()),
        ];
        let wanted = names
            .into_iter()
            .filter(|(list, name)| lists.contains(list) && !name.is_empty())
            .collect();
        watched_line(&mut self.watched, params).follow_lists(wanted, &self.lists);
    }

    /// Dials a code that changes a setting of the PBX, beside whatever calls there are.
    async fn dial_feature_code(&mut self, params: LineParams, code: String) {
        let params = self.known.way_now(&params);
        let ready = self.ensure_transport(&params).await;
        let (calls, events) = (self.calls.clone(), self.events.clone());
        tokio::spawn(async move {
            let outcome = match ready {
                Ok(()) => calls.dial_feature_code(&params, &code).await,
                Err(err) => Err(err),
            };
            let outcome = outcome.map_err(|err| err.to_string());
            tell(&events, code_dialed(params.line_id, code, outcome));
        });
    }

    async fn dial(
        &mut self,
        call_id: u64,
        params: LineParams,
        target: String,
        audio: AudioChoice,
        pickup: bool,
    ) {
        let params = self.known.way_now(&params);
        if let Err(err) = self.ensure_transport(&params).await {
            tell(&self.events, call_failed(call_id, err.to_string()));
            return;
        }
        if !pickup {
            self.calls.dial(call_id, Arc::new(params), target, audio);
            return;
        }
        let replaces = self.pickups.ringing_at(params.line_id, &target);
        if replaces.is_some() {
            self.calls
                .dial_with_replaces(call_id, Arc::new(params), target, audio, replaces);
        } else if params.pickup_prefix.is_empty() {
            let why =
                "the server does not say which call rings there, and the line has no pickup code";
            tell(&self.events, call_failed(call_id, why.into()));
        } else {
            // Many PBXs (Asterisk) report the ringing without the call's identifiers.
            let code = format!("{}{target}", params.pickup_prefix);
            self.calls.dial(call_id, Arc::new(params), code, audio);
        }
    }

    /// The line is registered. When it has moved, what runs on it has to tell the PBX.
    fn line_registered(&mut self, line: &Registered) {
        let line_id = line.params.line_id;
        if line.moved {
            self.mailboxes.refresh(line_id);
            self.features.refresh(line_id);
            self.publications.refresh(line_id);
            self.calls.relocate(line_id);
            if let Some(watched) = self.watched.get(&line_id) {
                watched.refresh_all();
            }
        }
        self.mailboxes.start(&line.params, &line.stop);
        self.features.start(&line.params, &line.stop);
        self.publications.start(&line.params, &line.stop);
    }

    fn network_changed(&self) {
        self.known.forget_public_addresses();
        for task in self.lines.values() {
            task.reconnect();
        }
    }

    async fn shut_down(&mut self) {
        self.calls.end_all(self.stop_timeout).await;
        for line in self.watched.values() {
            line.stop_all();
        }
        for task in self.lines.values() {
            task.stop(true);
        }
        for (line_id, task) in self.lines.drain() {
            if !ends_within(self.stop_timeout, task.handle).await {
                tracing::warn!(%line_id, "line did not unregister before shutdown");
            }
        }
        for (_, line) in self.watched.drain() {
            for task in line.into_tasks() {
                if !ends_within(self.stop_timeout, task.handle).await {
                    tracing::warn!("BLF subscription did not end before shutdown");
                }
            }
        }
        self.transports.shutdown();
    }
}

/// After a failed start every line reports the reason instead of silently doing nothing.
async fn reject_everything(
    mut commands: UnboundedReceiver<Command>,
    events: EventSender,
    reason: String,
) {
    while let Some(command) = commands.recv().await {
        match command {
            Command::Register(params) => {
                tell(&events, registration_failed(params.line_id, reason.clone()));
            }
            Command::Unregister { .. }
            | Command::WatchBlf { .. }
            | Command::WatchLists { .. }
            | Command::Call { .. }
            | Command::CallWaiting(_)
            | Command::DoNotDisturb(_)
            | Command::UserStatus(_)
            | Command::PbxDnd { .. }
            | Command::Statistics(_)
            | Command::AudioTuning(_)
            | Command::FindAudioDevices(_)
            | Command::Speakerphone(_)
            | Command::AutoAnswer(_)
            | Command::CallTimers { .. }
            | Command::NetworkChanged => {}
            Command::Dial { call_id, .. } => {
                tell(&events, call_failed(call_id, reason.clone()));
            }
            Command::DialFeatureCode { params, code } => {
                tell(
                    &events,
                    code_dialed(params.line_id, code, Err(reason.clone())),
                );
            }
            Command::Shutdown { done } => {
                if done.send(()).is_err() {
                    tracing::debug!("shutdown requester is gone");
                }
                return;
            }
        }
    }
}
