//! SIP requests inside a running call: re-INVITEs of the far end and digits.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;

use rsipstack::dialog::dialog::TransactionHandle;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::{Header, Method, Request, StatusCode, StatusCodeKind, typed};

use super::INFO_DTMF_DURATION_MS;
use super::active::RunningCall;
use super::finish::Step;
use super::helpers::{asserted_identity, headers_of, reply_handle, sip_err};
use super::identity::Identity;
use super::lock;
use super::session_timer::{self, Verdict};
use crate::error::{SipError, SipResult};
use crate::media::nat::ice::IceTerms;
use crate::media::rtp::DtmfEvent;
use crate::media::sdp::AudioSdp;
use crate::media::sdp::candidates::IceDescription;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::security::protection::{self, Protection};
use crate::media::security::srtp::Srtp;
use crate::sip::message::{DTMF_RELAY_CONTENT_TYPE, SDP_CONTENT_TYPE, phrase, sdp_of};
use crate::{CallEvent, DtmfMode};

impl RunningCall {
    /// Answers a re-INVITE (RFC 3261 section 14.2) or an UPDATE (RFC 3311 section 5.2): hold, resume,
    /// session refresh. The negotiated codec stays. An encrypted call stays encrypted; the far end may
    /// send a new key, which then replaces its old one. What we refuse with a 488 changes nothing.
    pub(super) async fn on_reinvite(&mut self, request: &Request, handle: TransactionHandle) {
        let mut headers: Vec<Header> = self.contact_header().into_iter().collect();
        let secs = self.hub.session_timer_secs.load(Ordering::Relaxed);
        let timer = match session_timer::answer(&headers_of(&request.headers), secs, self.timer) {
            Verdict::NoTimer => None,
            Verdict::Agreed(agreed, timer) => {
                headers.extend(agreed);
                Some(timer)
            }
            Verdict::TooShort(why) => {
                reply_handle(&handle, StatusCode::SessionIntervalTooSmall, why).await;
                return;
            }
        };
        let sdp = sdp_of(request);
        if request.method == Method::Invite && sdp.is_empty() {
            self.offer_in_answer(headers, handle).await;
            self.follow_refresh(timer);
            self.follow_identity(request);
            return;
        }
        let result = if !sdp.is_empty() {
            match self.answer_offer(sdp) {
                Ok(answer) => {
                    headers.push(Header::ContentType(SDP_CONTENT_TYPE.into()));
                    handle
                        .respond(StatusCode::OK, Some(headers), Some(answer.into_bytes()))
                        .await
                }
                Err(err) => {
                    tracing::warn!(%err, "re-INVITE refused");
                    reply_handle(&handle, StatusCode::NotAcceptableHere, Vec::new()).await;
                    return;
                }
            }
        } else {
            handle.respond(StatusCode::OK, Some(headers), None).await
        };
        if let Err(err) = result {
            tracing::warn!(%err, "cannot answer an in-dialog request");
        }
        self.follow_refresh(timer);
        self.follow_identity(request);
    }

    /// Reports whom the PBX has connected the call to. It repeats the identity in every request,
    /// so only another number is news.
    fn follow_identity(&mut self, request: &Request) {
        let Some(Identity { number, name }) = asserted_identity(request) else {
            return;
        };
        if number != self.other_side {
            self.other_side.clone_from(&number);
            lock(&self.hub.roster).set_far_end(self.hub.call_id, &number);
            self.hub.emit(CallEvent::Identity { number, name });
        }
    }

    /// Applies an offer from the far end and returns our answer; an error changes nothing.
    fn answer_offer(&mut self, body: &[u8]) -> SipResult<String> {
        let (offer, protection) = self.read_sdp(body)?;
        let mut answer = AudioSdp::answer(&offer, self.local_sdp.addr, self.local_sdp.port)?;
        if self.held {
            answer.direction = answer.direction.held();
        }
        if !offer.is_off() {
            protection.describe(&mut answer, self.fingerprint());
            if offer.ice.is_some() && self.local_sdp.ice.is_some() {
                if self.starts_ice_anew(&offer) {
                    let relayed = self.relayed();
                    let ours = IceDescription::ours(self.local, self.public(), &relayed)?;
                    self.local_sdp.ice = Some(ours);
                    self.begin_ice(&offer);
                }
                answer.ice.clone_from(&self.local_sdp.ice);
                self.settle_ice(&mut answer, offer.ice.as_ref());
            }
        }
        self.local_sdp.others.clone_from(&offer.others);
        self.session.set_sending(!offer.is_hold());
        self.apply(&offer, protection);
        Ok(self.render(&answer))
    }

