//! Incoming INVITE handling, call-waiting screening, and answering.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rsipstack::dialog::dialog::{DialogState, TerminatedReason};
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::{Header, Request, StatusCode, Uri};
use rsipstack::transaction::transaction::Transaction;

use super::active::Inbox;
use super::called_line::{CalledLine, came_directly};
use super::helpers::{
    allows, caller_of, credential, diverted_from, end_from_reason, headers_of, random_up_to,
    refuse, reply, reply_handle, session_id, sip_err, software_of,
};
use super::lock;
use super::media::Leg;
use super::port::Needs;
use super::reason::answered_elsewhere;
use super::reliable::{self, Reliable, Unconfirmed};
use super::requests::answer_aside;
use super::roster::Ends;
use super::session_timer::{self, SessionTimer, Verdict};
use super::{CallHub, CallLeg, Control, TRANSACTION_DRAIN};
use crate::error::{SipError, SipResult};
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::protection::{self, Protection};
use crate::sip::line::params::LineParams;
use crate::sip::message::{Reply, SDP_CONTENT_TYPE, refusal, sdp_of};
use crate::sip::transport::our_address::own_host;
use crate::sip::transport::peer_ip_of;
use crate::{AudioChoice, CallEnd, CallEvent, LineId};

/// An UPDATE that came too early may be tried again after a random time, up to this many seconds
/// (RFC 3311 section 5.2).
const BUSY_RETRY_SECS: u32 = 10;

/// The caller's offer cut down to what the line allows, its preferred codec first, and what
/// protects the call.
type Agreed = (AudioSdp, Protection);

/// The session timer with the headers that confirm it, and the offer (see `acceptable`).
type Wishes = (Option<ConfirmedTimer>, Option<Agreed>);
type ConfirmedTimer = (Vec<Header>, SessionTimer);

/// The session timers while the phone rings.
struct EarlyTimer<'a> {
    /// The interval we want; zero when our timers are off.
    secs: u32,
    /// What the INVITE has asked for.
    agreed: &'a mut Option<ConfirmedTimer>,
}

/// What it takes to accept a ringing call.
pub(super) struct Accepting<'a> {
    pub dialog: &'a InviteDialog,
    pub params: &'a LineParams,
    /// The headers of the 200.
    pub headers: Vec<Header>,
    pub audio: &'a AudioChoice,
}

/// What both sides have agreed on by the time the call can start.
pub(super) struct Settled {
    pub remote: AudioSdp,
    pub protection: Protection,
    pub media: Leg,
    pub local: SocketAddr,
    /// The SDP we have sent.
    pub ours: AudioSdp,
    /// We made the offer.
    pub we_offered: bool,
    pub origin: Origin,
}

/// How the ringing came out.
enum Rang {
    Answered { audio: AudioChoice, beep: bool },
    Ended(CallEnd),
}

/// Reads the offer of an INVITE; `None` when it has none and wants ours (see `late_offer`). An error
/// becomes a 488 (RFC 3261 section 13.3.1.3).
fn acceptable(body: &[u8], params: &LineParams) -> SipResult<Option<Agreed>> {
    if params.codecs.is_empty() {
        return Err(SipError::Sip("the line has no audio codec enabled".into()));
    }
    if body.is_empty() {
        return Ok(None);
    }
    let mut offer = AudioSdp::parse(&String::from_utf8_lossy(body))?;
    if offer.is_off() {
        return Err(SipError::Sip("the caller wants no audio".into()));
    }
    offer.codecs.retain(|(_, c)| params.codecs.contains(c));
    if offer.codecs.is_empty() {
        return Err(SipError::Sip("no common audio codec".into()));
    }
    // The line's order decides, not the caller's (RFC 3264 section 6.1 allows it).
    offer
        .codecs
        .sort_by_key(|(_, c)| params.codecs.iter().position(|ours| ours == c));
    let protection = protection::answer(&offer, params.srtp)?;
    Ok(Some((offer, protection)))
}

