//! How a running call ends (RFC 3261 section 15), and who has to be told.

use std::time::Duration;

use rsipstack::dialog::invite_dialog::InviteDialog;

use super::{BYE_WAIT, TRANSACTION_DRAIN};
use crate::CallEnd;
use crate::sip::transport::our_address::MovedCall;

/// How often a call that ended before its ACK looks whether the ACK has come.
const ACK_POLL: Duration = Duration::from_millis(20);

/// Why the call loop stops.
#[derive(Debug)]
pub(super) struct Finish {
    end: CallEnd,
    /// The far end does not know yet and has to be sent a BYE (RFC 3261 section 15.1.1).
    bye: bool,
}

impl Finish {
    /// We end the call.
    pub fn ours(end: CallEnd) -> Self {
        Self { end, bye: true }
    }

    /// The far end has ended the call.
    pub fn theirs(end: CallEnd) -> Self {
        Self { end, bye: false }
    }

    /// Tells the far end if it does not know yet; returns how the call ended. `moved` is the new
    /// address of the call, if it has one.
    pub async fn conclude(self, dialog: InviteDialog, moved: Option<MovedCall>) -> CallEnd {
        if self.bye {
            say_goodbye(dialog, moved).await;
        }
        self.end
    }
}

/// One step of a running call; an error means that the call is over.
pub(super) type Step<T = ()> = Result<T, Finish>;

/// Sends the BYE and waits a moment for its answer; a far end that is gone must not keep the
/// call on screen, so the BYE goes on being repeated in the background.
pub(super) async fn say_goodbye(dialog: InviteDialog, moved: Option<MovedCall>) {
    let bye = tokio::spawn(async move {
        let _moved = moved;
        until_confirmed(&dialog).await;
        if let Err(err) = dialog.hangup().await {
            tracing::warn!(%err, "BYE failed");
        }
    });
    if tokio::time::timeout(BYE_WAIT, bye).await.is_err() {
        tracing::warn!("no answer to the BYE yet");
    }
}

/// The side that has accepted a call must not send a BYE before the ACK has come, or before the 200
/// is given up (RFC 3261 section 15). Then the SIP stack ends the call itself.
async fn until_confirmed(dialog: &InviteDialog) {
    let confirmed = async {
        while dialog.state().waiting_ack() {
            tokio::time::sleep(ACK_POLL).await;
        }
    };
    if tokio::time::timeout(TRANSACTION_DRAIN, confirmed)
        .await
        .is_err()
    {
        tracing::warn!("the far end never confirmed the call");
    }
}