    /// Applies the answer to an offer of ours; an error changes nothing.
    pub(super) fn take_answer(&mut self, body: &[u8]) -> SipResult<()> {
        let answer = self.settle_answer(body)?;
        self.session.set_sending(!answer.is_hold());
        Ok(())
    }

    /// Goes on with everything in an answer but the direction.
    fn settle_answer(&mut self, body: &[u8]) -> SipResult<AudioSdp> {
        let (answer, protection) = self.read_sdp(body)?;
        if answer.codecs.is_empty() && !answer.is_off() {
            return Err(SipError::Sip(
                "the answer does not have the codec of the call".into(),
            ));
        }
        self.apply(&answer, protection);
        self.follow_ice(&answer);
        Ok(answer)
    }

    pub(super) fn fingerprint(&self) -> Option<Fingerprint> {
        self.local_sdp.dtls.map(|dtls| dtls.fingerprint)
    }

    /// Our address outside, when it is not the one on this device.
    pub(super) fn public(&self) -> Option<SocketAddr> {
        let told = SocketAddr::new(self.local_sdp.addr, self.local_sdp.port);
        (told != self.local).then_some(told)
    }

    /// Our addresses on a TURN server.
    fn relayed(&self) -> Vec<SocketAddr> {
        let ice = self.local_sdp.ice.as_ref();
        ice.map(IceDescription::relayed).unwrap_or_default()
    }

    /// Whether the far end has new ICE credentials (RFC 8839 section 4.4.1.1.1).
    fn starts_ice_anew(&self, theirs: &AudioSdp) -> bool {
        match (&self.remote.ice, &theirs.ice) {
            (Some(before), Some(now)) => !before.is_same_session(now),
            _ => false,
        }
    }

    /// After an answer: starts the checks that our offer, or the far end, wants anew.
    fn follow_ice(&mut self, answer: &AudioSdp) {
        if self.ice_offered || self.starts_ice_anew(answer) {
            self.begin_ice(answer);
        }
    }

    /// The answer to a re-INVITE of ours. Its direction only answers ours: whether the far end holds
    /// the call, it says in its own offers.
    pub(super) fn follow_answer(&mut self, body: &[u8]) {
        if body.is_empty() {
            return;
        }
        if let Err(err) = self.settle_answer(body) {
            tracing::warn!(%err, "the answer to our re-INVITE changes nothing");
        }
    }

    fn begin_ice(&mut self, theirs: &AudioSdp) {
        if let (Some(ours), Some(described)) = (&self.local_sdp.ice, &theirs.ice) {
            self.session.restart_ice(IceTerms {
                ours: ours.clone(),
                theirs: described.clone(),
                local: self.local,
                we_offered: self.we_offered,
            });
            self.remote.ice = Some(described.clone());
            self.ice_offered = false;
        }
    }

    /// Reads SDP of the far end, cut down to the codec of the call, and the protection to go on with.
    fn read_sdp(&self, body: &[u8]) -> SipResult<(AudioSdp, Protection)> {
        let mut sdp = self.hub.read_far_sdp(body)?;
        sdp.codecs.retain(|(_, c)| *c == self.codec);
        let protection = if sdp.is_off() {
            // Audio that is switched off (port 0) says nothing about its keys.
            self.protection.clone()
        } else {
            protection::renegotiate(&self.protection, &sdp)?
        };
        Ok((sdp, protection))
    }

