//! The mailbox of each line (RFC 3842): one subscription from the first REGISTER that the PBX takes until
//! the registration ends.

mod mailbox;
mod own_extension;
pub(super) mod summary;

use std::sync::Arc;

use rsipstack::platform::CancellationToken;

use super::line::params::LineParams;
use super::subscription::{EventPackage, PerLine, SubscriptionContext};
use crate::LineId;
use crate::contract::EventSender;
use mailbox::Mailbox;

/// The mailbox subscriptions of the registered lines.
pub(super) struct Mailboxes {
    lines: PerLine,
    events: EventSender,
}

impl Mailboxes {
    pub fn new(ctx: SubscriptionContext, events: EventSender) -> Self {
        Self {
            lines: PerLine::new(ctx),
            events,
        }
    }

    pub fn start(&mut self, params: &Arc<LineParams>, registration: &CancellationToken) {
        self.lines.start(params, registration, self.package(params));
    }

    /// The mailbox of the line's own user.
    pub(in crate::sip) fn package(&self, params: &LineParams) -> Arc<dyn EventPackage> {
        let host = &params.server.host_with_port.host;
        Arc::new(Mailbox {
            line_id: params.line_id,
            target: format!("{}@{host}", params.username),
            events: self.events.clone(),
            lines: self.lines.ctx.lines.clone(),
        })
    }

    /// Subscribes again at once, which tells the PBX our present address.
    pub fn refresh(&self, line_id: LineId) {
        self.lines.refresh(line_id);
    }

    /// The line is not in use any more.
    pub fn stop(&mut self, line_id: LineId) {
        self.lines.stop(line_id);
    }
}

#[cfg(test)]
mod tests;
