//! What everybody in the engine may know of a line, and the one place that holds it.

pub(super) mod exchange;
mod inbound;
pub(super) mod params;
pub(super) mod place;
mod server;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rsipstack::sip::HostWithPort;
use rsipstack::transaction::random_text;

use self::inbound::WayBack;
use self::params::LineParams;
use self::place::Place;
use super::transport::Peers;
use crate::config::NetworkBackend;
use crate::contract::EventSender;
use crate::{LineId, Transport};

/// Long enough that nobody can guess it.
const CONTACT_USER_LEN: usize = 24;

/// Everything the engine knows of its lines, shared by all that work for them. Its lock is never held
/// together with the one of the peers, nor over an `await`.
#[derive(Clone)]
pub(in crate::sip) struct LineTable(Arc<Shared>);

struct Shared {
    lines: Mutex<HashMap<LineId, Known>>,
    peers: Peers,
    events: EventSender,
    network: NetworkBackend,
}

struct Known {
    /// Its settings; `None` while it is not in use.
    settings: Option<Arc<LineParams>>,
    /// Where its server was found, and the settings that lead there.
    found: Option<(Place, Arc<LineParams>)>,
    /// Where the server sees the line (`received` and `rport` in its answers).
    public_address: Option<HostWithPort>,
    /// The user part of the registered `Contact`: random, so that only the PBX of the line can address a
    /// call to it. It stays the same while the engine runs, or a line that registers anew would leave
    /// its old registration behind.
    contact_user: String,
    way_back: WayBack,
}

impl Default for Known {
    fn default() -> Self {
        Self {
            settings: None,
            found: None,
            public_address: None,
            contact_user: random_text(CONTACT_USER_LEN),
            way_back: WayBack::default(),
        }
    }
}

/// A line in use, as somebody who looks for the line of a request has to know it.
pub(in crate::sip) struct ServedLine {
    pub id: LineId,
    pub params: Arc<LineParams>,
    pub contact_user: String,
}

impl LineTable {
    pub fn new(peers: Peers, events: EventSender, network: NetworkBackend) -> Self {
        Self(Arc::new(Shared {
            lines: Mutex::default(),
            peers,
            events,
            network,
        }))
    }

    /// The network that all lines share.
    pub fn network(&self) -> &NetworkBackend {
        &self.0.network
    }

    fn lines(&self) -> MutexGuard<'_, HashMap<LineId, Known>> {
        self.0.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The line starts with these settings or goes on with them; they may name another server.
    pub fn starts(&self, params: Arc<LineParams>) {
        let line_id = params.line_id;
        let mut lines = self.lines();
        let line = lines.entry(line_id).or_default();
        line.settings = Some(params);
        line.found = None;
        drop(lines);
        self.0.peers.choose_anew(line_id);
    }

    /// The line is not in use any more: nobody may send requests to it. Its `Contact` stays for the
    /// next time, and the servers that may ask for its password stay for the calls that still run.
    pub fn stopped(&self, line_id: LineId) {
        if let Some(line) = self.lines().get_mut(&line_id) {
            line.settings = None;
            line.found = None;
            line.public_address = None;
            line.way_back = WayBack::default();
        }
        self.distrust(line_id);
    }

    /// The server of the line with these `settings` is at `place`; returns whether that is another place
    /// than its requests went to so far. Settings that have been replaced do not count any more.
    pub fn found(
        &self,
        settings: &Arc<LineParams>,
        place: &Place,
        in_use: &Arc<LineParams>,
    ) -> bool {
        let mut lines = self.lines();
        let line = lines.get_mut(&settings.line_id);
        let Some(line) = line.filter(|line| {
            let current = line.settings.as_ref();
            current.is_some_and(|current| Arc::ptr_eq(current, settings))
        }) else {
            return false;
        };
        let old = line.found.replace((place.clone(), Arc::clone(in_use)));
        match old {
            Some((old, _)) => old != *place,
            None => *place != Place::usual(&settings.hop, settings.transport),
        }
    }

    /// `params` with the way that the line has found to its server; `None` while nobody knows one.
    pub fn found_way(&self, params: &LineParams) -> Option<LineParams> {
        let lines = self.lines();
        let found = lines
            .get(&params.line_id)
            .and_then(|line| line.found.as_ref());
        match found {
            Some((place, _)) => Some(params.at(place)),
            None => (params.transport != Transport::Auto).then(|| params.clone()),
        }
    }

    /// The same for what cannot wait: UDP is what a SIP URI stands for when nothing tells more
    /// (RFC 3263 section 4.1).
    pub fn way_now(&self, params: &LineParams) -> LineParams {
        let usual = || params.at(&Place::usual(&params.hop, Transport::Udp));
        self.found_way(params).unwrap_or_else(usual)
    }

    /// The line registers at `server` from now on: its own requests go there, and it may send some.
    pub fn use_server(&self, line_id: LineId, server: SocketAddr) {
        self.0.peers.use_server(line_id, server);
    }

    /// `ip` is a server of the line, and may send requests to it.
    pub fn trust(&self, line_id: LineId, ip: IpAddr) {
        self.0.peers.trust(line_id, ip);
    }

    /// `ip` is a server of the line that we send a request to.
    pub fn add_server(&self, line_id: LineId, ip: IpAddr) {
        self.0.peers.add_server(line_id, ip);
    }

    /// Nobody may send requests to the line until it has a server again.
    pub fn distrust(&self, line_id: LineId) {
        self.0.peers.forget(line_id);
    }

    /// The server that the line is registered at, or tries to be.
    pub fn registrar(&self, line_id: LineId) -> Option<SocketAddr> {
        self.0.peers.in_use(line_id)
    }

    /// Whether `ip` may send requests to `line_id`.
    pub fn is_trusted_by(&self, line_id: LineId, ip: IpAddr) -> bool {
        self.0.peers.is_trusted_by(line_id, ip)
    }

    /// Whether `ip` may send requests to any line.
    pub fn is_trusted(&self, ip: IpAddr) -> bool {
        self.0.peers.is_trusted(ip)
    }

    pub fn public_address(&self, line_id: LineId) -> Option<HostWithPort> {
        self.lines().get(&line_id)?.public_address.clone()
    }

    /// The server sees the line at `address`.
    pub fn seen_at(&self, line_id: LineId, address: HostWithPort) {
        self.lines().entry(line_id).or_default().public_address = Some(address);
    }

    pub fn forget_public_address(&self, line_id: LineId) {
        if let Some(line) = self.lines().get_mut(&line_id) {
            line.public_address = None;
        }
    }

    /// The network is another one: no server sees any line where it was.
    pub fn forget_public_addresses(&self) {
        for line in self.lines().values_mut() {
            line.public_address = None;
        }
    }

    pub fn contact_user(&self, line_id: LineId) -> String {
        let mut lines = self.lines();
        lines.entry(line_id).or_default().contact_user.clone()
    }

    /// The lines in use that `ip` may send requests to.
    pub fn served_by(&self, ip: IpAddr) -> Vec<ServedLine> {
        let in_use = |(id, line): (&LineId, &Known)| {
            Some(ServedLine {
                id: *id,
                params: Arc::clone(match &line.found {
                    Some((_, params)) => params,
                    None => line.settings.as_ref()?,
                }),
                contact_user: line.contact_user.clone(),
            })
        };
        let mut lines: Vec<ServedLine> = self.lines().iter().filter_map(in_use).collect();
        lines.retain(|line| self.0.peers.is_trusted_by(line.id, ip));
        lines
    }
}

#[cfg(test)]
mod tests;
