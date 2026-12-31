//! A late offer: an INVITE without SDP asks us to offer (RFC 3261 sections 13.2.1 and 14.2). Our offer
//! goes out in the 200 and the answer comes back in the ACK.

use rsipstack::dialog::dialog::{DialogState, TransactionHandle};
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::{Header, Request, StatusCode};
use tokio::task::JoinHandle;

use super::active::{Inbox, RunningCall};
use super::finish::{Finish, Step};
use super::helpers::{end_from_reason, reply_handle, sip_err};
use super::incoming::{Accepting, Settled};
use super::media::OurOffer;
use super::requests::answer_aside;
use super::{ACK_WAIT, CallHub, Control};
use crate::CallEnd;
use crate::error::SipResult;
use crate::media::sdp::{AudioSdp, Direction};
use crate::sip::message::SDP_CONTENT_TYPE;

/// The ACK a running call waits for, with the answer to our offer.
/// Dropping it, as the end of the call does, ends the wait.
pub(super) struct AwaitedAck(JoinHandle<rsipstack::Result<Request>>);

impl AwaitedAck {
    fn spawn(wait: impl Future<Output = rsipstack::Result<Request>> + Send + 'static) -> Self {
        Self(tokio::spawn(wait))
    }
}

impl Drop for AwaitedAck {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Completes with the ACK, or never when none is awaited.
pub(super) async fn acknowledged(awaited: &mut Option<AwaitedAck>) -> SipResult<Request> {
    match awaited {
        Some(ack) => (&mut ack.0).await.map_err(sip_err)?.map_err(sip_err),
        None => std::future::pending().await,
    }
}

/// Waits for the ACK of a call we have just accepted. Commands wait in the backlog for the call.
async fn first_ack(dialog: &InviteDialog, inbox: &mut Inbox, timers: bool) -> Step<Request> {
    let failed = |why: &str| Finish::ours(CallEnd::Failed(why.into()));
    let deadline = tokio::time::sleep(ACK_WAIT);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = &mut deadline => return Err(failed("the far end did not confirm the call")),
            state = inbox.states.recv() => match state {
                Some(DialogState::Confirmed(..)) => {
                    return dialog
                        .last_remote_ack()
                        .ok_or_else(|| failed("the far end did not confirm the call"));
                }
                Some(state @ DialogState::Terminated(..)) => {
                    return Err(Finish::theirs(end_from_reason(&state)));
                }
                None => return Err(Finish::theirs(CallEnd::RemoteHangup)),
                // Nothing can be changed before the first offer is answered.
                Some(DialogState::Updated(_, _, handle)) => {
                    reply_handle(&handle, StatusCode::RequestPending, Vec::new()).await;
                }
                Some(state) => answer_aside(state, timers).await,
            },
            command = inbox.control.recv() => match command {
                Some(Control::Hangup) | None => return Err(Finish::ours(CallEnd::LocalHangup)),
                Some(command) => inbox.backlog.push_back(command),
            },
        }
    }
}

impl CallHub {
    /// Accepts a call whose INVITE brought no offer. The inner error is how a call ended that was
    /// accepted but never got going; the far end has been told.
    pub(super) async fn accept_with_offer(
        &self,
        accepting: Accepting<'_>,
        inbox: &mut Inbox,
    ) -> SipResult<Result<Settled, CallEnd>> {
        let Accepting {
            dialog,
            params,
            headers,
            audio,
        } = accepting;
        let (_, local_ip, _) = self.first_hop(params).await?;
        let OurOffer {
            mut port,
            sdp,
            origin,
        } = self.our_offer(params, local_ip).await?;
        let body = sdp.render(origin, 1).into_bytes();
        dialog.accept(Some(headers), Some(body)).map_err(sip_err)?;
        // Accepted: from here on every failure has to be told to the far end.
        let ack = tokio::select! {
            ack = first_ack(dialog, inbox, self.has_session_timers()) => ack,
            never = port.keep() => match never {},
        };
        let ack = match ack {
            Ok(ack) => ack,
            Err(finish) => return Ok(Err(finish.conclude(dialog.clone(), None).await)),
        };
        let local = port.local;
        let media = (None, Some(port));
        match self.settle(&ack.body, &sdp, params, media, audio).await {
            Ok((remote, protection, media)) => Ok(Ok(Settled {
                remote,
                protection,
                media,
                local,
                ours: sdp,
                we_offered: true,
                origin,
            })),
            Err(err) => {
                tracing::warn!(%err, "the ACK brought no usable answer");
                let finish = Finish::ours(CallEnd::Failed(err.to_string()));
                Ok(Err(finish.conclude(dialog.clone(), None).await))
            }
        }
    }
}

impl RunningCall {
    /// Answers a re-INVITE without SDP: offers what we want the call to be, not what the far end
    /// made of it before, so that such a request can also end its hold (RFC 6337 section 5.3).
    pub(super) async fn offer_in_answer(
        &mut self,
        mut headers: Vec<Header>,
        handle: TransactionHandle,
    ) {
        let direction = if self.held {
            Direction::SendOnly
        } else {
            Direction::SendRecv
        };
        let offer = AudioSdp {
            direction,
            ..self.as_offer()
        };
        let offer = self.render(&offer);
        headers.push(Header::ContentType(SDP_CONTENT_TYPE.into()));
        let sent = handle
            .respond(StatusCode::OK, Some(headers), Some(offer.into_bytes()))
            .await;
        if let Err(err) = sent {
            tracing::warn!(%err, "cannot answer a re-INVITE without SDP");
            return;
        }
        self.awaited_ack = Some(AwaitedAck::spawn(async move { handle.wait_ack().await }));
    }

    /// The ACK is here. Without a usable answer the call stays what it was.
    pub(super) fn on_late_answer(&mut self, ack: SipResult<Request>) {
        self.awaited_ack = None;
        if let Err(err) = ack.and_then(|ack| self.take_answer(&ack.body)) {
            tracing::warn!(%err, "no usable answer to our offer; the call stays as it was");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn the_wait_for_an_ack_ends_with_its_call() {
        let (held_by_the_wait, released) = tokio::sync::oneshot::channel::<()>();
        let ack = AwaitedAck::spawn(async move {
            let _held = held_by_the_wait;
            std::future::pending().await
        });
        tokio::task::yield_now().await;
        drop(ack);
        let ended = tokio::time::timeout(Duration::from_secs(1), released).await;
        assert!(ended.expect("the wait is over").is_err());
    }
}
