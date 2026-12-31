//! The addresses of the far end that a relay reaches, each over a channel of its own (RFC 8656
//! section 12). A channel also lets the far end in: the server passes on nothing from anybody else.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Channels are numbered from here (RFC 8656 section 12).
const FIRST_CHANNEL: u16 = 0x4000;
/// The far end names its addresses itself: a limit to how many we ask the server for.
const MAX_PEERS: usize = 32;
/// What waits for a channel to open. The oldest goes first: checks are repeated, and late audio is
/// of no use.
const MAX_WAITING: usize = 8;
/// A channel lasts ten minutes, but lets the far end in for five only (RFC 8656 section 9).
const CHANNEL_RENEWAL: Duration = Duration::from_secs(240);
/// Number and length in front of the data (RFC 8656 section 12.4).
const CHANNEL_HEADER: usize = 4;

enum State {
    /// The server has been asked.
    Opening,
    Open {
        renew_at: Instant,
    },
    /// The server did not answer, or it was not worth asking any more: the next datagram asks.
    Closed,
    /// The server does not relay to this address.
    Refused,
}

struct Peer {
    address: SocketAddr,
    channel: u16,
    state: State,
    /// Something was sent since the channel was opened or renewed.
    in_use: bool,
    waiting: Vec<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Peers(Vec<Peer>);

/// What to do with a datagram.
pub(super) enum Sending {
    /// This goes to the server.
    Now(Vec<u8>),
    /// It waits for a channel, which the server has to be asked for.
    Ask,
    /// It waits for a channel that is on its way, or goes nowhere.
    Later,
}

impl Peers {
    fn get(&mut self, address: SocketAddr) -> Option<&mut Peer> {
        self.0.iter_mut().find(|peer| peer.address == address)
    }

    pub fn channel(&self, address: SocketAddr) -> Option<u16> {
        let peer = self.0.iter().find(|peer| peer.address == address)?;
        Some(peer.channel)
    }

    pub fn send(&mut self, data: &[u8], to: SocketAddr) -> Sending {
        if self.get(to).is_none() {
            if self.0.len() >= MAX_PEERS {
                tracing::debug!(%to, "too many addresses for one relay");
                return Sending::Later;
            }
            self.0.push(Peer {
                address: to,
                // A number is never used for another address (RFC 8656 section 12).
                channel: FIRST_CHANNEL + self.0.len() as u16,
                state: State::Closed,
                in_use: false,
                waiting: Vec::new(),
            });
        }
        let Some(peer) = self.get(to) else {
            return Sending::Later;
        };
        peer.in_use = true;
        match peer.state {
            State::Refused => Sending::Later,
            State::Open { .. } => Sending::Now(in_channel(peer.channel, data)),
            State::Opening | State::Closed => {
                if peer.waiting.len() == MAX_WAITING {
                    peer.waiting.remove(0);
                }
                peer.waiting.push(data.to_vec());
                let is_asked = matches!(peer.state, State::Opening);
                peer.state = State::Opening;
                if is_asked {
                    Sending::Later
                } else {
                    Sending::Ask
                }
            }
        }
    }

    /// The channel is open, or stays so: returns what has waited for it.
    pub fn opened(&mut self, address: SocketAddr, now: Instant) -> Vec<Vec<u8>> {
        let Some(peer) = self.get(address) else {
            return Vec::new();
        };
        peer.state = State::Open {
            renew_at: now + CHANNEL_RENEWAL,
        };
        let channel = peer.channel;
        let waiting = std::mem::take(&mut peer.waiting);
        peer.in_use = !waiting.is_empty();
        waiting
            .iter()
            .map(|data| in_channel(channel, data))
            .collect()
    }

    pub fn refused(&mut self, address: SocketAddr) {
        self.close(address, State::Refused);
    }

    pub fn unanswered(&mut self, address: SocketAddr) {
        self.close(address, State::Closed);
    }

    fn close(&mut self, address: SocketAddr, state: State) {
        if let Some(peer) = self.get(address) {
            peer.state = state;
            peer.waiting.clear();
        }
    }

    /// The channels to ask for again now. One that nothing went through is left to lapse.
    pub fn renew(&mut self, now: Instant) -> Vec<SocketAddr> {
        let mut again = Vec::new();
        for peer in &mut self.0 {
            let State::Open { renew_at } = &mut peer.state else {
                continue;
            };
            if *renew_at > now {
                continue;
            }
            if peer.in_use {
                // Until the server answers the channel goes on; the next look is after that.
                *renew_at = now + CHANNEL_RENEWAL;
                peer.in_use = false;
                again.push(peer.address);
            } else {
                peer.state = State::Closed;
            }
        }
        again
    }

    pub fn due(&self) -> Option<Instant> {
        let open = self.0.iter().filter_map(|peer| match peer.state {
            State::Open { renew_at } => Some(renew_at),
            _ => None,
        });
        open.min()
    }

    /// Who sent `data`, and what.
    pub fn read<'a>(&self, data: &'a [u8]) -> Option<(SocketAddr, &'a [u8])> {
        let (head, rest) = data.split_at_checked(CHANNEL_HEADER)?;
        let channel = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let known = |peer: &&Peer| peer.channel == channel && peer.lets_in();
        let peer = self.0.iter().find(known)?;
        Some((peer.address, rest.get(..len)?))
    }

    /// Whether the server may pass something on from this IP; the port does not matter to it.
    pub fn lets_in(&self, from: SocketAddr) -> bool {
        let same = |peer: &Peer| peer.address.ip() == from.ip() && peer.lets_in();
        self.0.iter().any(same)
    }
}

impl Peer {
    /// Data may come as soon as the server was asked (RFC 8656 section 12).
    fn lets_in(&self) -> bool {
        !matches!(self.state, State::Refused)
    }
}

/// Whether a datagram from the server has come through a channel.
pub(super) fn is_in_channel(data: &[u8]) -> bool {
    data.first()
        .is_some_and(|first| (0x40..=0x4f).contains(first))
}

fn in_channel(channel: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CHANNEL_HEADER + data.len());
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    out
}
