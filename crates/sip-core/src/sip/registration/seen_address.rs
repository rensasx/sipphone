//! The address the server sees a line at: `received` and `rport` in the `Via` of its answers (RFC 3581
//! section 4). Behind a NAT it can change while ours stays the same: the router got another address, or
//! forgot the way through it. Over UDP nothing else tells.

use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{HostWithPort, Response};
use rsipstack::transport::connection::SipConnection;

use crate::LineId;
use crate::sip::line::LineTable;

/// Where an answer says that our request came from; `None` when the server does not tell.
pub(super) fn seen_in(answer: &Response) -> Option<HostWithPort> {
    answer.via_received()?;
    let via = answer.via_header().ok()?;
    // Read like `rsipstack` reads the answer to a REGISTER, or the two could never be the same.
    let (_, seen) = SipConnection::parse_target_from_via(via).ok()?;
    Some(seen)
}

/// The address of one line, as its server last saw it.
pub(super) struct SeenAddress {
    line_id: LineId,
    /// Where the calls and the subscriptions of the line look it up.
    lines: LineTable,
    /// From the last REGISTER.
    known: Option<HostWithPort>,
    /// From an answer to OPTIONS that made the line register again.
    claimed: Option<HostWithPort>,
    /// The last REGISTER was sent only to correct the one before it.
    correcting: bool,
}

impl SeenAddress {
    pub fn new(line_id: LineId, lines: LineTable) -> Self {
        Self {
            line_id,
            lines,
            known: None,
            claimed: None,
            correcting: false,
        }
    }

    /// Whether `seen` is a reason to register again. A server that shows OPTIONS another address than
    /// REGISTER gets one more REGISTER, not one for every question.
    pub fn is_news(&self, seen: &HostWithPort) -> bool {
        self.known.is_some() && ![&self.known, &self.claimed].contains(&&Some(seen.clone()))
    }

    /// The line registers again because of this address.
    pub fn claim(&mut self, seen: HostWithPort) {
        self.claimed = Some(seen);
    }

    /// Keeps what the answer to a REGISTER showed; returns whether the line has moved.
    pub fn learn(&mut self, seen: HostWithPort) -> bool {
        self.lines.seen_at(self.line_id, seen.clone());
        let old = self.known.replace(seen);
        let moved = old.is_some() && old != self.known;
        if moved {
            self.claimed = None;
        }
        moved
    }

    /// Whether the REGISTER that was just accepted has to go out once more, because its `Contact` had
    /// `sent` and the server would call us there. Only once: some NATs show another address every time.
    pub fn needs_correction(&mut self, sent: Option<&HostWithPort>) -> bool {
        let wrong = self.known.is_some() && sent.is_some() && sent != self.known.as_ref();
        self.correcting = wrong && !self.correcting;
        self.correcting
    }

    /// The way it was learned on is gone.
    pub fn forget(&mut self) {
        self.known = None;
        self.claimed = None;
        self.lines.forget_public_address(self.line_id);
    }
}

#[cfg(test)]
mod tests;