/// Waits until the ringing call is answered or over.
async fn ring(
    dialog: &InviteDialog,
    inbox: &mut Inbox,
    ringing: &mut Option<Reliable>,
    mut timer: EarlyTimer<'_>,
) -> SipResult<Rang> {
    loop {
        tokio::select! {
            err = given_up(ringing, dialog) => {
                dialog.reject(Some(StatusCode::ServerTimeOut), None).map_err(sip_err)?;
                return Ok(Rang::Ended(CallEnd::Failed(err.to_string())));
            }
            Some(command) = inbox.control.recv() => match command {
                Control::Answer { audio, beep } => return Ok(Rang::Answered { audio, beep }),
                // 486: we do not want the call, another phone of the user may still take it (RFC 3261
                // section 13.3.1.3).
                Control::Hangup => {
                    dialog.reject(Some(StatusCode::BusyHere), None).map_err(sip_err)?;
                    return Ok(Rang::Ended(CallEnd::LocalHangup));
                }
                moved @ Control::Relocate(_) => inbox.backlog.push_back(moved),
                _ => {}
            },
            Some(state) = inbox.states.recv() => {
                if let DialogState::Terminated(_, reason) = &state {
                    // CANCEL: the caller hung up, or somebody else answered, before we did. The
                    // `Reason` header tells which (RFC 3326).
                    let cancel = dialog.remote_termination_request();
                    return Ok(Rang::Ended(match (reason, cancel) {
                        (TerminatedReason::UacCancel, Some((cancel, _)))
                            if answered_elsewhere(&cancel) =>
                        {
                            CallEnd::AnsweredElsewhere
                        }
                        (TerminatedReason::UacCancel, _) => CallEnd::Missed,
                        _ => end_from_reason(&state),
                    }));
                }
                serve_early(state, &mut timer).await;
            }
        }
    }
}

/// Tells the caller that the phone rings (RFC 3261 section 13.3.1.1). Returns the
/// 180 that has to be repeated, if it has.
fn tell_ringing(
    dialog: &InviteDialog,
    invite: &Request,
    has_offer: bool,
    unconfirmed: &Unconfirmed,
) -> Option<Reliable> {
    let is_reliable = reliable::is_required(invite);
    let sent = if !is_reliable {
        dialog.ringing(None, None).map(|()| None).map_err(sip_err)
    } else if has_offer {
        Reliable::ring(dialog, invite, unconfirmed).map(Some)
    } else {
        // A reliable 180 would have to carry our offer, before there is any media (RFC 3262
        // section 5): the caller hears no ringing, but the call works.
        tracing::debug!("no 180: the caller wants it reliable but made no offer");
        Ok(None)
    };
    sent.unwrap_or_else(|err| {
        tracing::warn!(%err, "cannot send 180 Ringing");
        None
    })
}

/// Completes when a caller that never confirms the 180 has to be given up (RFC 3262 section 3).
async fn given_up(ringing: &mut Option<Reliable>, dialog: &InviteDialog) -> SipError {
    match ringing {
        Some(ringing) => ringing.repeat(dialog).await,
        None => std::future::pending().await,
    }
}

/// Answers what the caller asks while the phone still rings.
async fn serve_early(state: DialogState, timer: &mut EarlyTimer<'_>) {
    let DialogState::Updated(_, request, handle) = state else {
        answer_aside(state, timer.secs > 0).await;
        return;
    };
    // The offer of the INVITE has no answer yet, so there cannot be another (RFC 3311 section 5.2).
    if !sdp_of(&request).is_empty() {
        let secs = random_up_to(BUSY_RETRY_SECS);
        let later = vec![Header::RetryAfter(secs.to_string().into())];
        reply_handle(&handle, StatusCode::ServerInternalError, later).await;
        return;
    }
    let (status, headers) = timer.refreshed_by(&request);
    reply_handle(&handle, status, headers).await;
}

impl EarlyTimer<'_> {
    /// The answer to an UPDATE that refreshes the session before the call is up. The 200 to the
    /// INVITE settles the interval; a longer `Min-SE` counts from now on (RFC 4028 section 7.4).
    fn refreshed_by(&mut self, update: &Request) -> Reply {
        match session_timer::answer(&headers_of(&update.headers), self.secs, None) {
            Verdict::NoTimer => (StatusCode::OK, Vec::new()),
            Verdict::TooShort(why) => (StatusCode::SessionIntervalTooSmall, why),
            Verdict::Agreed(headers, timer) => {
                if let Some((_, agreed)) = self.agreed {
                    agreed.min_se = agreed.min_se.max(timer.min_se);
                }
                (StatusCode::OK, headers)
            }
        }
    }
}

