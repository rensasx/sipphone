//! The life of one registration (RFC 3261 section 10.2): REGISTER, refresh before it
//! expires, connect anew when the way to the server changes, and unregister at the end.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rsipstack::dialog::authenticate::Credential;
use rsipstack::dialog::registration::Registration;
use rsipstack::sip::{Auth, Header, Response, Scheme, StatusCode, Uri, typed};
use rsipstack::transport::SipAddr;
use rsipstack::transport::connection::SipConnection;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::route::{flow_to_server, open_connection};
use super::search::Search;
use super::seen_address::SeenAddress;
use super::task::Control;
use super::{LineContext, Registered, server_check};
use crate::contract::tell;
use crate::sip::line::params::{LineParams, contact_transport_params};
use crate::sip::line::place::Place;
use crate::sip::message::capabilities::RELIABLE_TAG;
use crate::sip::message::phrase;
use crate::sip::network::Path;
use crate::sip::transport::our_address::is_stream;
use crate::sip::transport::way::{Way, close, connection_closed};
use crate::{LineId, RegistrationState, SipEvent, Transport};

/// Initial and maximum retry delays after a failed or rejected REGISTER (exponential back-off).
const REGISTER_RETRY_BASE: Duration = Duration::from_secs(5);
const REGISTER_RETRY_MAX: Duration = Duration::from_secs(60);
/// The longest pause while the server is out of reach: the line is back soon after the server is.
const UNREACHABLE_RETRY_MAX: Duration = Duration::from_secs(10);
/// A line whose connection keeps closing registers again at most this often.
const RECONNECT_GAP: Duration = Duration::from_secs(1);

/// Time to connect to the server; a host that is switched off refuses nothing, it stays silent.
const CONNECT_WAIT: Duration = Duration::from_secs(5);

/// Refresh share of the granted registration lifetime (3/4 = 75%). RFC 3261 section 10.2.4 only wants
/// it to be before the end.
const REGISTER_REFRESH_NUMERATOR: u32 = 3;
const REGISTER_REFRESH_DENOMINATOR: u32 = 4;

fn emit(ctx: &LineContext, line_id: LineId, state: RegistrationState) {
    tracing::info!(%line_id, ?state, "registration");
    if ctx
        .events
        .send(SipEvent::Registration { line_id, state })
        .is_err()
    {
        tracing::debug!(%line_id, "SIP event receiver is closed");
    }
}

/// Completes when the line has to connect anew: it was told to, or, when it is to `watch` the network
/// itself, that has changed or the device has slept.
async fn reconnect_due(reconnect: &Notify, path: &mut Path, watch: bool) {
    tokio::select! {
        () = reconnect.notified() => {}
        () = path.changed(), if watch => {}
    }
}

/// A line whose task died of a panic must not go on looking registered.
struct FailureReport {
    ctx: LineContext,
    line_id: LineId,
}

impl Drop for FailureReport {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let reason = String::from("internal error");
            emit(
                &self.ctx,
                self.line_id,
                RegistrationState::Failed { reason },
            );
        }
    }
}

/// Why no line can use this transport.
fn unavailable(transport: Transport, ctx: &LineContext) -> Option<String> {
    match transport {
        Transport::Tls => ctx.tls.as_ref().err().cloned(),
        Transport::Wss => ctx.websocket.as_ref().err().cloned(),
        Transport::Auto | Transport::Udp | Transport::Tcp => None,
    }
}

/// Keeps the line registered until it is told to stop.
pub(super) async fn run(params: Arc<LineParams>, ctx: LineContext, control: Arc<Control>) {
    let line_id = params.line_id;
    let _report = FailureReport {
        ctx: ctx.clone(),
        line_id,
    };
    emit(&ctx, line_id, RegistrationState::Registering);
    ctx.lines.check_way_back(line_id);
    if let Some(reason) = unavailable(params.transport, &ctx) {
        emit(&ctx, line_id, RegistrationState::Failed { reason });
        return;
    }
    let mut cycle = Cycle::new(params, ctx, control);
    cycle.keep_registered().await;
    cycle.finish().await;
}

struct Cycle {
    /// As the user has them.
    settings: Arc<LineParams>,
    /// The same with the way to the server that is in use.
    params: Arc<LineParams>,
    search: Search,
    /// Where the search has found the server.
    place: Option<Place>,
    ctx: LineContext,
    control: Arc<Control>,
    registration: Registration,
    /// The address of the server; its connection is open, if we open it ourselves.
    proxy: Option<SocketAddr>,
    use_backup: bool,
    path: Path,
    flow: Option<SipConnection>,
    seen: SeenAddress,
    /// The server was out of reach or refused the line, or the way to it changed, since the line was
    /// last registered.
    lost: bool,
    retry_delay: Duration,
}

