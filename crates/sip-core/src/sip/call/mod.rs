//! The engine's calls: INVITE dialogs (RFC 3261 §13, §14, §15) and their media.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rsipstack::dialog::dialog_layer::DialogLayer;
use rsipstack::sip::Uri;
use rsipstack::transaction::endpoint::EndpointInnerRef;
use rustls::ClientConfig;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::watch;

use super::line::LineTable;
use super::line::params::{LineParams, contact_transport_params};
use super::message::capabilities::{SessionTimerSecs, is_on};
use super::network::nat64::ToIpv4;
use super::transport::our_address::OurAddress;
use crate::config::{
    EngineConfig, clamp_media_timeout_secs, clamp_session_timer_secs, clamp_statistics_interval,
};
use crate::contract::EventSender;
use crate::media::audio::hub::AudioHub;
use crate::{
    AudioChoice, CallEvent, DoNotDisturb, LineId, RecordingSink, Refusal, SipEvent, UserStatus,
};

mod active;
mod called_line;
mod carrier;
mod feature_code;
mod finish;
mod helpers;
mod identity;
mod in_dialog;
mod incoming;
mod late_offer;
mod media;
mod nat_servers;
mod offer;
mod outgoing;
mod port;
mod reason;
mod reliable;
mod relocation;
mod requests;
mod roster;
mod session_timer;
mod statistics;
mod transfer;
mod turn_away;

use crate::media::audio::party::Party;
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::protection::Protection;
use carrier::WithoutTcp;
use helpers::lock;
use media::Leg;
use nat_servers::NatServers;
use reliable::Unconfirmed;
pub(super) use roster::{Activity, LineActivity};
use roster::{Place, Roster};
use session_timer::SessionTimer;

/// The length of the tone that a DTMF INFO asks for.
pub(super) const INFO_DTMF_DURATION_MS: u32 = 250;

/// What the user can do to a call. The [`Roster`] carries it out.
#[derive(Debug)]
pub(super) enum Action {
    /// Answer the ringing call.
    Answer(AudioChoice),
    /// End the call: decline, cancel or BYE, whichever its phase calls for.
    HangUp,
    /// Put the call on hold, or make it the current one.
    Hold(bool),
    Mute(bool),
    /// Join the calls on hold with this one into one conference.
    Conference,
    /// Let nobody hear this participant of the conference, or everybody again.
    Silence(bool),
    /// Let this participant of the conference hear nobody, or everybody again.
    Deafen(bool),
    /// End the call and all the others in its conference.
    HangUpConference,
    /// Record into the sink, or stop recording (`None`).
    Record {
        sink: Option<RecordingSink>,
        beep: bool,
    },
    /// Something only the call itself deals with.
    Tell(Control),
}

/// What a call task is told.
#[derive(Debug)]
pub(super) enum Control {
    Answer {
        audio: AudioChoice,
        beep: bool,
    },
    Hangup,
    /// Hold or mute changed: do what the roster says now.
    Sync,
    /// Open the audio devices (or switch to other ones) for the running call.
    StartAudio(AudioChoice),
    /// Close the audio devices; the call goes on silent.
    StopAudio,
    Dtmf(char),
    /// Transfer the call to this number or `user@host`.
    Transfer(String),
    /// Attended transfer (RFC 3891): REFER with `Replaces` referencing `target_call_id`.
    AttendedTransfer(u64),
    Record {
        sink: Option<RecordingSink>,
        beep: bool,
    },
    /// Transfer the call to the line's parking extension.
    Park,
    /// This line reached its server again, maybe from another address: tell the far end if our
    /// address in the call has changed.
    Relocate(LineId),
}

/// Dialog identifiers needed to build an RFC 3891 `Replaces` header parameter.
#[derive(Debug, Clone)]
pub(super) struct ReplacesInfo {
    pub target_uri: String,
    pub call_id: String,
    pub local_tag: String,
    pub remote_tag: String,
    /// The host of the server the call runs through.
    pub server: String,
}

/// What one call runs on: our media, the address we advertise for it, and the line.
pub(super) struct CallLeg {
    media: Leg,
    /// Our address on this device.
    local: SocketAddr,
    /// The SDP we have sent.
    ours: AudioSdp,
    /// We made the offer.
    we_offered: bool,
    /// Where the far end sends its requests inside the call; `None` leaves it to the SIP stack.
    contact: Option<Uri>,
    params: Arc<LineParams>,
    /// The id of our SDP session, the same in every offer and answer of the call.
    origin: Origin,
    /// The session timer negotiated for the call, if any.
    timer: Option<SessionTimer>,
    protection: Protection,
    /// What the far end says it runs on.
    software: Option<String>,
    /// The far end says that it takes INFO.
    takes_info: bool,
    /// True when the call was answered automatically (plays a local alert beep).
    pub(super) auto_answer_beep: bool,
}