/// The two ends of an incoming call.
fn ends_of(params: &LineParams, invite: &Request) -> Ends {
    Ends {
        line_id: params.line_id,
        own: params.username.clone(),
        far: caller_of(invite).0,
        server: params.server.host_with_port.host.to_string(),
        outgoing: false,
    }
}

/// Tells who is calling, and through whom.
fn announcement(line_id: LineId, invite: &Request) -> CallEvent {
    let (number, name) = caller_of(invite);
    CallEvent::Incoming {
        line_id,
        number,
        name,
        diverted_from: diverted_from(invite),
    }
}

impl CallHub {
    /// What the caller wants, or why this call is refused before anything rings.
    fn examine(&self, invite: &Request, params: &LineParams) -> Result<Wishes, Reply> {
        if let Some((status, headers)) = refusal(invite, self.has_session_timers()) {
            tracing::info!(%status, "incoming call refused");
            return Err((status, headers));
        }
        let secs = self.session_timer_secs.load(Ordering::Relaxed);
        let timer = match session_timer::answer(&headers_of(&invite.headers), secs, None) {
            Verdict::NoTimer => None,
            Verdict::Agreed(headers, timer) => Some((headers, timer)),
            Verdict::TooShort(headers) => {
                tracing::info!("incoming call refused: its session timer is too short");
                return Err((StatusCode::SessionIntervalTooSmall, headers));
            }
        };
        let offer = acceptable(sdp_of(invite), params).map_err(|err| {
            tracing::info!(%err, "incoming call refused");
            (StatusCode::NotAcceptableHere, Vec::new())
        })?;
        Ok((timer, offer))
    }

    pub(super) async fn incoming(&self, mut tx: Transaction) {
        let Some(CalledLine { id, params, proven }) = self.line_for(&tx) else {
            let peer_ip = peer_ip_of(&tx);
            if peer_ip.is_some_and(|ip| self.lines.is_trusted(ip)) {
                reply(&mut tx, StatusCode::NotFound).await;
            } else {
                // Silent drop: never confirm an open SIP port to untrusted scanners. No RFC asks for
                // this, it is our own protection.
                tracing::warn!(?peer_ip, "dropped incoming INVITE from untrusted source");
            }
            return;
        };
        let (timer, offer) = match self.examine(&tx.original, &params) {
            Ok(wishes) => wishes,
            Err((status, headers)) => {
                refuse(&mut tx, status, headers).await;
                return;
            }
        };
        let (mut place, control) = match self.claim_incoming(id, &caller_of(&tx.original).0) {
            Ok(claimed) => claimed,
            Err(why) => {
                self.turn_away(&params, why, &mut tx).await;
                return;
            }
        };
        let local_contact = tx.connection.as_ref().map(|connection| {
            let peer = connection.get_remote_addr();
            let peer = peer.unwrap_or(connection.get_addr());
            self.call_contact(&params, own_host(self.lines.network(), connection, peer))
        });
        let (state_tx, states) = self.dialogs.new_dialog_state_channel();
        let dialog = match self.dialogs.get_or_create_server_invite(
            &tx,
            state_tx,
            came_directly(&tx.original).then(|| credential(&params)),
            local_contact.clone(),
        ) {
            Ok(dialog) => dialog,
            Err(err) => {
                tracing::warn!(%err, "incoming INVITE refused");
                reply(&mut tx, StatusCode::ServerInternalError).await;
                return;
            }
        };
        let has_offer = offer.is_some();
        let mut ringing = tell_ringing(&dialog, &tx.original, has_offer, &self.unconfirmed);
        lock(&self.roster).set_ends(self.call_id, ends_of(&params, &tx.original));
        self.emit(announcement(id, &tx.original));
        if !proven {
            tracing::info!(line_id = %id, "the call does not name our Contact: it only rings");
            lock(&self.roster).only_ring(self.call_id);
        }
        place.announced();

        // The dialog processes the INVITE transaction until the call is answered or ends.
        let mut handler = dialog.clone();
        let handle = tokio::spawn(async move {
            if let Err(err) = handler.handle(&mut tx).await {
                tracing::debug!(%err, "incoming INVITE transaction ended");
            }
        });
        let end = match self
            .answer_incoming(
                &dialog,
                offer,
                (params, local_contact),
                timer,
                Inbox {
                    states,
                    control,
                    backlog: VecDeque::new(),
                },
                &mut ringing,
            )
            .await
        {
            Ok(end) => end,
            Err(err) => {
                if let Err(reject) = dialog.reject(Some(StatusCode::ServerInternalError), None) {
                    tracing::debug!(%reject, "reject after failure");
                }
                CallEnd::Failed(err.to_string())
            }
        };
        // The call is over, but let its INVITE transaction finish its last response (a 486 for a
        // declined call) before it is dropped.
        place.end(end);
        tokio::spawn(async move {
            let mut handle = handle;
            if tokio::time::timeout(TRANSACTION_DRAIN, &mut handle)
                .await
                .is_err()
            {
                handle.abort();
            }
        });
    }

