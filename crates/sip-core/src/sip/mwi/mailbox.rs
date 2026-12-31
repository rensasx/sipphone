//! The mailbox of a line: the `message-summary` package (RFC 3842). Every line has this subscription,
//! so it also checks the way back from the PBX.

use std::sync::Arc;
use std::time::Duration;

use super::own_extension::OwnExtension;
use super::summary::parse_mwi_summary;
use crate::contract::{EventSender, tell};
use crate::sip::line::LineTable;
use crate::sip::subscription::{
    EventPackage, Next, NotifyBody, Signal, SoFar, Trouble, Unsupported,
};
use crate::{LineId, SipEvent};

const SUMMARY: &str = "application/simple-message-summary";

pub(super) struct Mailbox {
    pub line_id: LineId,
    pub target: String,
    pub events: EventSender,
    pub lines: LineTable,
}

/// The PBX has no mailbox for the line, or knows no mailboxes.
fn is_missing(status: u16) -> bool {
    matches!(status, 404 | 405 | 489 | 501 | 604)
}

impl EventPackage for Mailbox {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        "message-summary"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &[SUMMARY]
    }

    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let summary = notify.of_type(SUMMARY)?.and_then(parse_mwi_summary);
        let Some(mwi) = summary else {
            return Ok(Vec::new());
        };
        tracing::info!(
            line_id = %self.line_id,
            waiting = mwi.waiting,
            new = mwi.new_messages,
            old = mwi.old_messages,
            "MWI"
        );
        let event = SipEvent::Mwi {
            line_id: self.line_id,
            waiting: mwi.waiting,
            new_messages: mwi.new_messages,
            old_messages: mwi.old_messages,
        };
        tell(&self.events, event);
        Ok(vec![Signal::Known])
    }

    /// Without a mailbox the line is checked with its own extension.
    fn after(&self, trouble: &Trouble, _so_far: SoFar) -> Next {
        if let Trouble::Refused(failure) = trouble
            && let Some(status) = failure.status
        {
            if is_missing(status) {
                let package = OwnExtension {
                    line_id: self.line_id,
                    target: self.target.clone(),
                    lines: self.lines.clone(),
                };
                return Next::Instead {
                    package: Arc::new(package),
                    after: Duration::ZERO,
                };
            }
            self.lines.cannot_check(self.line_id);
        }
        trouble.usual()
    }
}
