//! Whether an extension can be reached and wants to be: the `presence` package (RFC 3856) with PIDF documents
//! (RFC 3863).

use super::pidf::{self, Told};
use crate::contract::{EventSender, tell};
use crate::sip::subscription::{EventPackage, NotifyBody, Signal, Unsupported};
use crate::{LineId, SipEvent};

const PIDF: &str = "application/pidf+xml";

/// Says nothing when it gets no state: a PBX without presence must not blank the lamp.
pub(super) struct Reachability {
    pub line_id: LineId,
    pub target: String,
    pub events: EventSender,
}

impl EventPackage for Reachability {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        "presence"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &[PIDF]
    }

    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let Some(body) = notify.of_type(PIDF)? else {
            return Ok(Vec::new());
        };
        let Told { reach, status } = pidf::read(body);
        tracing::info!(target = %self.target, ?reach, "BLF reachability");
        let event = SipEvent::Reachability {
            line_id: self.line_id,
            target: self.target.clone(),
            reach,
            status,
        };
        tell(&self.events, event);
        Ok(vec![Signal::Known])
    }
}
