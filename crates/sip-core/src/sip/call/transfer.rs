//! Call transfer (REFER and DTMF code, blind and attended) and `message/sipfrag` parsing.

use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{ReferTo, StatusCodeKind};
use rsipstack::transaction::key::TransactionRole;
use tokio::time::Instant;

use super::active::RunningCall;
use super::finish::{Finish, Step};
use super::helpers::{callee_uri, lock, sip_err};
use super::{Action, ReplacesInfo, TRANSFER_REPORT_WAIT};
use crate::error::{SipError, SipResult};
use crate::sip::message::phrase;
use crate::{CallEnd, CallEvent, TRANSFER_NUMBER_PLACEHOLDER, TransferMethod, TransferTarget};

/// Added to the reason of a failed attended transfer between calls on different servers: a PBX
/// seldom knows the calls of another one. The transfer is still tried, because two names may stand
/// for one server.
const OTHER_SERVER_HINT: &str = " (the two calls are on different servers)";

/// A REFER the PBX has not yet said the outcome of.
pub(super) struct PendingTransfer {
    target: TransferTarget,
    /// What to add to the reason if it fails.
    hint: &'static str,
    pub deadline: Instant,
}

impl PendingTransfer {
    fn new(target: TransferTarget, hint: &'static str) -> Self {
        Self {
            target,
            hint,
            deadline: Instant::now() + TRANSFER_REPORT_WAIT,
        }
    }
}

impl RunningCall {
    /// Transfers the call to a number the way the line is set up.
    pub(super) async fn transfer_to(&mut self, target: &str) -> Step {
        let target = target.trim();
        let refer_to = match self.params.transfer {
            _ if target.is_empty() => {
                Err(SipError::Sip("there is no number to transfer to".into()))
            }
            TransferMethod::Refer => callee_uri(&self.params, target).map(|uri| format!("<{uri}>")),
            TransferMethod::Dtmf => {
                if let Err(err) = self.dial_transfer_code(target).await? {
                    self.transfer_failed(&err, "");
                }
                return Ok(());
            }
        };
        let target = TransferTarget::Number(target.to_owned());
        self.refer(refer_to, target, "").await
    }

    /// Attended transfer (RFC 3891): sends REFER with `Replaces` pointing this dialog at
    /// `target_call_id`.
    pub(super) async fn transfer_to_call(&mut self, target_call_id: u64) -> Step {
        let info = lock(&self.hub.roster).replaces(target_call_id);
        let hint = match &info {
            Some(info) if info.server != self.server_host() => OTHER_SERVER_HINT,
            _ => "",
        };
        let refer_to = info
            .map(|info| replaces_refer_to(&info))
            .ok_or_else(|| SipError::Sip("the target call is no longer active".into()));
        self.refer(refer_to, TransferTarget::Call(target_call_id), hint)
            .await
    }

    async fn dial_transfer_code(&mut self, target: &str) -> Step<SipResult<()>> {
        // A DTMF code needs the extension only, not the host of an address-book entry.
        let extension = target.split('@').next().unwrap_or(target);
        let keys = self
            .params
            .transfer_dtmf
            .replace(TRANSFER_NUMBER_PLACEHOLDER, extension);
        if keys.trim().is_empty() {
            let err = SipError::Sip("the transfer DTMF code is empty".into());
            return Ok(Err(err));
        }
        for digit in keys.chars() {
            if let Err(err) = self.send_digit(digit).await? {
                return Ok(Err(err));
            }
        }
        Ok(Ok(()))
    }

    fn server_host(&self) -> String {
        self.params.server.host().to_string()
    }

    async fn refer(
        &mut self,
        refer_to: SipResult<String>,
        target: TransferTarget,
        hint: &'static str,
    ) -> Step {
        let refer_to = match refer_to {
            Ok(refer_to) => refer_to,
            Err(err) => {
                self.transfer_failed(&err, hint);
                return Ok(());
            }
        };
        // Known before the REFER goes out: the PBX may report the outcome before it answers.
        self.transfer = Some(PendingTransfer::new(target.clone(), hint));
        let request = Self::send_refer(self.dialog.clone(), refer_to);
        match self.wait(request).await? {
            Ok(()) => {
                if let Some(transfer) = &mut self.transfer {
                    transfer.deadline = Instant::now() + TRANSFER_REPORT_WAIT;
                    self.hub.emit(CallEvent::TransferProgress {
                        target,
                        status: None,
                    });
                }
            }
            Err(err) => {
                self.transfer = None;
                self.transfer_failed(&err, hint);
            }
        }
        Ok(())
    }

