//! A TURN server for the tests: what RFC 8656 asks of one, and no more. It believes only its one user,
//! forgets what is not renewed in time, and lets in only whom it was asked to.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use md5::{Digest, Md5};
use sha2::Sha256;

use super::message::{Id, Message, Proof, message, push_address, push_attribute, sign};
use super::turn::Account;

mod running;

pub use running::{Front, RunningTurn};

pub const USER: &str = "alice";
pub const PASSWORD: &str = "relay-pass";
const REALM: &str = "relay.example";

pub const ALLOCATE: u16 = 0x0003;
pub const REFRESH: u16 = 0x0004;
pub const CHANNEL_BIND: u16 = 0x0009;
const PERMISSION_LIFETIME: Duration = Duration::from_secs(300);
const CHANNEL_LIFETIME: Duration = Duration::from_secs(600);

pub fn account() -> Account {
    Account::new(USER, PASSWORD).expect("a user name")
}

pub fn key() -> [u8; 16] {
    Md5::digest(format!("{USER}:{REALM}:{PASSWORD}")).into()
}

/// SHA-256 first, then MD5.
const ALGORITHMS: [u8; 8] = [0, 2, 0, 0, 0, 1, 0, 0];

pub fn modern_key() -> Vec<u8> {
    Sha256::digest(format!("{USER}:{REALM}:{PASSWORD}")).to_vec()
}

fn push_plain_address(out: &mut Vec<u8>, kind: u16, address: SocketAddr) {
    let mut value = vec![0, if address.is_ipv4() { 1 } else { 2 }];
    value.extend_from_slice(&address.port().to_be_bytes());
    match address.ip() {
        IpAddr::V4(ip) => value.extend_from_slice(&ip.octets()),
        IpAddr::V6(ip) => value.extend_from_slice(&ip.octets()),
    }
    push_attribute(out, kind, &value);
}

struct Allocation {
    client: SocketAddr,
    until: Instant,
    channels: HashMap<u16, (SocketAddr, Instant)>,
    permissions: HashMap<IpAddr, Instant>,
}

/// Where a datagram of the server goes.
pub enum Out {
    Client(Vec<u8>),
    Peer(Vec<u8>, SocketAddr),
}

pub struct FakeTurn {
    pub relayed: SocketAddr,
    /// Lent as well to whoever asks for both kinds of IP.
    pub relayed_ipv6: Option<SocketAddr>,
    /// It wants the hashes of RFC 8489, for the user name, too.
    pub is_modern: bool,
    /// The next requests of its user are refused with these numbers, whatever they ask for.
    pub refusals: VecDeque<[u8; 2]>,
    /// Where it sends everybody instead, and the name of that server.
    pub alternate: Option<(SocketAddr, Option<&'static str>)>,
    pub lifetime: u32,
    nonce: u32,
    allocation: Option<Allocation>,
    /// An IP it does not relay to.
    pub forbidden: Option<IpAddr>,
    /// The kind of every request it has granted.
    pub granted: Vec<u16>,
    /// How many datagrams it has carried from the far end, and to it.
    pub carried: (u32, u32),
}

impl FakeTurn {
    pub fn new(relayed: SocketAddr) -> Self {
        Self {
            relayed,
            relayed_ipv6: None,
            is_modern: false,
            refusals: VecDeque::new(),
            alternate: None,
            lifetime: 600,
            nonce: 1,
            allocation: None,
            forbidden: None,
            granted: Vec::new(),
            carried: (0, 0),
        }
    }

    pub fn is_allocated(&self, now: Instant) -> bool {
        self.allocation.as_ref().is_some_and(|a| a.until > now)
    }

    /// As after a restart.
    pub fn forget(&mut self) {
        self.allocation = None;
    }

    /// The old nonce is worn out.
    pub fn change_nonce(&mut self) {
        self.nonce += 1;
    }

