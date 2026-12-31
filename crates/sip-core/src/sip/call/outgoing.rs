//! Outgoing call placement, routing, and INVITE dialog setup.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rsipstack::dialog::dialog::{DialogState, DialogStateReceiver};
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Auth, Header, Host, Response, StatusCode, StatusCodeKind, Uri};
use rsipstack::transport::SipAddr;
use tokio::sync::mpsc::UnboundedReceiver;

use super::active::Inbox;
use super::finish::say_goodbye;
use super::helpers::{
    allows, callee_uri, credential, end_from_reason, headers_of, sip_err, software_of,
};
use super::lock;
use super::media::OurOffer;
use super::media::{self, Leg, Media};
use super::port::MediaPort;
use super::roster::Ends;
use super::session_timer::{self};
use super::{CallHub, CallLeg, Control};
use crate::contract::{MAX_NAME_CHARS, one_line};
use crate::error::{SipError, SipResult};
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::protection::{self, Protection};
use crate::media::security::sdes::SrtpRules;
use crate::sip::line::params::LineParams;
use crate::sip::message::SDP_CONTENT_TYPE;
use crate::sip::network::nat64::ToIpv4;
use crate::sip::transport::way::{Way, resolve, way_to};
use crate::{AudioChoice, CallEnd, CallEvent};

/// Maximum `3xx` redirects followed on one outgoing call (prevents redirect loops).
const MAX_REDIRECTS: usize = 3;
/// How many times one call may be sent again because its session was too short (`422`): once for
/// every server on the way that has a wish of its own.
const MAX_LONGER_SESSIONS: usize = 5;

/// What a call holds until the far end answers.
struct Dialing {
    offer: AudioSdp,
    origin: Origin,
    /// Where the audio of the offer comes in.
    local: SocketAddr,
    srtp: SrtpRules,
    /// Taken by the media session if the far end starts early media.
    rtp: Option<MediaPort>,
    early: Option<Media>,
    ringback: Option<media::Ringback>,
    audio: AudioChoice,
    control: UnboundedReceiver<Control>,
    /// Commands for the call once it is answered.
    backlog: VecDeque<Control>,
}

/// Keeps the port as the far end was told of it; never ends.
async fn keep(port: &mut Option<MediaPort>) -> std::convert::Infallible {
    match port {
        Some(port) => port.keep().await,
        None => std::future::pending().await,
    }
}

/// How dialing came out.
enum Reached {
    Answered(Box<Answered>),
    Ended(CallEnd),
}

struct Answered {
    dialog: InviteDialog,
    response: Response,
    states: DialogStateReceiver,
}

/// What every INVITE of the line has in common.
pub(super) fn invite_from(params: &LineParams) -> InviteOption {
    let mut caller = params.server.clone();
    caller.params.clear();
    caller.auth = Some(Auth {
        user: params.username.clone(),
        password: None,
    });
    InviteOption {
        caller,
        content_type: Some(SDP_CONTENT_TYPE.into()),
        credential: Some(credential(params)),
        support_prack: true,
        ..InviteOption::default()
    }
}

impl CallHub {
    pub fn dial(&self, call_id: u64, params: Arc<LineParams>, target: String, audio: AudioChoice) {
        self.dial_with_replaces(call_id, params, target, audio, None);
    }

    pub fn dial_with_replaces(
        &self,
        call_id: u64,
        params: Arc<LineParams>,
        target: String,
        audio: AudioChoice,
        replaces: Option<String>,
    ) {
        let hub = self.for_call(call_id);
        // Taken before anything else happens, so a hangup that follows at once finds the call.
        let Some((mut place, control)) = hub.claim_outgoing() else {
            hub.emit(CallEvent::Ended(CallEnd::Failed(
                "too many calls are active".into(),
            )));
            return;
        };
        place.announced();
        tokio::spawn(async move {
            let end = match hub.call(&params, &target, audio, replaces, control).await {
                Ok(end) => end,
                Err(err) => CallEnd::Failed(err.to_string()),
            };
            place.end(end);
        });
    }

