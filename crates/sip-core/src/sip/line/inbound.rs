//! Whether the PBX gets through to each line. A registration proves only the way out; the way back
//! is proven by any request of the PBX that arrives, and disproven by a NOTIFY that had to come.

use std::net::IpAddr;

use rsipstack::transaction::transaction::Transaction;
use tokio::time::Instant;

use super::LineTable;
use crate::sip::transport::peer_ip_of;
use crate::{Inbound, LineId, SipEvent};

/// What is known of the way from the PBX to one line.
#[derive(Default)]
pub(super) struct WayBack {
    state: Inbound,
    heard: Option<Instant>,
}

impl LineTable {
    /// `find` says what is known now; the application hears of it when that is news.
    fn find_out(&self, line_id: LineId, find: impl FnOnce(&mut WayBack) -> Inbound) {
        let mut lines = self.lines();
        let way_back = &mut lines.entry(line_id).or_default().way_back;
        let state = find(way_back);
        if way_back.state == state {
            return;
        }
        way_back.state = state;
        if state == Inbound::Silent {
            tracing::warn!(%line_id, "the PBX does not get through to this line");
        } else {
            tracing::info!(%line_id, ?state, "way back from the PBX");
        }
        let event = SipEvent::Inbound {
            line_id,
            inbound: state,
        };
        // Still under the lock, or two tasks could tell their news in the wrong order.
        if self.0.events.send(event).is_err() {
            tracing::debug!("SIP event receiver is closed");
        }
    }

    /// The line connects anew: what was known about the old way no longer counts.
    pub fn check_way_back(&self, line_id: LineId) {
        self.find_out(line_id, |way_back| {
            way_back.heard = None;
            Inbound::Checking
        });
    }

    /// Something the PBX sent for this line has arrived.
    pub fn heard(&self, line_id: LineId) {
        self.find_out(line_id, |way_back| {
            way_back.heard = Some(Instant::now());
            Inbound::Confirmed
        });
    }

    /// Any request counts (OPTIONS, INVITE, NOTIFY, ...) if it names the line and comes from its PBX.
    pub fn heard_request(&self, tx: &Transaction) {
        if let Some((peer, auth)) = peer_ip_of(tx).zip(tx.original.uri.auth.as_ref()) {
            self.heard_from(peer, &auth.user);
        }
    }

    /// A PBX puts into its requests the user of one of our Contacts: the random one of the
    /// registration, or the user name, which the subscriptions and calls have there.
    pub(super) fn heard_from(&self, peer: IpAddr, user: &str) {
        for line in self.served_by(peer) {
            if line.contact_user == user || line.params.username == user {
                self.heard(line.id);
            }
        }
    }

    pub fn was_heard_since(&self, line_id: LineId, since: Instant) -> bool {
        self.lines()
            .get(&line_id)
            .and_then(|line| line.way_back.heard)
            .is_some_and(|heard| heard >= since)
    }

    pub fn is_silent(&self, line_id: LineId) -> bool {
        self.lines()
            .get(&line_id)
            .is_some_and(|line| line.way_back.state == Inbound::Silent)
    }

    /// The PBX had to send something and it did not arrive.
    pub fn missed(&self, line_id: LineId) {
        self.find_out(line_id, |_| Inbound::Silent);
    }

    /// The PBX offers nothing that would prove the way back; what is known already stays.
    pub fn cannot_check(&self, line_id: LineId) {
        self.find_out(line_id, |way_back| match way_back.state {
            Inbound::Checking => Inbound::Unverified,
            known => known,
        });
    }
}

#[cfg(test)]
mod tests;
