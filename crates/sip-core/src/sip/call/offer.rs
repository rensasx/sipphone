//! The offers we send inside a running call (hold, resume, a new address, a session refresh), and
//! what happens when one collides with a request of the far end (RFC 3261 section 14.1).

use std::sync::Arc;
use std::time::Duration;

use rsipstack::dialog::reinvite::ReinviteOptions;
use rsipstack::sip::{Header, Response, StatusCode, StatusCodeKind};
use rsipstack::transaction::key::TransactionRole;
use tokio::time::Instant;

use super::ACK_WAIT;
use super::active::RunningCall;
use super::carrier::{goes_over_udp, move_to_tcp};
use super::finish::Step;
use super::helpers::{headers_of, sip_err};
use super::session_timer::{SessionTimer, min_se};
use crate::CallEvent;
use crate::error::SipError;
use crate::media::sdp::candidates::IceDescription;
use crate::media::sdp::certificate::Setup;
use crate::media::sdp::{AudioSdp, Direction};
use crate::sip::message::{SDP_CONTENT_TYPE, phrase};

/// How many times in a row a request may collide before it is given up.
const MAX_COLLISIONS: u32 = 5;
/// How soon to try again when an INVITE of the far end was still being served and nothing was sent.
const BUSY_WAIT: Duration = Duration::from_millis(200);
/// RFC 3261 section 14.1: the side that made the Call-ID waits 2.1 to 4 seconds after a 491 and
/// the other one up to 2, in steps of 10 ms, so that they do not collide again.
const OWNER_WAIT_STEPS: std::ops::RangeInclusive<u32> = 210..=400;
const OTHER_WAIT_STEPS: std::ops::RangeInclusive<u32> = 0..=200;
const WAIT_STEP: Duration = Duration::from_millis(10);

/// Why the far end did not take a request of ours.
#[derive(Debug)]
enum Untaken {
    /// It was not sent: an INVITE of the far end is still being served, and two must not run at once
    /// (RFC 3261 section 14.1).
    Busy,
    /// Both sides sent one at the same time (491).
    Glare,
    /// The session would have to be refreshed too often (422); this many seconds are enough.
    TooShort(u32),
    Refused(SipError),
}

impl From<rsipstack::Error> for Untaken {
    fn from(err: rsipstack::Error) -> Self {
        match err {
            rsipstack::Error::DialogError(_, _, StatusCode::RequestPending) => Self::Busy,
            err => Self::Refused(sip_err(err)),
        }
    }
}

/// Judges the answer; none means that the call is not up, so there is nobody to tell.
fn taken(answer: Option<Response>) -> Result<Option<Response>, Untaken> {
    let Some(resp) = answer else {
        return Ok(None);
    };
    if resp.status_code.kind() == StatusCodeKind::Successful {
        return Ok(Some(resp));
    }
    Err(match resp.status_code {
        StatusCode::RequestPending => Untaken::Glare,
        StatusCode::SessionIntervalTooSmall
            if let Some(secs) = min_se(&headers_of(&resp.headers)) =>
        {
            Untaken::TooShort(secs)
        }
        status => Untaken::Refused(refused(&status)),
    })
}

fn refused(status: &StatusCode) -> SipError {
    SipError::Sip(format!("refused: {}", phrase(status)))
}

/// How long to wait after a 491, `random` choosing the moment.
fn glare_wait(role: TransactionRole, random: u32) -> Duration {
    let steps = match role {
        TransactionRole::Client => OWNER_WAIT_STEPS,
        TransactionRole::Server => OTHER_WAIT_STEPS,
    };
    let span = steps.end() - steps.start() + 1;
    WAIT_STEP * (steps.start() + random % span)
}

impl RunningCall {
    /// Tells the far end what the call is like now. After a collision it is told again later, with
    /// what is true then.
    pub(super) async fn offer(&mut self) -> Step {
        self.offer_due = None;
        let sdp = self.next_offer();
        let request = self.reinvite(sdp);
        match self.wait(request).await? {
            Ok(answer) => self.accepted(answer),
            Err(why) => match self.after_collision(why) {
                Ok(due) => self.offer_due = Some(due),
                Err(err) => {
                    tracing::warn!(%err, held = self.held, "the far end did not take our offer");
                    self.hub.emit(CallEvent::Notice(err.to_string()));
                }
            },
        }
        Ok(())
    }

