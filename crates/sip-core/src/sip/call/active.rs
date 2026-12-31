//! A running call: one loop that serves the far end, the user and the clocks until the call ends.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rsipstack::dialog::dialog::{DialogState, DialogStateReceiver};
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{StatusCode, Uri};
use rsipstack::transaction::key::TransactionRole;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use super::finish::{Finish, Step, say_goodbye};
use super::helpers::{caller_of, end_from_reason, lock, reply_handle};
use super::late_offer::{AwaitedAck, acknowledged};
use super::media::{Leg, Media};
use super::relocation::Retry;
use super::requests::answer_aside;
use super::roster::Wanted;
use super::session_timer::SessionTimer;
use super::statistics::StatisticsClock;
use super::transfer::PendingTransfer;
use super::{CallHub, CallLeg, Control, MEDIA_CHECK_INTERVAL};
use crate::error::SipResult;
use crate::line::Codec;
use crate::media::audio::device::AudioStreams;
use crate::media::sdp::{AudioSdp, Direction, Origin};
use crate::media::security::protection::Protection;
use crate::media::session::MediaSession;
use crate::sip::line::params::LineParams;
use crate::sip::transport::our_address::MovedCall;
use crate::{CallEnd, CallEvent, MediaQuality};

/// What a call task listens to.
pub(super) struct Inbox {
    pub states: DialogStateReceiver,
    pub control: UnboundedReceiver<Control>,
    /// Commands that came while the call was busy with something else.
    pub backlog: VecDeque<Control>,
}

pub(super) struct RunningCall {
    pub hub: CallHub,
    pub dialog: InviteDialog,
    pub inbox: Inbox,
    pub params: Arc<LineParams>,
    /// What the far end answered or offered at the start.
    pub remote: AudioSdp,
    pub session: MediaSession,
    /// Dropping it closes the audio devices.
    devices: std::sync::mpsc::Sender<()>,
    pub codec: Codec,
    pub local: SocketAddr,
    pub contact: Option<Uri>,
    /// Puts `contact` into every request, once it is not the one the call began with.
    pub moved: Option<MovedCall>,
    pub protection: Protection,
    /// What the far end says it runs on.
    pub software: Option<String>,
    /// The far end takes INFO, as far as we know.
    pub takes_info: bool,
    pub answered_at: Instant,
    /// The shell has been told that the audio is encrypted.
    told_encrypted: bool,
    /// We made the first offer of the call, which decides our part in the ICE checks.
    pub we_offered: bool,
    /// Our last offer started ICE anew; the checks begin when it is answered.
    pub ice_offered: bool,
    /// The far end has switched the audio off (port 0).
    pub audio_off: bool,
    /// What we send in our own re-offers (hold, resume, session refresh).
    pub local_sdp: AudioSdp,
    pub origin: Origin,
    pub sdp_version: u64,
    /// The hold state the far end was last told.
    pub held: bool,
    pub timer: Option<SessionTimer>,
    /// When the next session refresh is due (or, if the far end refreshes, overdue).
    pub timer_due: Option<Instant>,
    /// Since when an INVITE of the far end keeps ours from going out.
    pub busy_since: Option<Instant>,
    /// When an offer that collided with one of the far end is sent again.
    pub offer_due: Option<Instant>,
    /// The ACK that will bring the answer to an offer we made in a 200.
    pub awaited_ack: Option<AwaitedAck>,
    /// Collisions in a row.
    pub collisions: u32,
    pub transfer: Option<PendingTransfer>,
    /// When the TURN server that has lost us is asked again.
    pub relay_retry: Option<Retry>,
    /// The number the call is with, as far as the shell knows.
    pub other_side: String,
    media_timeout: Duration,
    heard: u64,
    pub quiet_since: Instant,
    reported_quality: Option<MediaQuality>,
}

/// The number the call started with: who called us, or whom we dialed.
fn other_side_of(dialog: &InviteDialog) -> String {
    let request = dialog.initial_request();
    match dialog.role() {
        TransactionRole::Server => caller_of(&request).0,
        TransactionRole::Client => request
            .to_header()
            .ok()
            .and_then(|to| to.uri().ok())
            .and_then(|uri| uri.auth.map(|auth| auth.user))
            .unwrap_or_default(),
    }
}