    pub fn count(&self, kind: u16) -> usize {
        self.granted
            .iter()
            .filter(|granted| **granted == kind)
            .count()
    }

    pub fn client_sent(&mut self, data: &[u8], from: SocketAddr, now: Instant) -> Option<Out> {
        if data.first().is_some_and(|first| *first >= 0x40) {
            let allocation = self.allocation.as_ref().filter(|a| a.until > now)?;
            let channel = u16::from_be_bytes([data[0], data[1]]);
            let len = usize::from(u16::from_be_bytes([data[2], data[3]]));
            let (peer, until) = allocation.channels.get(&channel)?;
            let is_let_in = allocation.permissions.get(&peer.ip())? > &now;
            if *until <= now || !is_let_in {
                return None;
            }
            self.carried.1 += 1;
            return Some(Out::Peer(data[4..4 + len].to_vec(), *peer));
        }
        let request = Message::read(data)?;
        if request.kind & 0x0110 != 0 {
            // An indication: a sign of life.
            return None;
        }
        Some(Out::Client(self.answer(&request, data, from, now)))
    }

    fn answer(
        &mut self,
        request: &Message,
        data: &[u8],
        from: SocketAddr,
        now: Instant,
    ) -> Vec<u8> {
        let refuse = |code: [u8; 2]| {
            let mut out = message(request.kind | 0x0110, request.id);
            push_attribute(&mut out, 0x0009, &[0, 0, code[0], code[1]]);
            out
        };
        if let Some((server, name)) = self.alternate {
            let mut out = refuse([3, 0]);
            push_plain_address(&mut out, 0x8023, server);
            if let Some(name) = name {
                push_attribute(&mut out, 0x8003, name.as_bytes());
            }
            return out;
        }
        let nonce = self.nonce();
        let challenge = |code| {
            let mut out = refuse(code);
            push_attribute(&mut out, 0x0014, REALM.as_bytes());
            push_attribute(&mut out, 0x0015, nonce.as_bytes());
            if self.is_modern {
                push_attribute(&mut out, 0x8002, &ALGORITHMS);
            }
            out
        };
        if !self.knows(request, data) {
            return challenge([4, 1]);
        }
        if request.attribute(0x0015) != Some(nonce.as_bytes()) {
            return challenge([4, 38]);
        }
        let granted = match self.refusals.pop_front() {
            Some(code) => Err(code),
            None => self.grant(request, from, now),
        };
        let mut out = match granted {
            Ok(out) => {
                self.granted.push(request.kind);
                out
            }
            Err(code) => refuse(code),
        };
        if self.is_modern {
            sign(&mut out, &modern_key(), Proof::Sha256).expect("a key");
        } else {
            sign(&mut out, &key(), Proof::Sha1).expect("a key");
        }
        out
    }

    fn nonce(&self) -> String {
        if self.is_modern {
            // Both features of RFC 8489 section 18.1: hashes to choose from, and hidden names.
            format!("obMatJos2wAAA{}", self.nonce)
        } else {
            format!("nonce-{}", self.nonce)
        }
    }

    /// Whether the request comes from its user, in the words that it wants.
    fn knows(&self, request: &Message, data: &[u8]) -> bool {
        if request.attribute(0x0014) != Some(REALM.as_bytes()) {
            return false;
        }
        if !self.is_modern {
            return request.attribute(0x0006) == Some(USER.as_bytes())
                && Message::read_signed(data, &key(), Proof::Sha1).is_some();
        }
        let name = Sha256::digest(format!("{USER}:{REALM}"));
        request.attribute(0x0006).is_none()
            && request.attribute(0x001e) == Some(&name[..])
            && request.attribute(0x8002) == Some(&ALGORITHMS)
            && request.attribute(0x001d) == Some(&ALGORITHMS[..4])
            && Message::read_signed(data, &modern_key(), Proof::Sha256).is_some()
    }