/// Everything call tasks share; cheap to clone.
#[derive(Clone)]
pub(super) struct CallHub {
    pub(super) endpoint: EndpointInnerRef,
    pub(super) dialogs: Arc<DialogLayer>,
    pub(super) events: EventSender,
    pub(super) lines: LineTable,
    pub(super) our_address: Arc<OurAddress>,
    pub(super) roster: Arc<Mutex<Roster>>,
    /// Source of call ids, shared with `SipClient` so `dial` can return the id at once.
    counter: Arc<AtomicU64>,
    pub(in crate::sip) audio: Arc<AudioHub>,
    /// Whether the hub opens the audio devices itself when a call starts (see `EngineConfig`).
    pub(super) manage_audio: bool,
    /// Seconds a running call may hear nothing before it is ended; read when a call starts.
    pub(super) media_timeout_secs: Arc<AtomicU32>,
    /// Session timer interval (RFC 4028) that new calls ask for or accept; 0 is off.
    pub(super) session_timer_secs: SessionTimerSecs,
    /// Answers to INVITEs that wait for a PRACK.
    unconfirmed: Unconfirmed,
    without_tcp: WithoutTcp,
    /// The STUN and TURN servers of the lines.
    nat: Arc<NatServers>,
    /// How often running calls report detailed statistics; `None` is not at all.
    statistics_interval: Arc<watch::Sender<Option<std::time::Duration>>>,
    /// The call this clone works for.
    call_id: u64,
    /// How that call reaches IPv4 addresses, as of its last look at the way to the server.
    to_ipv4: Arc<Mutex<ToIpv4>>,
    /// How that call takes part in the shared sound.
    party: Arc<Party>,
}

/// How long the ACK to our 200 may take at most: 64 × T1, for which the 200 is repeated (RFC 3261
/// section 13.3.1.4). A shorter `EngineConfig::request_timeout` ends the wait sooner.
pub(super) const ACK_WAIT: std::time::Duration = std::time::Duration::from_secs(32);
/// How long a finished incoming call's INVITE transaction may still repeat its answer, and then the
/// BYE of a call that was never confirmed.
pub(super) const TRANSACTION_DRAIN: std::time::Duration = ACK_WAIT.saturating_mul(2);
/// How long a call that ended waits for the answer to its BYE; the BYE itself is not cut short.
pub(super) const BYE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How long the PBX may take to report a transfer (NOTIFY sipfrag) before it is taken as done.
pub(super) const TRANSFER_REPORT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How often a running call is checked for silence from the far end.
pub(super) const MEDIA_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
/// How often shutdown checks whether every call has ended.
const END_POLL: std::time::Duration = std::time::Duration::from_millis(20);

impl CallHub {
    pub fn new(
        endpoint: EndpointInnerRef,
        events: EventSender,
        lines: LineTable,
        our_address: Arc<OurAddress>,
        (counter, session_timer_secs): (Arc<AtomicU64>, SessionTimerSecs),
        turn_tls: Result<Arc<ClientConfig>, String>,
        config: &EngineConfig,
    ) -> Self {
        Self {
            dialogs: Arc::new(DialogLayer::new(endpoint.clone())),
            endpoint,
            roster: Arc::new(Mutex::new(Roster::new(
                config.max_calls,
                config.max_conference_calls,
                events.clone(),
            ))),
            events: events.clone(),
            lines,
            our_address,
            counter,
            audio: Arc::new(AudioHub::new(config.audio, events.clone())),
            manage_audio: config.manage_audio,
            media_timeout_secs: Arc::new(AtomicU32::new(
                config
                    .media_timeout
                    .as_secs()
                    .try_into()
                    .unwrap_or(u32::MAX),
            )),
            session_timer_secs,
            unconfirmed: Unconfirmed::default(),
            without_tcp: WithoutTcp::default(),
            nat: Arc::new(NatServers::new(turn_tls)),
            statistics_interval: Arc::new(watch::Sender::new(None)),
            call_id: 0,
            to_ipv4: Arc::default(),
            party: Arc::default(),
        }
    }

    /// Whether calls use session timers at all.
    pub fn has_session_timers(&self) -> bool {
        is_on(&self.session_timer_secs)
    }

    /// The same hub for the work of one call.
    fn for_call(&self, call_id: u64) -> Self {
        Self {
            call_id,
            to_ipv4: Arc::default(),
            party: Arc::default(),
            ..self.clone()
        }
    }

