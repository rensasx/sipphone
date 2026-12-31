//! Our own address changes during a call: the device is in another network, or the TURN server has
//! taken back what it had lent. The far end is told with a re-INVITE.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use super::active::RunningCall;
use super::finish::Step;
use super::helpers::{bind_rtp, sip_err};
use super::nat_servers::Found;
use super::port::{describe_address, in_ipv4};
use crate::error::SipResult;
use crate::media::nat::lease::Lease;

/// When a TURN server that had no new address for us is asked again; twice as long each time, up to
/// the longest. A server that has restarted is back soon.
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The attempts to replace a lost address on the TURN server.
#[derive(Debug, Clone, Copy)]
pub(super) struct Retry {
    at: Instant,
    wait: Duration,
}

impl Retry {
    fn next(before: Option<Self>) -> Self {
        let wait = before.map_or(FIRST_RETRY, |before| (before.wait * 2).min(LAST_RETRY));
        Self {
            at: Instant::now() + wait,
            wait,
        }
    }
}

/// What the servers for NAT say about our socket now.
struct Learned {
    public: Option<SocketAddr>,
    lease: Option<Lease>,
}

impl RunningCall {
    /// Opens a socket of the other IP version for the audio. What the far end has told about itself is
    /// reached at once if a NAT64 leads there, else after its answer to our re-INVITE.
    async fn change_socket(&mut self, ip: IpAddr) -> SipResult<()> {
        let socket = bind_rtp(ip).await?;
        self.local = (ip, socket.local_addr().map_err(sip_err)?.port()).into();
        self.session.replace_socket(socket);
        self.hub.translate(&mut self.remote);
        let remote = SocketAddr::new(self.remote.addr, self.remote.port);
        if !remote.ip().is_unspecified() {
            self.session.set_remote(remote, self.remote.dtmf());
        }
        Ok(())
    }

    /// The line reached its server again. If our address has changed, a re-INVITE tells the far
    /// end where to send its requests (the Contact, RFC 3261 section 14.1) and its audio (RFC 3264
    /// section 8.3.1) from now on.
    pub(super) async fn relocate(&mut self) -> Step {
        // The line may have found its server over another transport.
        self.params = Arc::new(self.hub.lines.way_now(&self.params));
        let (hub, params) = (self.hub.clone(), Arc::clone(&self.params));
        let hop = self.wait(async move { hub.first_hop(&params).await });
        let (_, ip, host) = match hop.await? {
            Ok(hop) => hop,
            Err(err) => {
                tracing::warn!(%err, "cannot tell whether the call has moved");
                return Ok(());
            }
        };
        let contact = self.hub.call_contact(&self.params, host);
        if ip == self.local.ip() && Some(&contact) == self.contact.as_ref() {
            return Ok(());
        }
        tracing::info!(%ip, "the call moves to our new address");
        if ip.is_ipv4() == self.local.is_ipv4() {
            self.local.set_ip(ip);
        } else if let Err(err) = self.change_socket(ip).await {
            tracing::warn!(%err, "the call cannot move to a network with another IP version");
            return Ok(());
        }
        let learned = self.ask_nat_servers().await?;
        self.go_on_at(learned);
        // The old entry goes first: it is under the same key.
        self.moved = None;
        let ours = &self.hub.our_address;
        self.moved = Some(ours.move_call(self.dialog.id(), contact.clone()));
        self.contact = Some(contact);
        self.offer().await?;
        // The far end gets the full silence limit to find us.
        self.quiet_since = Instant::now();
        Ok(())
    }

    async fn ask_nat_servers(&mut self) -> Step<Learned> {
        let (hub, params) = (self.hub.clone(), Arc::clone(&self.params));
        let ip = self.local.ip();
        let finding = async move { hub.nat.find(hub.lines.network(), &params, ip).await };
        let Found { stun, turn } = self.wait(finding).await?;
        let turn = turn.filter(|_| self.local_sdp.ice.is_some());
        let asking = stun.map(|stun| self.session.public_address(stun));
        let hub = self.hub.clone();
        let learning = async move {
            let asking = async { asking?.await };
            tokio::join!(hub.nat.lease(turn), hub.nat.public_address(stun, asking))
        };
        let (lease, public) = self.wait(learning).await?;
        let lease = lease.unwrap_or_else(|why| {
            self.hub.tell_turn_refusal(&why);
            None
        });
        Ok(Learned { public, lease })
    }

    /// Our next offer names these addresses, and the ICE checks start anew.
    fn go_on_at(&mut self, Learned { public, lease }: Learned) {
        let seen = self.hub.lines.public_address(self.params.line_id);
        let public = public.or_else(|| in_ipv4(seen, self.local));
        let relayed = lease.as_ref().map_or(&[][..], Lease::addresses);
        let with_ice = self.local_sdp.ice.is_some();
        describe_address(&mut self.local_sdp, self.local, public, relayed, with_ice);
        self.ice_offered = self.local_sdp.ice.is_some();
        self.relay_retry = None;
        self.session.set_lease(lease);
    }

    /// The TURN server may forget us in the middle of a call: it has restarted, or the connection to
    /// it has broken. Then another address is asked for at once, and the ICE checks start anew with
    /// it (RFC 8656 section 5, 437; RFC 8839 section 4.4.1.1.1).
    pub(super) async fn keep_relay(&mut self) -> Step {
        if !self.session.has_lost_relay() {
            return Ok(());
        }
        let ours = self.local_sdp.ice.as_mut();
        let pair = ours
            .as_ref()
            .and_then(|ours| self.session.selected_pair(ours));
        if pair.is_some_and(|pair| !pair.is_relayed()) {
            // The audio goes another way, so the call is left in peace.
            if let Some(ours) = ours {
                ours.forget_relayed();
            }
            self.session.set_lease(None);
            return Ok(());
        }
        if self
            .relay_retry
            .is_some_and(|retry| Instant::now() < retry.at)
        {
            return Ok(());
        }
        // The call has no other way, so it asks also those that were silent a moment ago.
        self.hub.nat.forget_silence();
        let learned = self.ask_nat_servers().await?;
        if learned.lease.is_none() {
            self.relay_retry = Some(Retry::next(self.relay_retry));
            return Ok(());
        }
        tracing::info!("the call goes on over a new address on the TURN server");
        self.go_on_at(learned);
        self.offer().await
    }
}