    fn grant(
        &mut self,
        request: &Message,
        from: SocketAddr,
        now: Instant,
    ) -> Result<Vec<u8>, [u8; 2]> {
        let mut out = message(request.kind | 0x0100, request.id);
        let until = now + Duration::from_secs(self.lifetime.into());
        if request.kind == ALLOCATE {
            if request.attribute(0x0019) != Some(&[17, 0, 0, 0]) {
                return Err([4, 0]);
            }
            if self.is_allocated(now) && self.allocation.as_ref().is_some_and(|a| a.client == from)
            {
                return Err([4, 37]);
            }
            self.allocation = Some(Allocation {
                client: from,
                until,
                channels: HashMap::new(),
                permissions: HashMap::new(),
            });
            push_address(&mut out, 0x0016, request.id, self.relayed);
            if request.attribute(0x8000) == Some(&[2, 0, 0, 0]) {
                match self.relayed_ipv6 {
                    Some(relayed) => push_address(&mut out, 0x0016, request.id, relayed),
                    None => push_attribute(&mut out, 0x8001, &[2, 0, 4, 40]),
                }
            }
            push_address(&mut out, 0x0020, request.id, from);
            push_attribute(&mut out, 0x000d, &self.lifetime.to_be_bytes());
            return Ok(out);
        }
        let known = |a: &&mut Allocation| a.client == from && a.until > now;
        let allocation = self.allocation.as_mut().filter(known).ok_or([4, 37])?;
        match request.kind {
            REFRESH if request.attribute(0x000d) == Some(&[0; 4]) => self.allocation = None,
            REFRESH => {
                allocation.until = until;
                push_attribute(&mut out, 0x000d, &self.lifetime.to_be_bytes());
            }
            CHANNEL_BIND => {
                let peer = request.address(0x0012).ok_or([4, 0])?;
                if peer.is_ipv6() && self.relayed_ipv6.is_none() {
                    return Err([4, 43]);
                }
                if self.forbidden == Some(peer.ip()) {
                    return Err([4, 3]);
                }
                let number = request.attribute(0x000c).ok_or([4, 0])?;
                let channel = u16::from_be_bytes([number[0], number[1]]);
                let is_taken = allocation
                    .channels
                    .iter()
                    .any(|(other, (address, _))| (*other == channel) != (*address == peer));
                if !(0x4000..=0x4fff).contains(&channel) || is_taken {
                    return Err([4, 0]);
                }
                let (channel_until, let_in_until) =
                    (now + CHANNEL_LIFETIME, now + PERMISSION_LIFETIME);
                allocation.channels.insert(channel, (peer, channel_until));
                allocation.permissions.insert(peer.ip(), let_in_until);
            }
            _ => return Err([4, 0]),
        }
        Ok(out)
    }

    fn client(&self) -> Option<SocketAddr> {
        Some(self.allocation.as_ref()?.client)
    }

    /// Something came to the address it has lent; returns what the client gets of it.
    pub fn peer_sent(&mut self, data: &[u8], from: SocketAddr, now: Instant) -> Option<Vec<u8>> {
        let allocation = self.allocation.as_ref().filter(|a| a.until > now)?;
        if *allocation.permissions.get(&from.ip())? <= now {
            return None;
        }
        self.carried.0 += 1;
        let mut channels = allocation.channels.iter();
        let open = channels.find(|(_, (peer, until))| *peer == from && *until > now);
        Some(match open {
            Some((channel, _)) => {
                let mut out = channel.to_be_bytes().to_vec();
                out.extend_from_slice(&(data.len() as u16).to_be_bytes());
                out.extend_from_slice(data);
                out
            }
            None => indication([9; 12], from, data),
        })
    }
}

/// Data from an address without a channel.
pub fn indication(id: Id, from: SocketAddr, data: &[u8]) -> Vec<u8> {
    let mut out = message(0x0017, id);
    push_address(&mut out, 0x0012, id, from);
    push_attribute(&mut out, 0x0013, data);
    out
}