    /// Refreshes the session (RFC 4028) and sets its next moment; false when it cannot be.
    pub(super) async fn refresh_session(&mut self, timer: SessionTimer) -> Step<bool> {
        let result = if timer.use_update {
            let dialog = self.dialog.clone();
            let headers = timer.refresh_headers();
            let update = async move { taken(dialog.update(Some(headers), None).await?) };
            self.wait(update).await?
        } else {
            let sdp = self.next_offer();
            let request = self.reinvite(sdp);
            self.wait(request).await?
        };
        match result.map_err(|why| self.after_collision(why)) {
            Ok(answer) => self.accepted(answer),
            Err(Ok(due)) => self.timer_due = Some(due),
            Err(Err(err)) => {
                tracing::warn!(%err, "session refresh failed");
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The far end has taken a request of ours, which also refreshes the session.
    fn accepted(&mut self, answer: Option<Response>) {
        self.collisions = 0;
        self.busy_since = None;
        let Some(answer) = answer else {
            return;
        };
        self.follow_answer(&answer.body);
        let timer = self.timer;
        self.follow_refresh(timer.and_then(|timer| timer.refreshed(&headers_of(&answer.headers))));
    }

    /// When to try again after a collision; an error when it was none, or one too many.
    fn after_collision(&mut self, why: Untaken) -> Result<Instant, SipError> {
        let wait = match why {
            Untaken::Refused(err) => return Err(err),
            Untaken::Busy => return self.wait_for_ack(),
            Untaken::TooShort(secs) => {
                let stretched = self.timer.and_then(|timer| timer.stretched(secs));
                self.timer =
                    Some(stretched.ok_or_else(|| refused(&StatusCode::SessionIntervalTooSmall))?);
                Duration::ZERO
            }
            Untaken::Glare => {
                let random = getrandom::u32().unwrap_or_else(|err| {
                    tracing::warn!(%err, "no random numbers; waiting the shortest time");
                    0
                });
                glare_wait(self.dialog.role(), random)
            }
        };
        self.busy_since = None;
        self.collisions += 1;
        if self.collisions > MAX_COLLISIONS {
            self.collisions = 0;
            return Err(SipError::Sip(
                "the far end keeps changing the call at the same time".into(),
            ));
        }
        tracing::debug!(?why, ?wait, "our request collided with the far end");
        Ok(Instant::now() + wait)
    }

    /// Nothing was sent, so nothing has collided: the ACK of the far end has to come first, which may
    /// take as long as our 200 is repeated.
    fn wait_for_ack(&mut self) -> Result<Instant, SipError> {
        let now = Instant::now();
        if now.duration_since(*self.busy_since.get_or_insert(now)) < ACK_WAIT {
            return Ok(now + BUSY_WAIT);
        }
        self.busy_since = None;
        Err(SipError::Sip("the far end did not confirm the call".into()))
    }

    /// Sends a re-INVITE with our present address and the session timer.
    fn reinvite(
        &self,
        sdp: String,
    ) -> impl Future<Output = Result<Option<Response>, Untaken>> + use<> {
        let dialog = self.dialog.clone();
        let timer = self.timer.map(|timer| timer.refresh_headers());
        let (hub, params) = (self.hub.clone(), Arc::clone(&self.params));
        async move {
            if dialog.state().is_terminated() {
                return Ok(None);
            }
            // The ACK to our 200 is still on its way: until then no other INVITE may go out.
            if !dialog.state().is_confirmed() {
                return Err(Untaken::Busy);
            }
            let mut headers = vec![Header::ContentType(SDP_CONTENT_TYPE.into())];
            headers.extend(timer.unwrap_or_default());
            let call = dialog.snapshot();
            let over_tcp = hub
                .has_better_way(&params, &call, &headers, sdp.len())
                .await;
            // Made only now: something else may have been sent while the connection was opened.
            let mut request = dialog.prepare_reinvite(Some(headers), Some(sdp.into()))?;
            if over_tcp && goes_over_udp(&request) {
                move_to_tcp(&mut request).map_err(Untaken::Refused)?;
            }
            taken(
                dialog
                    .send_reinvite(request, ReinviteOptions::default())
                    .await?,
            )
        }
    }

    /// Our SDP for the call as it is now, with a new version.
    fn next_offer(&mut self) -> String {
        let direction = if self.held {
            Direction::SendOnly
        } else if self.session.is_sending() {
            Direction::SendRecv
        } else {
            Direction::RecvOnly
        };
        let mut sdp = AudioSdp {
            direction,
            ..self.as_offer()
        };
        if self.audio_off {
            // Only the far end, which has switched the audio off (RFC 3264 section 8.2), switches it
            // on again.
            sdp.port = 0;
        }
        self.render(&sdp)
    }

    /// What we said of our side last, as an offer: it leaves the direction of the handshake open, which
    /// changes nothing while the certificates stay (RFC 8842 section 5.5).
    pub(super) fn as_offer(&self) -> AudioSdp {
        let mut sdp = self.local_sdp.clone();
        if let Some(dtls) = &mut sdp.dtls {
            dtls.setup = Some(Setup::ActPass);
        }
        self.settle_ice(&mut sdp, None);
        sdp
    }

    /// Once ICE has chosen an address of ours, that is the one to name. `asked` is the offer that
    /// `sdp` answers.
    pub(super) fn settle_ice(&self, sdp: &mut AudioSdp, asked: Option<&IceDescription>) {
        let Some(ice) = &sdp.ice else {
            return;
        };
        let pair = self.session.selected_pair(ice);
        if let Some((settled, address)) = ice.settled(pair.as_ref(), asked) {
            (sdp.addr, sdp.port) = (address.ip(), address.port());
            sdp.ice = Some(settled);
        }
    }

    /// Every SDP we send in a call has the same session id and a higher version (RFC 3264 §8).
    pub(super) fn render(&mut self, sdp: &AudioSdp) -> String {
        self.sdp_version += 1;
        sdp.render(self.origin, self.sdp_version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_collision_the_two_sides_wait_for_different_times() {
        let millis = |role, random| glare_wait(role, random).as_millis();
        for random in [0, 1, 190, 191, 200, 201, 12_345, u32::MAX] {
            let owner = millis(TransactionRole::Client, random);
            assert!((2_100..=4_000).contains(&owner), "{owner}");
            assert!(millis(TransactionRole::Server, random) <= 2_000);
        }
        assert_eq!(millis(TransactionRole::Client, 190), 4_000);
        assert_eq!(millis(TransactionRole::Server, 200), 2_000);
    }
}
