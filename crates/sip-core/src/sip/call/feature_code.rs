//! Dials a code that changes a setting of the PBX. The user has no part in it: no sound, no place in
//! the roster, no events of a call.

use std::time::Duration;

use rsipstack::dialog::dialog::{DialogState, DialogStateReceiver};
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::{Method, Request, StatusCode, StatusCodeKind};

use super::CallHub;
use super::finish::say_goodbye;
use super::helpers::{callee_uri, reply_handle, sip_err};
use super::outgoing::invite_from;
use super::requests::answer_aside;
use crate::error::{SipError, SipResult};
use crate::sip::line::params::LineParams;
use crate::sip::message::{phrase, sdp_of};

/// How long the PBX may take to answer the code.
const ANSWER_WAIT: Duration = Duration::from_secs(20);
/// How long the PBX may talk after its answer. It does its work behind the announcement, so we do not
/// hang up first: a PBX that sees the caller go may stop halfway.
const ANNOUNCEMENT_WAIT: Duration = Duration::from_secs(10);

/// The same line without its servers for NAT: nobody listens, so the address of the audio does not
/// matter, and they need not be asked.
fn without_nat(params: &LineParams) -> LineParams {
    LineParams {
        ice: false,
        stun_server: None,
        turn: None,
        ..params.clone()
    }
}

/// The offer of a re-INVITE is turned down, which leaves the call as it is (RFC 3261 section 14.2).
fn answer_to_update(request: &Request) -> StatusCode {
    if request.method == Method::Invite || !sdp_of(request).is_empty() {
        StatusCode::NotAcceptableHere
    } else {
        StatusCode::OK
    }
}

/// Completes when the PBX has hung up.
async fn far_end_leaves(states: &mut DialogStateReceiver, timers: bool) {
    while let Some(state) = states.recv().await {
        match state {
            DialogState::Terminated(..) => return,
            DialogState::Updated(_, request, handle) => {
                reply_handle(&handle, answer_to_update(&request), Vec::new()).await;
            }
            state => answer_aside(state, timers).await,
        }
    }
}

impl CallHub {
    /// Dials `code` on the line and lets the PBX finish; an error says why it did not take it.
    pub async fn dial_feature_code(&self, params: &LineParams, code: &str) -> SipResult<()> {
        if params.codecs.is_empty() {
            return Err(SipError::Sip("the line has no audio codec enabled".into()));
        }
        let hub = self.for_call(0);
        let callee = callee_uri(params, code)?;
        let (destination, local_ip, contact_host) = hub.first_hop(params).await?;
        // The port stays open to the end: the PBX sends its announcement there.
        let offer = hub.our_offer(&without_nat(params), local_ip).await?;
        let invite = InviteOption {
            callee,
            destination: Some(destination),
            contact: hub.call_contact(params, contact_host),
            offer: Some(offer.sdp.render(offer.origin, 1).into_bytes()),
            ..invite_from(params)
        };
        let invite = hub.carried(params, &invite).await;
        let (state_tx, mut states) = hub.dialogs.new_dialog_state_channel();
        let dialog = answered(hub.dialogs.do_invite(invite, state_tx)).await?;
        let leaves = far_end_leaves(&mut states, hub.has_session_timers());
        if tokio::time::timeout(ANNOUNCEMENT_WAIT, leaves)
            .await
            .is_err()
        {
            say_goodbye(dialog, None).await;
        }
        Ok(())
    }
}

/// The call once the PBX has taken it. Giving up drops the INVITE, which cancels it.
async fn answered(
    invite: impl Future<Output = rsipstack::Result<(InviteDialog, Option<rsipstack::sip::Response>)>>,
) -> SipResult<InviteDialog> {
    let silent = || SipError::Sip("the server does not answer it".into());
    let outcome = tokio::time::timeout(ANSWER_WAIT, invite).await;
    let (dialog, response) = outcome.map_err(|_| silent())?.map_err(sip_err)?;
    let status = response.ok_or_else(silent)?.status_code;
    if status.kind() != StatusCodeKind::Successful {
        return Err(SipError::Sip(format!(
            "the server answered {}",
            phrase(&status)
        )));
    }
    Ok(dialog)
}
