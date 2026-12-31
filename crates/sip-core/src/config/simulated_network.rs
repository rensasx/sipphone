//! A network that changes while the engine runs: it has IPv4, IPv6 or both, and maybe a NAT64.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use hickory_resolver::proto::rr::{RData, RecordType};

/// What the device is connected to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ipv4,
    Both,
    /// IPv6 only. The address is the one that its DNS gives to the name with IPv4 only.
    Nat64(Ipv6Addr),
    /// IPv6 only, and nothing leads to IPv4.
    Ipv6,
    Nothing,
}

/// The NAT64 of a network whose far ends live on this device: `::ffff:127.0.0.1` stands for the IPv4
/// address `127.0.0.1`, and the OS itself does the translation. Not on Windows, where an IPv6 socket
/// reaches no IPv4.
pub(crate) const TRANSLATED_BY_OS: Kind =
    Kind::Nat64(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0xc000, 0xaa));

#[derive(Debug)]
pub struct SimulatedNetwork {
    kind: Mutex<Kind>,
    /// What its DNS says, by name.
    records: Mutex<Vec<(String, RData)>>,
}

impl SimulatedNetwork {
    pub(crate) fn new(kind: Kind) -> Arc<Self> {
        Arc::new(Self {
            kind: Mutex::new(kind),
            records: Mutex::default(),
        })
    }

    /// The device is in another network from now on.
    pub(crate) fn become_a(&self, kind: Kind) {
        *self.kind.lock().expect("network") = kind;
    }

    fn kind(&self) -> Kind {
        *self.kind.lock().expect("network")
    }

    pub(crate) fn local_ip_toward(&self, peer: SocketAddr) -> io::Result<IpAddr> {
        match (self.kind(), peer) {
            (Kind::Ipv4 | Kind::Both, SocketAddr::V4(_)) => Ok(Ipv4Addr::LOCALHOST.into()),
            (Kind::Ipv6 | Kind::Both | Kind::Nat64(_), SocketAddr::V6(_)) => {
                Ok(Ipv6Addr::LOCALHOST.into())
            }
            _ => Err(io::ErrorKind::NetworkUnreachable.into()),
        }
    }

    pub(crate) fn nat64_answer(&self) -> Option<Ipv6Addr> {
        match self.kind() {
            Kind::Nat64(answer) => Some(answer),
            _ => None,
        }
    }

    /// Its DNS says this of `name` too.
    pub(crate) fn announce(&self, name: &str, data: RData) {
        let mut records = self.records.lock().expect("records");
        records.push((name.to_owned(), data));
    }

    pub(crate) fn dns_answer(&self, name: &str, kind: RecordType) -> Vec<RData> {
        let records = self.records.lock().expect("records");
        let wanted = records.iter().filter(|(of, data)| {
            of.eq_ignore_ascii_case(name.trim_end_matches('.')) && data.record_type() == kind
        });
        wanted.map(|(_, data)| data.clone()).collect()
    }
}