    /// Goes on with what the far end has just described: its key and its address, or no audio.
    fn apply(&mut self, theirs: &AudioSdp, protection: Protection) {
        if theirs.is_off() != self.audio_off {
            tracing::info!(off = theirs.is_off(), "the far end switches the audio");
            self.audio_off = theirs.is_off();
            self.session.set_closed(self.audio_off);
        }
        if self.audio_off {
            self.session.set_sending(false);
            return;
        }
        if let (Protection::Sdes(current), Protection::Sdes(next)) = (&self.protection, &protection)
            && !next.remote.has_key_of(&current.remote)
        {
            self.session.rekey_receive(Srtp::new(&next.remote));
        }
        let fingerprint = self.fingerprint();
        protection.describe(&mut self.local_sdp, fingerprint);
        self.protection = protection;
        // Only an address that has changed: the audio may come from another one than the SDP says
        // (NAT), and that one is kept. An old-style hold (`c=0.0.0.0`, RFC 3264
        // section 8.4) names none.
        let moved = (theirs.addr, theirs.port) != (self.remote.addr, self.remote.port);
        if moved && !theirs.addr.is_unspecified() {
            let addr = SocketAddr::new(theirs.addr, theirs.port);
            tracing::info!(%addr, "the audio of the far end moves");
            self.session.set_remote(addr, theirs.dtmf());
            // What was agreed about ICE is followed on its own.
            let ice = self.remote.ice.take();
            self.remote = AudioSdp {
                ice,
                ..theirs.clone()
            };
        }
    }

    /// Sends one DTMF digit the way the line is set up: RTP event, SIP INFO or audio tone.
    pub(super) async fn send_digit(&mut self, digit: char) -> Step<SipResult<()>> {
        let mode = match (self.params.dtmf, self.remote.dtmf()) {
            (DtmfMode::Auto | DtmfMode::Rfc4733, Some(_)) => DtmfMode::Rfc4733,
            (DtmfMode::Auto, None) if self.takes_info => DtmfMode::SipInfo,
            // Without a telephone-event payload type from the far end, tones are the only way.
            (DtmfMode::Auto | DtmfMode::Rfc4733, None) => DtmfMode::Inband,
            (mode, _) => mode,
        };
        let accepted = match mode {
            DtmfMode::Auto | DtmfMode::Rfc4733 => self.session.send_dtmf(digit),
            DtmfMode::Inband => self.session.send_tone(digit),
            DtmfMode::SipInfo if DtmfEvent::code_of(digit).is_none() => false,
            DtmfMode::SipInfo => {
                let sent = self
                    .wait(Self::send_info(self.dialog.clone(), digit))
                    .await?;
                let Err(err) = sent else {
                    return Ok(Ok(()));
                };
                if self.params.dtmf != DtmfMode::Auto {
                    return Ok(Err(err));
                }
                // It takes INFO, but not for digits.
                tracing::info!(%err, "digits go on as tones");
                self.takes_info = false;
                self.session.send_tone(digit)
            }
        };
        Ok(if accepted {
            Ok(())
        } else {
            Err(SipError::Sip(format!("'{digit}' is not a DTMF digit")))
        })
    }

    /// The digit in an INFO. Its body is what PBXs understand by habit, not an Info Package of
    /// RFC 6086.
    async fn send_info(dialog: InviteDialog, digit: char) -> SipResult<()> {
        let body = format!("Signal={digit}\r\nDuration={INFO_DTMF_DURATION_MS}\r\n");
        let headers = Some(vec![Header::ContentType(DTMF_RELAY_CONTENT_TYPE.into())]);
        let reply = dialog.info(headers, Some(body.into_bytes())).await;
        match reply.map_err(sip_err)? {
            Some(resp) if resp.status_code.kind() != StatusCodeKind::Successful => Err(
                SipError::Sip(format!("DTMF INFO refused: {}", phrase(&resp.status_code))),
            ),
            _ => Ok(()),
        }
    }

    pub(super) fn contact_header(&self) -> Option<Header> {
        let uri = self.contact.clone()?;
        let contact = typed::Contact {
            display_name: None,
            uri,
            params: vec![],
        };
        Some(contact.into())
    }
}