impl Cycle {
    fn new(params: Arc<LineParams>, ctx: LineContext, control: Arc<Control>) -> Self {
        let credential = Credential {
            username: params.username.clone(),
            password: params.password.to_string(),
            realm: None,
            auth_username: params.auth_username.clone(),
        };
        let mut registration = Registration::new(ctx.endpoint.clone(), Some(credential));
        // WORKAROUND(rsipstack 0.8.13): it writes `Supported: path, outbound`. Delete when the
        // list can be set, or RFC 5626 is built. The inspector adds the session timers.
        registration
            .extra_headers
            .push(Header::Supported(RELIABLE_TAG.into()));
        Self {
            seen: SeenAddress::new(params.line_id, ctx.lines.clone()),
            path: Path::new(ctx.lines.network().clone()),
            settings: Arc::clone(&params),
            params,
            search: Search::default(),
            place: None,
            ctx,
            control,
            registration,
            proxy: None,
            use_backup: false,
            flow: None,
            lost: false,
            retry_delay: REGISTER_RETRY_BASE,
        }
    }

    fn emit(&self, state: RegistrationState) {
        emit(&self.ctx, self.params.line_id, state);
    }

    /// Registers again and again until the line is told to stop.
    async fn keep_registered(&mut self) {
        let control = Arc::clone(&self.control);
        loop {
            if let Err(reason) = self.prepare().await {
                let pause = self.unreachable(reason);
                if self.back_off(pause).await {
                    return;
                }
                continue;
            }
            let mut registered_at = None;
            let wait = match self.register().await {
                Ok(resp) if resp.status_code == StatusCode::OK => {
                    registered_at = Some(Instant::now());
                    self.accepted()
                }
                // `rsipstack` makes up this answer when none came.
                Ok(resp) if resp.status_code == StatusCode::RequestTimeout => {
                    self.try_next("the server does not answer".into())
                }
                // RFC 3263 section 4.3: this one cannot serve us, another one may.
                Ok(resp) if resp.status_code == StatusCode::ServiceUnavailable => {
                    self.try_next(format!("registrar answered {}", phrase(&resp.status_code)))
                }
                Ok(resp) => {
                    self.lost = true;
                    let reason = format!("registrar answered {}", phrase(&resp.status_code));
                    self.emit(RegistrationState::Failed { reason });
                    self.next_delay()
                }
                Err(err) => self.try_next(err),
            };

            let in_doubt = server_check::in_doubt(
                &self.ctx,
                &self.params,
                (self.flow.as_ref(), self.proxy),
                &self.seen,
            );
            let mut pause = Duration::ZERO;
            tokio::select! {
                () = control.stop.cancelled() => return,
                () = tokio::time::sleep(wait) => continue,
                seen = in_doubt, if registered_at.is_some() => {
                    seen.into_iter().for_each(|seen| self.seen.claim(seen));
                    continue;
                }
                () = reconnect_due(&control.reconnect, &mut self.path, self.ctx.watch_network) => {}
                () = connection_closed(self.flow.as_ref()), if registered_at.is_some() => {
                    tracing::warn!(line_id = %self.params.line_id, "the connection to the PBX was closed; registering again");
                    pause = registered_at.map_or(pause, |at| RECONNECT_GAP.saturating_sub(at.elapsed()));
                }
            }
            self.start_over();
            tokio::select! {
                () = control.stop.cancelled() => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Sends one REGISTER. Over TCP and TLS only on a connection that the line knows: `rsipstack`
    /// would open one by itself, and the line would never learn that it was closed.
    async fn register(&mut self) -> Result<Response, String> {
        let chosen = tokio::time::timeout(CONNECT_WAIT, self.choose_way()).await;
        if let Err(reason) = chosen.unwrap_or_else(|_| Err("the server does not answer".into())) {
            self.flow = None;
            if self.params.transport != Transport::Udp {
                return Err(reason);
            }
        }
        let server = self.params.server.clone();
        let expires = Some(self.params.expires_secs);
        let answer = self.registration.register(server, expires).await;
        answer.map_err(|err| err.to_string())
    }

    /// Finds the server and opens what a REGISTER needs; the error says why it cannot be sent.
    async fn prepare(&mut self) -> Result<(), String> {
        while self.proxy.is_none() {
            let network = self.ctx.lines.network();
            let backup = self.settings.backup.as_ref().filter(|_| self.use_backup);
            let server = backup.unwrap_or(&self.settings.hop);
            let Some((place, address)) = self.search.next(network, &self.settings, server).await
            else {
                return Err(self.search.failure());
            };
            let dialing = open_connection(&self.ctx, &self.settings, &place, address);
            let patience = self.search.patience(&place, CONNECT_WAIT);
            let dialed = tokio::time::timeout(patience, dialing).await;
            match dialed.unwrap_or_else(|_| Err("the server does not answer".into())) {
                Ok(()) => self.go_to(&place, address),
                Err(err) => self.search.failed(place.transport, err),
            }
        }
        Ok(())
    }

    /// The next REGISTER goes to `address`, and with it all that the line sends.
    fn go_to(&mut self, place: &Place, address: SocketAddr) {
        if place.transport != self.params.transport {
            // What the server saw over the other transport says nothing about this one.
            self.registration.public_address = None;
            self.seen.forget();
        }
        self.params = Arc::new(self.settings.at(place));
        self.place = Some(place.clone());
        self.proxy = Some(address);
        self.registration.outbound_proxy = self.proxy;
    }

    /// Picks the connection to the server and the address the line is reached at through it.
    async fn choose_way(&mut self) -> Result<(), String> {
        if let Some(server) = self.proxy {
            self.ctx.lines.use_server(self.params.line_id, server);
            self.path.follow(server);
            if self.lost {
                self.path.look_again();
            }
        }
        self.search.trust_all(&self.ctx, &self.params).await;
        let found = flow_to_server(&self.ctx, &self.params, self.proxy).await?;
        let Way {
            connection,
            own_host,
            ..
        } = found;
        self.flow = Some(connection);
        let host = self
            .registration
            .discovered_public_address()
            .unwrap_or(own_host);
        self.registration.contact = Some(typed::Contact {
            display_name: None,
            uri: Uri {
                scheme: Some(Scheme::Sip),
                auth: Some(Auth {
                    user: self.ctx.lines.contact_user(self.params.line_id),
                    password: None,
                }),
                host_with_port: host,
                params: contact_transport_params(self.params.transport),
                headers: vec![],
            },
            params: vec![],
        });
        Ok(())
    }

    /// The registrar took the REGISTER; returns when it has to be refreshed.
    fn accepted(&mut self) -> Duration {
        let line_id = self.params.line_id;
        if let Some(seen) = self.registration.discovered_public_address() {
            tracing::debug!(%line_id, %seen, "the server sees the line");
            // Calls and subscriptions have to tell the server, as after a change of the network.
            self.lost |= self.seen.learn(seen);
        }
        self.settle();
        self.emit(RegistrationState::Registered);
        let moved = std::mem::take(&mut self.lost);
        if moved {
            // Before the news: the subscriptions that hear it are the proof of the new way.
            self.ctx.lines.check_way_back(line_id);
        }
        let news = Registered {
            params: Arc::clone(&self.params),
            stop: self.control.stop.clone(),
            moved,
        };
        if self.ctx.news.send(news).is_err() {
            tracing::debug!(%line_id, "the engine is gone");
        }
        self.retry_delay = REGISTER_RETRY_BASE;
        let contact = self.registration.contact.as_ref();
        if (self.seen).needs_correction(contact.map(|contact| &contact.uri.host_with_port)) {
            return RECONNECT_GAP;
        }
        let granted = self.registration.expires().max(1);
        (Duration::from_secs(u64::from(granted)) * REGISTER_REFRESH_NUMERATOR
            / REGISTER_REFRESH_DENOMINATOR)
            .max(Duration::from_secs(1))
    }

    /// The registrar has answered at this place: all that the line sends goes there now.
    fn settle(&mut self) {
        let is_back = !self.control.registered.swap(true, Ordering::SeqCst);
        let Some(place) = &self.place else {
            return;
        };
        self.search.found(place);
        let changed = self.ctx.lines.found(&self.settings, place, &self.params);
        // What was already asked for before the server was found has to follow.
        self.lost |= changed;
        if (changed || is_back) && self.settings.transport == Transport::Auto {
            let (line_id, transport) = (self.params.line_id, place.transport);
            tell(
                &self.ctx.events,
                SipEvent::TransportFound { line_id, transport },
            );
        }
    }

    /// There is no answer from this address; returns when to try again, at the next one at once
    /// (RFC 3263 section 4.3).
    fn try_next(&mut self, why: String) -> Duration {
        self.search.failed(self.params.transport, why);
        self.lost = true;
        self.proxy = None;
        self.retire_flow();
        if !self.search.has_more() {
            return self.unreachable(self.search.failure());
        }
        if self.control.registered.swap(false, Ordering::SeqCst) {
            self.emit(RegistrationState::Registering);
        }
        Duration::ZERO
    }

    /// The server is out of reach everywhere; returns when to look for it again, or for the other one
    /// if there is one.
    fn unreachable(&mut self, reason: String) -> Duration {
        self.control.registered.store(false, Ordering::SeqCst);
        self.lost = true;
        // The name may stand for another address by now.
        self.proxy = None;
        self.search.start_over();
        self.retire_flow();
        self.emit(RegistrationState::Failed { reason });
        if self.settings.backup.is_some() {
            self.use_backup = !self.use_backup;
            tracing::info!(
                line_id = %self.params.line_id,
                use_backup = self.use_backup,
                "switching registrar target after failure"
            );
        }
        self.next_delay().min(UNREACHABLE_RETRY_MAX)
    }

    /// The pause before the next try, longer each time.
    fn next_delay(&mut self) -> Duration {
        let delay = self.retry_delay;
        self.retry_delay = (delay * 2).min(REGISTER_RETRY_MAX);
        delay
    }

    /// Waits before the next try. A network change ends the wait. Returns whether the line has to
    /// stop.
    async fn back_off(&mut self, delay: Duration) -> bool {
        let control = Arc::clone(&self.control);
        tokio::select! {
            () = control.stop.cancelled() => return true,
            () = reconnect_due(&control.reconnect, &mut self.path, self.ctx.watch_network) => {
                self.retry_delay = REGISTER_RETRY_BASE;
                self.emit(RegistrationState::Registering);
            }
            () = tokio::time::sleep(delay) => {}
        }
        false
    }

    /// Closes the line's TCP or TLS connection, so the next request opens a new one and calls stop
    /// using the old one. The shared UDP socket stays: it works from any address. What a UDP line sends
    /// over TCP (a list, a long INVITE) needs a new connection too.
    fn retire_flow(&mut self) {
        let ctx = &self.ctx;
        let flow = self.flow.take().filter(is_stream);
        let server = ctx.lines.registrar(self.params.line_id);
        let beside = server
            .filter(|_| self.params.transport == Transport::Udp)
            .map(|server| SipAddr::new(rsipstack::sip::Transport::Tcp, server.into()))
            .and_then(|server| ctx.our_address.connection_to(&server));
        for connection in flow.into_iter().chain(beside) {
            close(&ctx.endpoint.transport_layer, connection);
        }
    }

    /// The old way to the server is gone: the next REGISTER looks for a new one.
    fn start_over(&mut self) {
        self.lost = true;
        // The name may stand for another address by now.
        self.proxy = None;
        self.search.start_over();
        self.retire_flow();
        // Learned on the old way; the answer to the next REGISTER tells the new one.
        self.registration.public_address = None;
        self.seen.forget();
        self.retry_delay = REGISTER_RETRY_BASE;
        self.emit(RegistrationState::Registering);
    }

    /// Whether a last REGISTER goes to the server of the line. Without an address, or without the
    /// connection that we open ourselves, `rsipstack` would look for a way of its own.
    fn has_a_way(&self) -> bool {
        let found = self.registration.outbound_proxy.is_some();
        found && (self.flow.is_some() || !self.params.transport.is_encrypted())
    }

    /// Removes the registration when asked to.
    async fn finish(mut self) {
        let line_id = self.params.line_id;
        if !self.control.unregister.load(Ordering::SeqCst) {
            return;
        }
        if self.has_a_way() {
            let server = self.params.server.clone();
            let farewell = self.registration.register(server, Some(0));
            match tokio::time::timeout(self.ctx.unregister_timeout, farewell).await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::warn!(%line_id, %err, "unregister failed"),
                Err(_) => tracing::warn!(%line_id, "unregister timed out"),
            }
        }
        if self.control.replaced.load(Ordering::SeqCst) {
            // The line goes on with other settings, and calls may still run on the old ones.
            return;
        }
        self.seen.forget();
        self.ctx.lines.distrust(line_id);
        self.emit(RegistrationState::Unregistered);
    }
}
