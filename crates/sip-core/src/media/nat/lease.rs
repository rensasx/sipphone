//! Finds a TURN server that lends us an address, and keeps the address as long as it is wanted. What
//! to do with every kind of refusal is in RFC 8656 section 7.4.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::time::{Instant, sleep_until};

use super::carrier::{Carrier, Way};
use super::rests::{Asked, CLOSED_WAY, Reason, Rests, SILENCE};
use super::turn::{Account, End, Relay};

/// How long a call waits for an address at most, however many servers there are to ask. Without one
/// it can do as before.
const LEASE_WAIT: Duration = Duration::from_secs(3);
/// How long a server may say nothing at all before the next one is asked. The first request has been
/// repeated by then.
const FIRST_SIGN: Duration = Duration::from_secs(1);
/// How many ports of ours are tried when the server takes one for somebody else's, and how long it
/// then rests (RFC 8656 section 7.4, 437).
const PORTS: usize = 3;
const MISMATCH_REST: Duration = Duration::from_secs(120);
/// The rest of a server without free addresses (RFC 8656 section 7.4, 486 and 508).
const FULL_REST: Duration = Duration::from_secs(60);
/// The rest of a server that refuses us, unless we ask as somebody else.
const REFUSAL_REST: Duration = Duration::from_secs(300);
/// The server has IPv6 addresses, only none is free (RFC 8656 section 7.3).
const NO_CAPACITY: u16 = 508;

/// One server and the way to it.
#[derive(Clone)]
pub struct Target {
    pub address: SocketAddr,
    pub way: Way,
}

/// Which servers may be asked, the best first, and as whom.
#[derive(Clone)]
pub struct TurnServer {
    pub targets: Vec<Target>,
    pub account: Account,
}

/// Our addresses on a TURN server and the way to it. Dropping it gives them back.
pub struct Lease {
    relay: Relay,
    carrier: Carrier,
    server: SocketAddr,
}

impl Target {
    fn asked(&self, account: &Account) -> Asked {
        Asked {
            address: self.address,
            way: self.way.name(),
            user: account.username().to_owned(),
        }
    }

    /// The server that this one sends us to: over the same kind of connection, and with the name for
    /// its certificate if it has one of its own (RFC 8489 section 10).
    fn sent_on(self, server: SocketAddr, domain: Option<String>) -> Self {
        let way = match (self.way, domain) {
            (Way::Tls(config, _), Some(domain)) => Way::Tls(config, domain),
            (way, _) => way,
        };
        Self {
            address: server,
            way,
        }
    }
}

/// Leaves the server alone for as long as its answer asks for.
fn let_rest(rests: &Rests, asked: &Asked, end: &End) {
    let (reason, time) = match end {
        End::Silent => (Reason::Silent, SILENCE),
        End::InUse => (Reason::Refused, MISMATCH_REST),
        End::Full => (Reason::Refused, FULL_REST),
        End::Refused(_) => (Reason::Refused, REFUSAL_REST),
        End::Redirected { .. } | End::Lost(_) | End::Resting => return,
    };
    rests.begin(asked.clone(), reason, time);
}

impl Lease {
    /// Asks one server after the other. The error is the last one's.
    pub async fn open(server: TurnServer, rests: &Rests) -> Result<Self, End> {
        let until = Instant::now() + LEASE_WAIT;
        let mut ahead = VecDeque::from(server.targets);
        let mut before: Vec<Asked> = Vec::new();
        let mut silent = Vec::new();
        let mut why = End::Resting;
        while let Some(target) = ahead.pop_front().filter(|_| Instant::now() < until) {
            let asked = target.asked(&server.account);
            // Two servers may send us to each other.
            if before.contains(&asked) {
                continue;
            }
            if rests.has(&asked) {
                silent.extend(rests.was_silent_once(&asked).then_some(asked));
                continue;
            }
            before.push(asked.clone());
            let with_ipv6 = !rests.has_no_ipv6(&asked);
            let end = match Self::ask(&target, &server.account, with_ipv6, until).await {
                Ok(lease) => {
                    lease.note_missing_ipv6(rests, asked);
                    for asked in silent {
                        rests.begin(asked, Reason::Silent, CLOSED_WAY);
                    }
                    return Ok(lease);
                }
                Err(end) => end,
            };
            tracing::info!(server = %asked.address, way = asked.way, %end, "no address from a TURN server");
            let_rest(rests, &asked, &end);
            match &end {
                End::Silent => silent.push(asked),
                End::Redirected { server, domain } => {
                    ahead.push_front(target.sent_on(*server, domain.clone()));
                }
                _ => {}
            }
            why = end;
        }
        Err(why)
    }