    async fn send_refer(dialog: InviteDialog, refer_to: String) -> SipResult<()> {
        let reply = dialog.refer(ReferTo::from(refer_to), None, None).await;
        match reply.map_err(sip_err)? {
            Some(resp) if resp.status_code.kind() == StatusCodeKind::Successful => Ok(()),
            Some(resp) => Err(SipError::Sip(format!(
                "transfer refused: {}",
                phrase(&resp.status_code)
            ))),
            None => Err(SipError::Sip("the call is not established yet".into())),
        }
    }

    fn transfer_failed(&self, err: &SipError, hint: &str) {
        tracing::warn!(%err, "transfer failed");
        self.hub.emit(CallEvent::Notice(format!("{err}{hint}")));
    }

    /// RFC 3515: the PBX reports how the transfer went in a sipfrag. Once it has taken the call
    /// over, we leave: both calls in an attended transfer, so that the other one does not resume.
    pub(super) fn on_transfer_report(&mut self, body: &[u8]) -> Step {
        let (Some(transfer), Some(status)) = (&self.transfer, sipfrag_status(body)) else {
            return Ok(());
        };
        match status {
            100..=199 => self.hub.emit(CallEvent::TransferProgress {
                target: transfer.target.clone(),
                status: Some(status),
            }),
            200..=299 => {
                if let TransferTarget::Call(target_call_id) = transfer.target {
                    lock(&self.hub.roster).apply(target_call_id, Action::HangUp);
                }
                return Err(Finish::ours(CallEnd::LocalHangup));
            }
            300.. => {
                let hint = transfer.hint;
                self.transfer = None;
                self.hub.emit(CallEvent::Notice(format!(
                    "transfer failed: {status}{hint}"
                )));
            }
            _ => {}
        }
        Ok(())
    }

    /// Dialog identifiers that let another call target this one via `Replaces`.
    pub(super) fn replaces_info(&self) -> Option<ReplacesInfo> {
        let dialog = &self.dialog;
        let did = dialog.id();
        let req = dialog.initial_request();
        let target_uri = match dialog.role() {
            TransactionRole::Client => req.to_header().ok().and_then(|h| h.uri().ok()),
            TransactionRole::Server => req.from_header().ok().and_then(|h| h.uri().ok()),
        }?
        .to_string();
        (!target_uri.is_empty()).then_some(ReplacesInfo {
            target_uri,
            call_id: did.call_id,
            local_tag: did.local_tag,
            remote_tag: did.remote_tag,
            server: self.server_host(),
        })
    }
}

/// Formats an RFC 3891 `Refer-To` URI with a percent-encoded `Replaces` header parameter.
pub(super) fn replaces_refer_to(info: &ReplacesInfo) -> String {
    let raw = format!(
        "{};to-tag={};from-tag={}",
        info.call_id, info.remote_tag, info.local_tag
    );
    let sep = if info.target_uri.contains('?') {
        '&'
    } else {
        '?'
    };
    format!("<{}{sep}Replaces={}>", info.target_uri, pct_encode(&raw))
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) fn sipfrag_status(body: &[u8]) -> Option<u16> {
    let text = String::from_utf8_lossy(body);
    let mut parts = text
        .trim_start()
        .strip_prefix("SIP/2.0")?
        .split_whitespace();
    parts.next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sip::tests::robustness::fuzz_text;

    #[test]
    fn mutated_reports_are_survived() {
        fuzz_text(&["SIP/2.0 200 OK\r\n"], |body| {
            std::hint::black_box(sipfrag_status(body.as_bytes()));
        });
    }

    #[test]
    fn replaces_refer_to_encodes_call_id_and_tags() {
        let info = ReplacesInfo {
            target_uri: String::from("sip:200@pbx.example"),
            call_id: String::from("abc@host"),
            local_tag: String::from("l1"),
            remote_tag: String::from("r2"),
            server: String::from("pbx.example"),
        };
        let refer = replaces_refer_to(&info);
        assert_eq!(
            refer,
            "<sip:200@pbx.example?Replaces=abc%40host%3Bto-tag%3Dr2%3Bfrom-tag%3Dl1>"
        );
    }
}