    async fn answer_incoming(
        &self,
        dialog: &InviteDialog,
        offer: Option<Agreed>,
        (params, contact): (Arc<LineParams>, Option<Uri>),
        mut timer: Option<ConfirmedTimer>,
        mut inbox: Inbox,
        ringing: &mut Option<Reliable>,
    ) -> SipResult<CallEnd> {
        let early = EarlyTimer {
            secs: self.session_timer_secs.load(Ordering::Relaxed),
            agreed: &mut timer,
        };
        let rang = ring(dialog, &mut inbox, ringing, early);
        let (audio, auto_answer_beep) = match rang.await? {
            Rang::Answered { audio, beep } => (audio, beep),
            Rang::Ended(end) => return Ok(end),
        };
        let mut headers = vec![Header::ContentType(SDP_CONTENT_TYPE.into())];
        let timer = timer.map(|(timer_headers, timer)| {
            headers.extend(timer_headers);
            timer
        });
        let accepting = Accepting {
            dialog,
            params: &params,
            headers,
            audio: &audio,
        };
        let settled = match offer {
            Some(agreed) => self.accept_with_answer(accepting, agreed).await?,
            None => match self.accept_with_offer(accepting, &mut inbox).await? {
                Ok(settled) => settled,
                Err(end) => return Ok(end),
            },
        };
        let leg = CallLeg {
            media: settled.media,
            local: settled.local,
            ours: settled.ours,
            we_offered: settled.we_offered,
            contact,
            params,
            origin: settled.origin,
            timer,
            protection: settled.protection,
            software: software_of(&headers_of(&dialog.initial_request().headers)),
            takes_info: allows(&headers_of(&dialog.initial_request().headers), "INFO"),
            auto_answer_beep,
        };
        Ok(self
            .run_call(dialog.clone(), settled.remote, leg, inbox)
            .await)
    }

    /// Accepts a call with our answer to the caller's offer.
    async fn accept_with_answer(
        &self,
        accepting: Accepting<'_>,
        (mut offer, protection): Agreed,
    ) -> SipResult<Settled> {
        let params = accepting.params;
        let (_, local_ip, _) = self.first_hop(params).await?;
        self.translate(&mut offer);
        let with_ice = params.ice && offer.ice.is_some();
        let needs = Needs {
            relay: with_ice,
            certificate: protection.is_dtls(),
        };
        let port = self.open_port(params, local_ip, needs).await?;
        let local = port.local;
        // The devices open before the answer goes out: without them the call can still be refused.
        let streams = self.open_streams(&offer, accepting.audio).await?;
        let mut answer = AudioSdp::answer(&offer, local_ip, local.port())?;
        port.describe(&mut answer, with_ice);
        protection.describe(&mut answer, port.fingerprint());
        let origin = Origin::new(session_id(), answer.addr);
        let body = answer.render(origin, 1).into_bytes();
        accepting
            .dialog
            .accept(Some(accepting.headers), Some(body))
            .map_err(sip_err)?;
        Ok(Settled {
            remote: offer,
            protection,
            media: Leg::Fresh {
                port: Box::new(port),
                streams,
            },
            local,
            ours: answer,
            we_offered: false,
            origin,
        })
    }
}