    async fn call(
        &self,
        params: &Arc<LineParams>,
        target: &str,
        audio: AudioChoice,
        replaces: Option<String>,
        control: UnboundedReceiver<Control>,
    ) -> SipResult<CallEnd> {
        if params.codecs.is_empty() {
            return Err(SipError::Sip(
                "the line has no usable audio codec enabled".into(),
            ));
        }
        let callee = callee_uri(params, target)?;
        lock(&self.roster).set_ends(
            self.call_id,
            Ends {
                line_id: params.line_id,
                own: params.username.clone(),
                far: callee
                    .auth
                    .as_ref()
                    .map_or_else(String::new, |auth| auth.user.clone()),
                server: params.server.host_with_port.host.to_string(),
                outgoing: true,
            },
        );
        let (destination, local_ip, contact_host) = self.first_hop(params).await?;
        let OurOffer {
            port,
            sdp: offer,
            origin,
        } = self.our_offer(params, local_ip).await?;
        let contact = self.call_contact(params, contact_host);
        let invite = InviteOption {
            callee,
            destination: Some(destination),
            contact: contact.clone(),
            offer: Some(offer.render(origin, 1).into_bytes()),
            headers: self.invite_headers(replaces),
            ..invite_from(params)
        };
        let mut dialing = Dialing {
            offer,
            origin,
            local: port.local,
            srtp: params.srtp_rules(),
            rtp: Some(port),
            early: None,
            ringback: None,
            audio,
            control,
            backlog: VecDeque::new(),
        };
        let answered = match self.reach(params, invite, &mut dialing).await? {
            Reached::Answered(answered) => answered,
            Reached::Ended(end) => return Ok(end),
        };
        // Answered: the 200 has its ACK, so every failure from here on needs a BYE (RFC 3261 section
        // 13.2.2.4).
        let media = (dialing.early, dialing.rtp);
        let (body, offer) = (&answered.response.body, &dialing.offer);
        let settled = self
            .settle(body, offer, params, media, &dialing.audio)
            .await;
        let (remote, protection, media) = match settled {
            Ok(settled) => settled,
            Err(err) => {
                say_goodbye(answered.dialog, None).await;
                return Err(err);
            }
        };
        let leg = CallLeg {
            media,
            local: dialing.local,
            ours: dialing.offer,
            we_offered: true,
            contact: Some(contact),
            params: Arc::clone(params),
            origin: dialing.origin,
            timer: session_timer::from_answer(&headers_of(&answered.response.headers)),
            protection,
            software: software_of(&headers_of(&answered.response.headers)),
            takes_info: allows(&headers_of(&answered.response.headers), "INFO"),
            auto_answer_beep: false,
        };
        let inbox = Inbox {
            states: answered.states,
            control: dialing.control,
            backlog: dialing.backlog,
        };
        Ok(self.run_call(answered.dialog, remote, leg, inbox).await)
    }

    /// The headers our INVITE carries beside the usual ones.
    fn invite_headers(&self, replaces: Option<String>) -> Option<Vec<Header>> {
        let secs = self.session_timer_secs.load(Ordering::Relaxed);
        let mut headers = if secs > 0 {
            session_timer::request_headers(secs, None)
        } else {
            Vec::new()
        };
        headers.extend(replaces.map(|value| Header::Other("Replaces".into(), value)));
        (!headers.is_empty()).then_some(headers)
    }