/// Completes at `due`, or never without one.
pub(super) async fn at(due: Option<Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

impl CallHub {
    /// Runs an answered call to its end. Whatever goes wrong, the far end is told.
    pub(super) async fn run_call(
        &self,
        dialog: InviteDialog,
        remote: AudioSdp,
        leg: CallLeg,
        inbox: Inbox,
    ) -> CallEnd {
        match RunningCall::start(self, dialog.clone(), remote, leg, inbox) {
            Ok(call) => call.run().await,
            Err(err) => {
                tracing::warn!(%err, "an answered call could not start");
                say_goodbye(dialog, None).await;
                CallEnd::Failed(err.to_string())
            }
        }
    }
}

impl RunningCall {
    fn start(
        hub: &CallHub,
        dialog: InviteDialog,
        remote: AudioSdp,
        leg: CallLeg,
        inbox: Inbox,
    ) -> SipResult<Self> {
        let CallLeg {
            media,
            local,
            ours,
            we_offered,
            contact,
            params,
            origin,
            timer,
            protection,
            software,
            takes_info,
            auto_answer_beep,
        } = leg;
        let Media {
            session,
            devices,
            payload_type,
            codec,
            ..
        } = match media {
            Leg::Early(early) => early.join(&remote, &protection)?,
            Leg::Fresh { port, streams } => Media::start(
                streams,
                *port,
                (&ours, &remote),
                protection.clone(),
                we_offered,
            )?,
        };
        if auto_answer_beep {
            session.play_local_beep();
        }
        let mut local_sdp = AudioSdp {
            codecs: vec![(payload_type, codec)],
            dtmf: remote.dtmf().into_iter().collect(),
            direction: Direction::SendRecv,
            profile: remote.profile,
            rtcp_mux: remote.rtcp_mux,
            cryptos: Vec::new(),
            ice: ours.ice.clone().filter(|_| remote.ice.is_some()),
            ..ours
        };
        let fingerprint = local_sdp.dtls.map(|dtls| dtls.fingerprint);
        protection.describe(&mut local_sdp, fingerprint);
        Ok(Self {
            other_side: other_side_of(&dialog),
            media_timeout: Duration::from_secs(u64::from(
                hub.media_timeout_secs.load(Ordering::Relaxed),
            )),
            heard: session.packets_received(),
            hub: hub.clone(),
            dialog,
            inbox,
            params,
            remote,
            session,
            devices,
            codec,
            local,
            contact,
            moved: None,
            protection,
            software,
            takes_info,
            answered_at: Instant::now(),
            told_encrypted: false,
            we_offered,
            ice_offered: false,
            audio_off: false,
            local_sdp,
            origin,
            sdp_version: 1,
            held: false,
            timer,
            timer_due: timer.map(|t| Instant::now() + t.next_due()),
            busy_since: None,
            offer_due: None,
            awaited_ack: None,
            collisions: 0,
            transfer: None,
            relay_retry: None,
            quiet_since: Instant::now(),
            reported_quality: None,
        })
    }

    async fn run(mut self) -> CallEnd {
        let replaces = self.replaces_info();
        let wanted = {
            let mut roster = lock(&self.hub.roster);
            roster.established(self.hub.call_id, replaces);
            roster.wanted(self.hub.call_id)
        };
        // Muted while it was ringing: not one packet of the microphone may get out.
        self.set_sound(wanted);
        self.hub.emit(CallEvent::Answered);
        self.hub.emit(CallEvent::Codec(self.codec));
        self.tell_encrypted();
        let mut statistics = StatisticsClock::new(self.hub.statistics_interval.subscribe());
        let Err(finish) = self.serve(&mut statistics).await;
        if statistics.is_on() {
            self.report_statistics().await;
        }
        // The microphone and the recording stop first, however long the goodbye takes.
        let summary = self.session.stop().await;
        tracing::info!(?summary, "call media ended");
        drop(self.devices);
        finish.conclude(self.dialog, self.moved).await
    }

    async fn serve(&mut self, statistics: &mut StatisticsClock) -> Step<std::convert::Infallible> {
        let mut watchdog = tokio::time::interval(MEDIA_CHECK_INTERVAL);
        self.sync().await?;
        loop {
            if let Some(command) = self.inbox.backlog.pop_front() {
                self.on_control(command).await?;
                continue;
            }
            tokio::select! {
                () = at(self.timer_due) => self.on_session_timer().await?,
                () = at(self.offer_due) => self.offer().await?,
                ack = acknowledged(&mut self.awaited_ack) => self.on_late_answer(ack),
                _ = watchdog.tick() => {
                    self.check_media()?;
                    self.keep_relay().await?;
                }
                () = statistics.due() => self.report_statistics().await,
                // A PBX that never reports progress: the transfer is taken as done.
                () = at(self.transfer.as_ref().map(|transfer| transfer.deadline)) => {
                    return Err(Finish::ours(CallEnd::LocalHangup));
                }
                state = self.inbox.states.recv() => self.on_state(state).await?,
                command = self.inbox.control.recv() => match command {
                    Some(command) => self.on_control(command).await?,
                    None => return Err(Finish::ours(CallEnd::LocalHangup)),
                },
            }
        }
    }

    /// Waits for a request of ours while the call goes on: the far end is still served, a hangup
    /// is carried out at once and other commands wait for their turn.
    pub async fn wait<T>(&mut self, request: impl Future<Output = T>) -> Step<T> {
        tokio::pin!(request);
        loop {
            tokio::select! {
                // What answers the request comes before what follows from it, such as the report
                // on a transfer that has just been accepted.
                biased;
                result = &mut request => return Ok(result),
                state = self.inbox.states.recv() => self.on_state(state).await?,
                command = self.inbox.control.recv() => match command {
                    Some(Control::Hangup) | None => {
                        return Err(Finish::ours(CallEnd::LocalHangup));
                    }
                    Some(command) => self.inbox.backlog.push_back(command),
                },
            }
        }
    }

    /// Serves what the far end does inside the call.
    async fn on_state(&mut self, state: Option<DialogState>) -> Step {
        match state {
            Some(state @ DialogState::Terminated(..)) => {
                return Err(Finish::theirs(end_from_reason(&state)));
            }
            None => return Err(Finish::theirs(CallEnd::RemoteHangup)),
            Some(DialogState::Updated(_, request, handle)) => {
                self.on_reinvite(&request, handle).await;
            }
            Some(DialogState::Notify(_, request, handle)) if self.transfer.is_some() => {
                reply_handle(&handle, StatusCode::OK, Vec::new()).await;
                self.on_transfer_report(&request.body)?;
            }
            Some(state) => answer_aside(state, self.hub.has_session_timers()).await,
        }
        Ok(())
    }

    async fn on_control(&mut self, command: Control) -> Step {
        match command {
            Control::Hangup => return Err(Finish::ours(CallEnd::LocalHangup)),
            Control::Sync => self.sync().await?,
            Control::Dtmf(digit) => {
                if let Err(err) = self.send_digit(digit).await? {
                    tracing::warn!(%err, "cannot send DTMF");
                    self.hub.emit(CallEvent::Notice(err.to_string()));
                }
            }
            Control::Transfer(target) => self.transfer_to(&target).await?,
            Control::Park => {
                let target = self.params.park_target.clone();
                self.transfer_to(&target).await?;
            }
            Control::AttendedTransfer(target) => self.transfer_to_call(target).await?,
            Control::Record { sink, beep } => self.session.set_recording(sink, beep),
            Control::Relocate(line_id) if line_id == self.params.line_id => {
                self.relocate().await?;
            }
            Control::StopAudio => self.use_audio(AudioStreams::silent()),
            Control::StartAudio(choice) => {
                let audio = Arc::clone(&self.hub.audio);
                let (rate, frame) = (self.codec.sample_rate(), self.codec.samples_per_packet());
                let party = Arc::clone(&self.hub.party);
                let attach = async move { audio.attach(rate, frame, &choice, party).await };
                match self.wait(attach).await? {
                    Ok(streams) => self.use_audio(streams),
                    Err(err) => {
                        tracing::warn!(%err, "cannot switch audio devices");
                        let notice = format!("cannot switch audio devices: {err}");
                        self.hub.emit(CallEvent::Notice(notice));
                    }
                }
            }
            Control::Answer { .. } | Control::Relocate(_) => {}
        }
        Ok(())
    }

    /// Dropping the old guard detaches the call from the previous devices.
    fn use_audio(&mut self, streams: AudioStreams) {
        self.session.replace_audio(streams.mic, streams.speaker);
        self.devices = streams.stop;
    }

    /// Who hears whom. Only the hub can keep the microphone out of a conference, because the
    /// far end still has to hear the other participants; it is told before the session lets
    /// anything through.
    fn set_sound(&self, wanted: Option<Wanted>) {
        let silent = wanted.is_none_or(|wanted| wanted.silent);
        let conference = wanted.is_some_and(|wanted| wanted.conference);
        self.hub.party.set(silent, conference);
        self.session.set_muted(silent && !conference);
        self.session
            .set_deafened(wanted.is_some_and(|wanted| wanted.deafened));
        self.session
            .set_silenced(wanted.is_some_and(|wanted| wanted.silenced));
    }

    /// Makes the call do what the roster says: silence the microphone and tell the far end about
    /// hold. The two are separate, so resuming a muted call keeps it muted.
    async fn sync(&mut self) -> Step {
        let Some(wanted) = lock(&self.hub.roster).wanted(self.hub.call_id) else {
            return Ok(());
        };
        self.set_sound(Some(wanted));
        if wanted.held == self.held {
            return Ok(());
        }
        self.held = wanted.held;
        self.offer().await
    }

    /// One side has refreshed the session: this is its timer from now on.
    pub fn follow_refresh(&mut self, timer: Option<SessionTimer>) {
        self.timer = timer;
        self.timer_due = timer.map(|t| Instant::now() + t.next_due());
    }

    async fn on_session_timer(&mut self) -> Step {
        let Some(timer) = self.timer else {
            return Ok(());
        };
        if !timer.we_refresh || !self.refresh_session(timer).await? {
            tracing::warn!("the session timer ran out; ending the call");
            let end = CallEnd::Failed(String::from("the session timer ran out"));
            return Err(Finish::ours(end));
        }
        Ok(())
    }

    /// Tells the shell, once, that the audio is encrypted. With DTLS that is a moment after the answer.
    fn tell_encrypted(&mut self) {
        if !self.told_encrypted
            && self.session.is_encrypted()
            && let Some(keys) = self.protection.key_exchange()
        {
            self.told_encrypted = true;
            self.hub.emit(CallEvent::Encrypted(keys));
        }
    }

    /// Reports the quality and ends a call whose far end is gone: it stopped sending audio
    /// without anybody having put the call on hold. No RFC asks for this; it catches a BYE that never
    /// came long before the session timer (RFC 4028) does.
    fn check_media(&mut self) -> Step {
        self.tell_encrypted();
        if let Some(why) = self.session.failure() {
            tracing::warn!(why, "the call cannot have audio");
            return Err(Finish::ours(CallEnd::Failed(why.to_owned())));
        }
        let quality = self.session.quality();
        if quality.received > 0 && self.reported_quality != Some(quality) {
            self.reported_quality = Some(quality);
            self.hub.emit(CallEvent::Quality(quality));
        }
        let heard = self.session.packets_received();
        if heard != self.heard || self.held || !self.session.is_sending() {
            self.heard = heard;
            self.quiet_since = Instant::now();
        } else if self.quiet_since.elapsed() >= self.media_timeout {
            tracing::warn!("no audio from the far end; ending the call");
            let end = CallEnd::Failed(String::from("the far end stopped responding"));
            return Err(Finish::ours(end));
        }
        Ok(())
    }
}