    /// Builds a NAT-aware `Contact` URI using the line's learned public address and `;transport=`.
    pub(super) fn call_contact(
        &self,
        params: &LineParams,
        fallback_host: rsipstack::sip::HostWithPort,
    ) -> rsipstack::sip::Uri {
        let host = self.lines.public_address(params.line_id);
        rsipstack::sip::Uri {
            scheme: Some(rsipstack::sip::Scheme::Sip),
            auth: Some(rsipstack::sip::Auth {
                user: params.username.clone(),
                password: None,
            }),
            host_with_port: host.unwrap_or(fallback_host),
            params: contact_transport_params(params.transport),
            ..rsipstack::sip::Uri::default()
        }
    }

    /// The user has to know that the TURN server refuses us: nobody else can put that right.
    pub(super) fn tell_turn_refusal(&self, why: &str) {
        tracing::warn!(why, "the TURN server refuses us");
        self.emit(CallEvent::Notice(format!("TURN: {why}")));
    }

    pub(super) fn emit(&self, event: CallEvent) {
        let call_id = self.call_id;
        if self.events.send(SipEvent::Call { call_id, event }).is_err() {
            tracing::debug!("SIP event receiver is closed");
        }
    }

    /// Takes a place for a call we place. The current call, if any, goes on hold.
    pub(super) fn claim_outgoing(&self) -> Option<(Place, UnboundedReceiver<Control>)> {
        let (tx, rx) = unbounded_channel();
        let claimed = lock(&self.roster).claim_outgoing(self.call_id, tx);
        claimed.then(|| (self.place_in_roster(), rx))
    }

    /// Takes a place for a call that arrived, or tells why there is none.
    pub(super) fn claim_incoming(
        &self,
        line_id: LineId,
        caller: &str,
    ) -> Result<(Place, UnboundedReceiver<Control>), Refusal> {
        let (tx, rx) = unbounded_channel();
        lock(&self.roster).claim_incoming(self.call_id, (line_id, caller), tx)?;
        Ok((self.place_in_roster(), rx))
    }

    fn place_in_roster(&self) -> Place {
        Place::new(Arc::clone(&self.roster), self.events.clone(), self.call_id)
    }

    /// Turns call waiting on or off for calls that arrive from now on.
    pub fn set_call_waiting(&self, enabled: bool) {
        lock(&self.roster).set_call_waiting(enabled);
    }

    /// Which of the calls that arrive from now on are refused.
    pub fn set_do_not_disturb(&self, dnd: DoNotDisturb) {
        lock(&self.roster).set_do_not_disturb(dnd);
    }

    pub fn set_user_status(&self, status: Option<UserStatus>) {
        lock(&self.roster).set_user_status(status);
    }

    /// What others may know of us, and every change of it.
    pub fn activity(&self) -> watch::Receiver<Activity> {
        lock(&self.roster).activity()
    }

    /// Enables or disables automatic answering for a sole incoming call.
    pub fn set_auto_answer(&self, audio: Option<AudioChoice>) {
        lock(&self.roster).set_auto_answer(audio);
    }

    /// Sets the silence limit and the session timer for calls that start from now on.
    pub fn set_timers(&self, media_timeout_secs: u32, session_timer_secs: u32) {
        self.media_timeout_secs.store(
            clamp_media_timeout_secs(media_timeout_secs),
            Ordering::Relaxed,
        );
        self.session_timer_secs.store(
            clamp_session_timer_secs(session_timer_secs),
            Ordering::Relaxed,
        );
    }

    /// Sets how often running calls report detailed statistics, also those already running.
    pub fn set_statistics(&self, every: Option<std::time::Duration>) {
        self.statistics_interval
            .send_replace(every.map(clamp_statistics_interval));
    }

    /// Ends every call and waits, up to `limit`, until they have said goodbye.
    pub async fn end_all(&self, limit: std::time::Duration) {
        lock(&self.roster).end_all();
        let ended = async {
            while !lock(&self.roster).is_idle() {
                tokio::time::sleep(END_POLL).await;
            }
        };
        if tokio::time::timeout(limit, ended).await.is_err() {
            tracing::warn!("a call did not end before shutdown");
        }
    }

    /// The line is back on its server; its calls check whether they have moved.
    pub fn relocate(&self, line_id: LineId) {
        // Servers that were silent in the old network may answer in this one.
        self.nat.forget_silence();
        lock(&self.roster).relocate(line_id);
    }

    /// Carries out a user action on `call_id`.
    pub fn act(&self, call_id: u64, action: Action) {
        lock(&self.roster).apply(call_id, action);
    }
}