    /// Sends the INVITE, and again to where a `3xx` answer points (e.g. 302 Moved Temporarily), until
    /// somebody answers or the call has ended. No address is tried twice (RFC 3261 section 8.1.3.4).
    async fn reach(
        &self,
        params: &LineParams,
        mut invite: InviteOption,
        dialing: &mut Dialing,
    ) -> SipResult<Reached> {
        let mut visited = vec![invite.callee.to_string()];
        let mut longer_sessions = 0;
        loop {
            let (state_tx, mut states) = self.dialogs.new_dialog_state_channel();
            let carried = self.carried(params, &invite).await;
            let sent = self.dialogs.do_invite(carried.clone(), state_tx);
            let Some(outcome) = self.wait_for_answer(sent, &mut states, dialing).await? else {
                return Ok(Reached::Ended(CallEnd::LocalHangup));
            };
            let (dialog, response, was_ringing) = outcome;
            if response.is_none() && !was_ringing && self.gives_tcp_up(&carried, &invite) {
                continue;
            }
            // 422: the same call again with a longer interval (RFC 4028 section 7.3).
            if let Some(min_se) = response.as_ref().and_then(too_short)
                && longer_sessions < MAX_LONGER_SESSIONS
            {
                longer_sessions += 1;
                let secs = self.session_timer_secs.load(Ordering::Relaxed);
                let headers = invite.headers.get_or_insert_default();
                session_timer::ask_for_longer(headers, secs, min_se);
                invite.call_id = Some(dialog.id().call_id);
                continue;
            }
            // The answer (or a refusal) ends the ringback before the call's own devices open.
            self.stop_ringback(&mut dialing.ringback);
            if let Some(target) = response.as_ref().and_then(redirect_target)
                && visited.len() <= MAX_REDIRECTS
                && !visited.contains(&target.to_string())
            {
                if !self.stays_on_server(params, &target).await {
                    let host = &target.host_with_port.host;
                    tracing::warn!(%host, "a redirect to another server is not followed");
                    return Err(SipError::Sip(format!(
                        "the call was redirected to another server ({host})"
                    )));
                }
                tracing::info!(redirects = visited.len(), %target, "following SIP redirect");
                visited.push(target.to_string());
                self.show_redirect(&target);
                invite.callee = target;
                self.offer_anew(params, &mut invite, dialing).await?;
                continue;
            }
            // A provisional and the final answer can arrive together; report the ringing first.
            let leftover: Vec<DialogState> =
                std::iter::from_fn(|| states.try_recv().ok()).collect();
            let rang = |state: &DialogState| matches!(state, DialogState::Early(..));
            if !was_ringing && leftover.iter().any(rang) {
                self.emit(CallEvent::Ringing);
            }
            let answer = response.filter(|r| r.status_code.kind() == StatusCodeKind::Successful);
            return Ok(match answer {
                Some(response) => Reached::Answered(Box::new(Answered {
                    dialog,
                    response,
                    states,
                })),
                None => Reached::Ended(
                    leftover
                        .iter()
                        .rev()
                        .find(|state| matches!(state, DialogState::Terminated(..)))
                        .map_or_else(
                            || CallEnd::Failed("the call was not answered".into()),
                            end_from_reason,
                        ),
                ),
            });
        }
    }

    /// Makes a new offer when the last one has already been used: early media ran on its port and
    /// with its keys, and whoever is called now must not get those of somebody else.
    async fn offer_anew(
        &self,
        params: &LineParams,
        invite: &mut InviteOption,
        dialing: &mut Dialing,
    ) -> SipResult<()> {
        if dialing.rtp.is_some() {
            return Ok(());
        }
        if let Some(early) = dialing.early.take() {
            early.session.stop().await;
        }
        let OurOffer { port, sdp, origin } = self.our_offer(params, dialing.local.ip()).await?;
        invite.offer = Some(sdp.render(origin, 1).into_bytes());
        dialing.local = port.local;
        dialing.rtp = Some(port);
        dialing.offer = sdp;
        dialing.origin = origin;
        Ok(())
    }

    /// Whether a redirect only names another number of the line's own PBX. Any other one could send
    /// the call to a place the user has not chosen.
    async fn stays_on_server(&self, params: &LineParams, target: &Uri) -> bool {
        let (host, own) = (&target.host_with_port.host, &params.server.host_with_port);
        if host.to_string().eq_ignore_ascii_case(&own.host.to_string()) {
            return true;
        }
        let trusted = |ip| self.lines.is_trusted_by(params.line_id, ip);
        match host {
            Host::IpAddr(ip) => trusted(*ip),
            // The port is only there because the lookup wants one.
            Host::Domain(name) => resolve(self.lines.network(), &format!("{name}:0"))
                .await
                .is_ok_and(|address| trusted(address.ip())),
        }
    }

    /// Shows the number that is really being called.
    fn show_redirect(&self, target: &Uri) {
        let number = target.auth.as_ref().map_or_else(
            || target.host_with_port.host.to_string(),
            |a| one_line(&a.user, MAX_NAME_CHARS),
        );
        lock(&self.roster).set_far_end(self.call_id, &number);
        self.emit(CallEvent::Identity { number, name: None });
    }

