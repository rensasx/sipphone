//! The requests we make to a TURN server, and how often each one is sent.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::media::nat::message::{Id, message, push_address, push_attribute};

/// The kinds of requests (RFC 8656 section 17). An answer has one bit more, a refusal two.
const ALLOCATE: u16 = 0x0003;
pub(super) const REFRESH: u16 = 0x0004;
const CHANNEL_BIND: u16 = 0x0009;

/// The attributes of RFC 8656 section 18.
const CHANNEL_NUMBER: u16 = 0x000c;
pub(super) const XOR_PEER_ADDRESS: u16 = 0x0012;
const REQUESTED_TRANSPORT: u16 = 0x0019;
const ADDITIONAL_ADDRESS_FAMILY: u16 = 0x8000;
/// The far end is sent UDP, whatever we talk to the server over (RFC 8656 section 18.8).
const UDP: [u8; 4] = [17, 0, 0, 0];
/// The only kind of IP that may be asked for on top (RFC 8656 section 18.11).
pub(super) const AND_IPV6: [u8; 4] = [2, 0, 0, 0];

/// A request is repeated after this time, then after twice as long each time up to the longest (RFC
/// 8489 section 6.2.1).
const FIRST_REPEAT: Duration = Duration::from_millis(500);
const LAST_REPEAT: Duration = Duration::from_secs(8);
const ATTEMPTS: u32 = 7;
/// Over TCP nothing is repeated; this is how long an answer may take (RFC 8489 section 6.2.2).
const ANSWER_WAIT: Duration = Duration::from_millis(39_500);

/// What a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Allocate,
    Refresh,
    Channel(SocketAddr),
}

impl Purpose {
    pub fn kind(self) -> u16 {
        match self {
            Self::Allocate => ALLOCATE,
            Self::Refresh => REFRESH,
            Self::Channel(_) => CHANNEL_BIND,
        }
    }
}

/// Asks for an address, or for one of each kind of IP.
pub(super) fn allocate(id: Id, with_ipv6: bool) -> Vec<u8> {
    let mut datagram = message(ALLOCATE, id);
    push_attribute(&mut datagram, REQUESTED_TRANSPORT, &UDP);
    if with_ipv6 {
        push_attribute(&mut datagram, ADDITIONAL_ADDRESS_FAMILY, &AND_IPV6);
    }
    datagram
}

/// Lets `address` in and gives it a short name.
pub(super) fn bind_channel(id: Id, channel: u16, address: SocketAddr) -> Vec<u8> {
    let mut datagram = message(CHANNEL_BIND, id);
    let [high, low] = channel.to_be_bytes();
    push_attribute(&mut datagram, CHANNEL_NUMBER, &[high, low, 0, 0]);
    push_address(&mut datagram, XOR_PEER_ADDRESS, id, address);
    datagram
}

/// How often the same thing was asked in vain before, by the reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Tries {
    /// Our nonce was worn out, or the server wanted another user.
    pub login: u32,
    /// The server had a problem of its own (5xx).
    pub trouble: u32,
}

pub(super) struct Request {
    pub purpose: Purpose,
    pub id: Id,
    pub datagram: Vec<u8>,
    /// It bore our name.
    pub is_signed: bool,
    pub tries: Tries,
    sent: u32,
    next: Instant,
}

/// What to do with a request now.
pub(super) enum Step {
    Wait,
    Send,
    /// Nobody will answer it any more.
    GiveUp,
}

impl Request {
    /// It is sent for the first time at `first`.
    pub fn new(
        purpose: Purpose,
        (id, datagram): (Id, Vec<u8>),
        is_signed: bool,
        tries: Tries,
        first: Instant,
    ) -> Self {
        Self {
            purpose,
            id,
            datagram,
            is_signed,
            tries,
            sent: 0,
            next: first,
        }
    }

    pub fn is_sent(&self) -> bool {
        self.sent > 0
    }

    pub fn due(&self) -> Instant {
        self.next
    }

    /// `reliable`: what carries it loses nothing.
    pub fn step(&mut self, reliable: bool, now: Instant) -> Step {
        if self.next > now {
            return Step::Wait;
        }
        let attempts = if reliable { 1 } else { ATTEMPTS };
        if self.sent == attempts {
            return Step::GiveUp;
        }
        self.next = now
            + if reliable {
                ANSWER_WAIT
            } else {
                (FIRST_REPEAT * (1 << self.sent)).min(LAST_REPEAT)
            };
        self.sent += 1;
        Step::Send
    }
}

/// How long to wait before a server with a problem of its own is asked once more.
pub(super) fn after_trouble(tries: u32) -> Duration {
    FIRST_REPEAT * (1 << tries.min(ATTEMPTS))
}