    async fn ask(
        target: &Target,
        account: &Account,
        with_ipv6: bool,
        until: Instant,
    ) -> Result<Self, End> {
        for _ in 0..PORTS {
            match Self::ask_from_new_port(target, account, with_ipv6, until).await {
                Err(End::InUse) => {}
                other => return other,
            }
        }
        Err(End::InUse)
    }

    async fn ask_from_new_port(
        target: &Target,
        account: &Account,
        with_ipv6: bool,
        until: Instant,
    ) -> Result<Self, End> {
        let first_sign = until.min(Instant::now() + FIRST_SIGN);
        let carrier = Carrier::connect(&target.way, target.address, first_sign, until).await;
        let carrier = carrier.map_err(|err| Self::unreachable(&err))?;
        let refused = |err: crate::SipError| End::Refused(err.to_string());
        let reliable = carrier.is_reliable();
        let now = std::time::Instant::now();
        let mut lease = Self {
            relay: Relay::new(account.clone(), reliable, with_ipv6, now).map_err(refused)?,
            carrier,
            server: target.address,
        };
        loop {
            lease.advance().await;
            if let Some(end) = lease.relay.end() {
                return Err(end.clone());
            }
            if !lease.addresses().is_empty() {
                return Ok(lease);
            }
            // Over a connection the server has shown that it is there.
            let has_sign = reliable || lease.relay.has_heard();
            let patience = if has_sign { until } else { first_sign };
            if Instant::now() >= patience {
                return Err(End::Silent);
            }
            let due = lease.relay.due().map_or(patience, Instant::from_std);
            tokio::select! {
                message = lease.receive() => {
                    lease.read(message.as_deref());
                }
                () = sleep_until(due.min(patience)) => {}
            }
        }
    }

    /// Why there is no connection. A wrong certificate stays wrong.
    fn unreachable(err: &io::Error) -> End {
        match err.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => {
                End::Refused(format!("TLS: {err}"))
            }
            _ => {
                tracing::debug!(%err, "a TURN server is out of reach");
                End::Silent
            }
        }
    }

    fn note_missing_ipv6(&self, rests: &Rests, asked: Asked) {
        let Some(code) = self.relay.no_ipv6() else {
            return;
        };
        let time = if code == NO_CAPACITY {
            FULL_REST
        } else {
            REFUSAL_REST
        };
        rests.begin(asked, Reason::NoIpv6, time);
    }

    /// Our addresses on the server; none any more when they are lost.
    pub fn addresses(&self) -> &[SocketAddr] {
        self.relay.addresses()
    }

    pub fn is_lost(&self) -> bool {
        self.relay.end().is_some()
    }

    /// The next message of the server, for `read`; never when the addresses are lost.
    pub async fn receive(&self) -> io::Result<Vec<u8>> {
        if self.is_lost() {
            return std::future::pending().await;
        }
        self.carrier.receive().await
    }

    /// Takes what `receive` has brought; returns what the far end has sent, and from where.
    pub fn read<'a>(
        &mut self,
        message: Result<&'a [u8], &io::Error>,
    ) -> Option<(SocketAddr, &'a [u8])> {
        let was_open = !self.addresses().is_empty();
        let read = match message {
            Ok(message) => self.relay.receive(message, std::time::Instant::now()),
            Err(err) => {
                self.relay.cut(&err.to_string());
                Ok(None)
            }
        };
        self.note_end(was_open);
        read.unwrap_or_else(|err| {
            tracing::warn!(%err, "cannot go on with the TURN server");
            None
        })
    }

    pub async fn send(&mut self, data: &[u8], to: SocketAddr) -> io::Result<()> {
        let sent = self.relay.send(data, to, std::time::Instant::now());
        sent.map_err(io::Error::other)?;
        self.send_due().await
    }

    /// Does what the relay has to do now.
    pub async fn advance(&mut self) {
        if let Err(err) = self.send_due().await {
            tracing::debug!(%err, "the TURN server was not reached");
        }
    }

    async fn send_due(&mut self) -> io::Result<()> {
        let was_open = !self.addresses().is_empty();
        let messages = self.relay.advance(std::time::Instant::now());
        self.note_end(was_open);
        let mut result = Ok(());
        for message in messages.map_err(io::Error::other)? {
            result = result.and(self.carrier.send(message).await);
        }
        result
    }

    /// When `advance` has something to do.
    pub fn due(&self) -> Option<std::time::Instant> {
        self.relay.due()
    }

    fn note_end(&self, was_open: bool) {
        if let Some(end) = self.relay.end().filter(|_| was_open) {
            tracing::warn!(server = %self.server, %end, "the address on the TURN server is lost");
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(goodbye) = self.relay.release() else {
            return;
        };
        // Said once: if it is lost, the server lets the address go when its time is up.
        if let Err(err) = self.carrier.send_last(goodbye) {
            tracing::debug!(%err, "the TURN server was not told that we are done");
        }
    }
}

#[cfg(test)]
mod tests;
