//! The addresses of each line's servers: who may send us requests, and who may get a digest of the
//! password.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::LineId;

type Addresses = Mutex<HashMap<LineId, HashSet<IpAddr>>>;

#[derive(Default)]
struct Tables {
    /// Who may send requests to a line; forgotten together with the line.
    senders: Addresses,
    /// Where the password of a line may be used. They outlive the line: its calls may still run,
    /// and their BYE has to answer a challenge too.
    servers: Addresses,
    /// The server that each line is registered at, or tries to be.
    in_use: Mutex<HashMap<LineId, SocketAddr>>,
}

/// What the transport asks about every packet and every request. It can only read.
#[derive(Clone)]
pub(in crate::sip) struct TrustedPeers(Arc<Tables>);

/// The one that writes: `LineTable` takes it over, and it cannot be copied. Only addresses that the
/// settings of a line lead to belong here, never one that a message has named.
pub(in crate::sip) struct Peers(TrustedPeers);

impl Default for Peers {
    fn default() -> Self {
        Self(TrustedPeers(Arc::default()))
    }
}

/// It reads as well.
impl Deref for Peers {
    type Target = TrustedPeers;

    fn deref(&self) -> &TrustedPeers {
        &self.0
    }
}

fn lock<T>(table: &Mutex<T>) -> MutexGuard<'_, T> {
    table.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Peers {
    pub fn view(&self) -> TrustedPeers {
        self.0.clone()
    }

    /// `ip` is a server of the line, and may send requests to it.
    pub fn trust(&self, line_id: LineId, ip: IpAddr) {
        lock(&self.0.0.senders)
            .entry(line_id)
            .or_default()
            .insert(ip);
        self.add_server(line_id, ip);
    }

    /// `ip` is a server of the line that we send a request to.
    pub fn add_server(&self, line_id: LineId, ip: IpAddr) {
        lock(&self.0.0.servers)
            .entry(line_id)
            .or_default()
            .insert(ip);
    }

    /// The line registers at `server` from now on: its own requests go there, and it may send some.
    pub fn use_server(&self, line_id: LineId, server: SocketAddr) {
        lock(&self.0.0.in_use).insert(line_id, server);
        self.trust(line_id, server.ip());
    }

    /// The settings of the line may name another server now.
    pub fn choose_anew(&self, line_id: LineId) {
        lock(&self.0.0.in_use).remove(&line_id);
    }

    /// The line is gone: nobody may send requests to it any more.
    pub fn forget(&self, line_id: LineId) {
        lock(&self.0.0.senders).remove(&line_id);
        self.choose_anew(line_id);
    }
}

impl TrustedPeers {
    pub fn in_use(&self, line_id: LineId) -> Option<SocketAddr> {
        lock(&self.0.in_use).get(&line_id).copied()
    }

    /// Whether `ip` may send requests to `line_id`.
    pub fn is_trusted_by(&self, line_id: LineId, ip: IpAddr) -> bool {
        lock(&self.0.senders)
            .get(&line_id)
            .is_some_and(|set| set.contains(&ip))
    }

    /// Whether `ip` may send requests to any line.
    pub fn is_trusted(&self, ip: IpAddr) -> bool {
        lock(&self.0.senders).values().any(|set| set.contains(&ip))
    }

    /// Where a line that knows a server at `ip` uses it now, when that is another address: one name may
    /// stand for an IPv4 and an IPv6 one.
    pub fn moved_from(&self, ip: IpAddr) -> Option<IpAddr> {
        let (servers, in_use) = (lock(&self.0.servers), lock(&self.0.in_use));
        let moved = in_use.iter().find(|(line, now)| {
            now.ip() != ip && servers.get(line).is_some_and(|known| known.contains(&ip))
        });
        moved.map(|(_, now)| now.ip())
    }

    /// All servers of the lines that use the one at `ip`, as one name may stand for several; none
    /// when no line uses it.
    pub fn servers_beside(&self, ip: IpAddr) -> HashSet<IpAddr> {
        let servers = lock(&self.0.servers);
        let of_lines = servers.values().filter(|set| set.contains(&ip));
        of_lines.flatten().copied().collect()
    }
}

#[cfg(test)]
mod tests;