    /// Waits for the final answer to the INVITE; `None` when the user hangs up first. The flag says
    /// whether the ringing has been reported.
    async fn wait_for_answer(
        &self,
        invite: impl Future<Output = rsipstack::Result<(InviteDialog, Option<Response>)>>,
        states: &mut DialogStateReceiver,
        dialing: &mut Dialing,
    ) -> SipResult<Option<(InviteDialog, Option<Response>, bool)>> {
        tokio::pin!(invite);
        let mut ringing = false;
        loop {
            tokio::select! {
                result = &mut invite => {
                    let (dialog, response) = result.map_err(sip_err)?;
                    return Ok(Some((dialog, response, ringing)));
                }
                Some(state) = states.recv() => {
                    if let DialogState::Early(_, provisional) = &state {
                        if !ringing {
                            ringing = true;
                            self.emit(CallEvent::Ringing);
                        }
                        self.sound_while_ringing(&provisional.body, dialing).await;
                    }
                }
                never = keep(&mut dialing.rtp) => match never {},
                Some(command) = dialing.control.recv() => match command {
                    // Dropping the pending INVITE cancels it (RFC 3261 §9.1).
                    Control::Hangup => return Ok(None),
                    Control::StartAudio(choice) => {
                        dialing.audio = choice.clone();
                        // Early media that already plays moves there once the call is up.
                        dialing.backlog.push_back(Control::StartAudio(choice));
                    }
                    moved @ Control::Relocate(_) => dialing.backlog.push_back(moved),
                    // The call reads hold and mute from the roster when it starts.
                    Control::Sync => {}
                    other => tracing::debug!(?other, "ignored: the call is not answered yet"),
                }
            }
        }
    }

    /// Plays what a provisional answer brings: the far end's audio, or our own ringback without it.
    async fn sound_while_ringing(&self, body: &[u8], dialing: &mut Dialing) {
        if dialing.early.is_some() {
            return;
        }
        if !body.is_empty() {
            // One set of devices at a time: the ringback gives way to the far end's audio.
            self.stop_ringback(&mut dialing.ringback);
            let (offer, srtp) = (&dialing.offer, dialing.srtp);
            dialing.early = self
                .start_early_media(offer, srtp, body, &mut dialing.rtp, &dialing.audio)
                .await;
        } else if dialing.ringback.is_none() {
            dialing.ringback = self.start_ringback(&dialing.audio).await;
        }
    }

    /// Reads the answer to our offer and gets the media ready for it.
    pub(super) async fn settle(
        &self,
        answer: &[u8],
        offer: &AudioSdp,
        params: &LineParams,
        (early, port): (Option<Media>, Option<MediaPort>),
        audio: &AudioChoice,
    ) -> SipResult<(AudioSdp, Protection, Leg)> {
        let remote = self.read_far_sdp(answer)?;
        if remote.is_off() {
            return Err(SipError::Sip("the far end does not want any audio".into()));
        }
        let protection = protection::read_answer(offer, &remote, params.srtp_rules())?;
        let media = match (early, port) {
            (Some(early), _) => Leg::Early(Box::new(early)),
            (None, Some(port)) => Leg::Fresh {
                port: Box::new(port),
                streams: self.open_streams(&remote, audio).await?,
            },
            (None, None) => return Err(SipError::Sip("the RTP socket is gone".into())),
        };
        Ok((remote, protection, media))
    }

    /// Resolves the first hop; returns it with the local IP facing it and the Contact host.
    pub(super) async fn first_hop(
        &self,
        params: &LineParams,
    ) -> SipResult<(SipAddr, IpAddr, rsipstack::sip::HostWithPort)> {
        let network = self.lines.network();
        let hop = self.lines.server_in_use(params).await?;
        let way = way_to(network, &self.endpoint, &hop).await;
        let Way { to, own_host, .. } = way.map_err(sip_err)?;
        let peer: SocketAddr = to.addr.clone().try_into().map_err(sip_err)?;
        // Its name may stand for another address by now than when the line has registered.
        self.lines.add_server(params.line_id, peer.ip());
        let local_ip = network.local_ip_toward(peer)?;
        *lock(&self.to_ipv4) = ToIpv4::from(local_ip, network).await;
        Ok((to, local_ip, own_host))
    }
}

/// The interval that a `422` answer asks for.
fn too_short(resp: &Response) -> Option<u32> {
    (resp.status_code == StatusCode::SessionIntervalTooSmall)
        .then(|| session_timer::min_se(&headers_of(&resp.headers)))
        .flatten()
}

/// The redirect destination of a `3xx` response, from its `Contact` header.
fn redirect_target(resp: &Response) -> Option<Uri> {
    if resp.status_code.kind() != StatusCodeKind::Redirection {
        return None;
    }
    let contact = resp.contact_header().ok()?;
    let mut uri = contact.typed().ok()?.uri;
    // Headers in the URI would become headers of our INVITE, which can be abused (RFC 3261
    // section 19.1.5).
    uri.headers.clear();
    // Reject non-SIP schemes to avoid unexpected protocol redirects.
    matches!(
        uri.scheme,
        Some(rsipstack::sip::Scheme::Sip | rsipstack::sip::Scheme::Sips)
    )
    .then_some(uri)
}
