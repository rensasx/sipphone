//! A TURN server (RFC 8656) lends us an address of its own and passes on what comes there: the way
//! for two sides whose NATs let nothing through. Neither sockets nor a clock are in here: `carrier`
//! takes the messages to the server, `lease` finds the server.
//!
//! The server is asked for an address and says that it wants to know who we are; the same request
//! with our name gets one, or one of each kind of IP. It lasts until its time runs out, so it is asked
//! for again, and is given back at the end.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use super::message::{Message, message, push_attribute, random_id};
use super::stun::keep_alive;
use crate::error::SipResult;

mod answer;
mod login;
mod peers;
mod request;

pub use answer::End;
use answer::{
    DEFAULT_LIFETIME, KNOWN, LIFETIME, alternate_of, code, error_code, read_code, refresh_time,
};
pub use login::Account;
use login::Login;
use peers::{Peers, Sending, is_in_channel};
use request::{
    AND_IPV6, Purpose, REFRESH, Request, Step, Tries, XOR_PEER_ADDRESS, after_trouble, allocate,
    bind_channel,
};

const DATA_INDICATION: u16 = 0x0017;
const SUCCESS: u16 = 0x0100;
const REFUSAL: u16 = 0x0110;
/// The attributes of RFC 8656 section 18.
const DATA: u16 = 0x0013;
const XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ADDRESS_ERROR_CODE: u16 = 0x8001;
/// The attributes of RFC 8489 section 18.3.
const SOFTWARE: u16 = 0x8022;

/// How often in a row a server may want another nonce or user.
const MAX_LOGINS: u32 = 3;
/// How often a server with a problem of its own is asked again (RFC 8489 section 6.3.4).
const MAX_TROUBLE: u32 = 4;
/// How long nothing may be sent before a NAT could forget the server (RFC 6263 section 4).
const KEEP_ALIVE: Duration = Duration::from_secs(15);

enum State {
    Asking,
    Open {
        /// At most one of each kind of IP.
        relayed: Vec<SocketAddr>,
        refresh_at: Instant,
    },
    Closed(End),
}

/// Addresses on a TURN server, or the attempt to get them.
pub struct Relay {
    account: Account,
    login: Option<Login>,
    state: State,
    requests: Vec<Request>,
    peers: Peers,
    /// What carries the messages loses none (RFC 8489 section 6.2.2).
    reliable: bool,
    /// An IPv6 address is asked for as well.
    with_ipv6: bool,
    /// Why there is no IPv6 address although we asked for one.
    no_ipv6: Option<u16>,
    /// The server has said something that we believe.
    heard: bool,
    /// Somebody has answered who does not know our password.
    unproven: bool,
    /// Goes to the server with the next `advance`.
    out: Vec<Vec<u8>>,
    last_sent: Instant,
}

impl Relay {
    pub fn new(account: Account, reliable: bool, with_ipv6: bool, now: Instant) -> SipResult<Self> {
        let mut relay = Self {
            account,
            login: None,
            state: State::Asking,
            requests: Vec::new(),
            peers: Peers::default(),
            reliable,
            with_ipv6,
            no_ipv6: None,
            heard: false,
            unproven: false,
            out: Vec::new(),
            last_sent: now,
        };
        relay.request(Purpose::Allocate, Tries::default(), now)?;
        Ok(relay)
    }

    /// Our addresses on the server; none before it has answered and after the end.
    pub fn addresses(&self) -> &[SocketAddr] {
        match &self.state {
            State::Open { relayed, .. } => relayed,
            _ => &[],
        }
    }

    pub fn end(&self) -> Option<&End> {
        match &self.state {
            State::Closed(end) => Some(end),
            _ => None,
        }
    }

    pub fn has_heard(&self) -> bool {
        self.heard
    }

    /// Why the server gave only an IPv4 address (RFC 8656 section 18.12).
    pub fn no_ipv6(&self) -> Option<u16> {
        self.no_ipv6
    }

    /// What carried the messages has broken; the server may forget us at once.
    pub fn cut(&mut self, why: &str) {
        let end = match self.state {
            State::Asking => End::Silent,
            _ => End::Lost(why.to_owned()),
        };
        self.close(end);
    }

    /// Sends the far end something, over the server. An address of a kind of IP that we have not been
    /// lent cannot be reached (RFC 8656 section 12.1).
    pub fn send(&mut self, data: &[u8], to: SocketAddr, now: Instant) -> SipResult<()> {
        let same_kind = |ours: &SocketAddr| ours.is_ipv4() == to.is_ipv4();
        if !self.addresses().iter().any(same_kind) {
            return Ok(());
        }
        match self.peers.send(data, to) {
            Sending::Now(datagram) => self.out.push(datagram),
            Sending::Ask => self.request(Purpose::Channel(to), Tries::default(), now)?,
            Sending::Later => {}
        }
        Ok(())
    }

    /// Takes a message from the server; returns what the far end has sent, and from where.
    pub fn receive<'a>(
        &mut self,
        data: &'a [u8],
        now: Instant,
    ) -> SipResult<Option<(SocketAddr, &'a [u8])>> {
        if is_in_channel(data) {
            return Ok(self.peers.read(data));
        }
        let Some(message) = Message::read(data) else {
            return Ok(None);
        };
        if message.kind == DATA_INDICATION {
            return Ok(self.read_indication(&message));
        }
        // An answer that came twice, or late, has no request any more.
        let of_it = |request: &Request| {
            let kind = request.purpose.kind();
            request.id == message.id && [kind | SUCCESS, kind | REFUSAL].contains(&message.kind)
        };
        if let Some(at) = self.requests.iter().position(of_it) {
            self.on_answer(at, &message, data, now)?;
        }
        Ok(None)
    }

    fn on_answer(
        &mut self,
        at: usize,
        message: &Message,
        data: &[u8],
        now: Instant,
    ) -> SipResult<()> {
        let request = &self.requests[at];
        let is_refusal = message.kind == request.purpose.kind() | REFUSAL;
        let code = if is_refusal {
            error_code(message)
        } else {
            None
        };
        // These two cannot be signed when the server has no password for us.
        let wants_login = code == Some(code::UNAUTHENTICATED)
            || (code == Some(code::STALE_NONCE) && request.is_signed);
        if wants_login {
            return self.log_in(at, message, now);
        }
        if login::hides_algorithms(message) {
            tracing::debug!("an answer of the TURN server that was changed on the way");
            return Ok(());
        }
        // An answer counts only when the server knows our password (RFC 8489 section 9.2.5). One that
        // does not ask who we are signs nothing; but a 400 without a signature is never believed.
        let checked = match &self.login {
            Some(login) if request.is_signed => login.check(data),
            _ => Message::read(data).filter(|_| code != Some(code::BAD_REQUEST)),
        };
        let Some(message) = checked else {
            tracing::debug!("an answer that the TURN server has not signed");
            self.unproven = true;
            if self.reliable && self.requests[at].is_signed {
                // Nobody else can have answered here, and there will be no second answer.
                let purpose = self.requests.swap_remove(at).purpose;
                self.give_up(purpose);
            }
            return Ok(());
        };
        self.heard = true;
        let Request { purpose, tries, .. } = self.requests.swap_remove(at);
        let unknown = message.unknown(&KNOWN).next();
        if let Some(unknown) = unknown {
            let why = format!("it wants us to know attribute {unknown:#06x}");
            self.fail(purpose, End::Refused(why));
        } else if is_refusal {
            self.on_refusal((purpose, tries), code, &message, now)?;
        } else {
            self.on_success(purpose, &message, now);
        }
        Ok(())
    }

    /// The server wants to know who we are, or has a new nonce for us.
    fn log_in(&mut self, at: usize, refusal: &Message, now: Instant) -> SipResult<()> {
        let request = self.requests.swap_remove(at);
        let mut tries = request.tries;
        tries.login += 1;
        self.heard = true;
        let is_stale = error_code(refusal) == Some(code::STALE_NONCE);
        let before = self.login.as_ref().filter(|_| request.is_signed);
        let login = match Login::new(&self.account, refusal, before) {
            Ok(login) => login,
            Err(why) => {
                self.fail(request.purpose, End::Refused(why.to_owned()));
                return Ok(());
            }
        };
        // The same user with the same password is not tried twice.
        if !is_stale && before.is_some_and(|before| before.is_same_user(&login)) {
            let why = "it refuses our user name or password";
            self.fail(request.purpose, End::Refused(why.to_owned()));
        } else if tries.login > MAX_LOGINS {
            let why = "it wants another nonce or user every time";
            self.fail(request.purpose, End::Refused(why.to_owned()));
        } else {
            self.login = Some(login);
            self.request(request.purpose, tries, now)?;
        }
        Ok(())
    }

    /// RFC 8656 sections 7.4, 8.3 and 12.3.
    fn on_refusal(
        &mut self,
        (purpose, mut tries): (Purpose, Tries),
        code: Option<u16>,
        message: &Message,
        now: Instant,
    ) -> SipResult<()> {
        let is_first = purpose == Purpose::Allocate;
        let refused = |code| End::Refused(format!("it answers {code}"));
        match code {
            None => self.fail(purpose, End::Refused("it refuses without a reason".into())),
            Some(code::TRY_ALTERNATE) if is_first => {
                let end = alternate_of(message).unwrap_or_else(|| refused(code::TRY_ALTERNATE));
                self.fail(purpose, end);
            }
            Some(code::ALLOCATION_MISMATCH) if is_first => self.fail(purpose, End::InUse),
            // Whatever it was asked for: our address is gone.
            Some(code::ALLOCATION_MISMATCH) => {
                self.close(End::Lost("it has forgotten us (437)".into()));
            }
            Some(code::QUOTA_REACHED | code::INSUFFICIENT_CAPACITY) if is_first => {
                self.fail(purpose, End::Full);
            }
            Some(number @ 500..=599)
                if number != code::INSUFFICIENT_CAPACITY && tries.trouble < MAX_TROUBLE =>
            {
                tries.trouble += 1;
                self.request(purpose, tries, now + after_trouble(tries.trouble))?;
            }
            // The two sides no longer agree on the channels: only a new address helps.
            Some(code::BAD_REQUEST) if matches!(purpose, Purpose::Channel(_)) => {
                let goodbye = self.release();
                self.close(End::Lost("it does not know our channels any more".into()));
                self.out.extend(goodbye);
            }
            Some(code) => self.fail(purpose, refused(code)),
        }
        Ok(())
    }

    fn on_success(&mut self, purpose: Purpose, message: &Message, now: Instant) {
        match purpose {
            Purpose::Allocate => self.open(message, now),
            Purpose::Refresh => {
                if let State::Open { refresh_at, .. } = &mut self.state {
                    *refresh_at = refresh_time(message, now);
                }
            }
            Purpose::Channel(address) => {
                let waiting = self.peers.opened(address, now);
                self.out.extend(waiting);
            }
        }
    }

    fn open(&mut self, message: &Message, now: Instant) {
        let mut relayed: Vec<SocketAddr> = Vec::new();
        for address in message.addresses(XOR_RELAYED_ADDRESS) {
            if !relayed.iter().any(|r| r.is_ipv4() == address.is_ipv4()) {
                relayed.push(address);
            }
        }
        if relayed.is_empty() {
            // Whatever it has lent us, we cannot use it (RFC 8656 section 7.3).
            let goodbye = self.goodbye();
            self.close(End::Refused("it names no address that we know".into()));
            self.out.extend(goodbye);
            return;
        }
        self.no_ipv6 = message
            .attribute(ADDRESS_ERROR_CODE)
            .filter(|value| value.first() == Some(&AND_IPV6[0]))
            .and_then(read_code);
        self.state = State::Open {
            relayed,
            refresh_at: refresh_time(message, now),
        };
    }

    /// Something from an address that has no channel. Nobody signs it, so the server has to have
    /// been asked to let this address in.
    fn read_indication<'a>(&self, message: &Message<'a>) -> Option<(SocketAddr, &'a [u8])> {
        if message.unknown(&KNOWN).next().is_some() {
            return None;
        }
        let from = message.address(XOR_PEER_ADDRESS)?;
        let data = message.attribute(DATA)?;
        self.peers.lets_in(from).then_some((from, data))
    }

    /// No answer will come, or none that we can believe.
    fn give_up(&mut self, purpose: Purpose) {
        if let Purpose::Channel(address) = purpose {
            self.peers.unanswered(address);
        } else if self.unproven {
            let why = "its answers are not signed with our password";
            self.fail(purpose, End::Refused(why.into()));
        } else {
            self.fail(purpose, End::Silent);
        }
    }

    fn fail(&mut self, purpose: Purpose, end: End) {
        match purpose {
            Purpose::Channel(address) => {
                tracing::debug!(%address, %end, "the TURN server does not relay to an address");
                self.peers.refused(address);
            }
            Purpose::Allocate => self.close(end),
            Purpose::Refresh => self.close(End::Lost(end.to_string())),
        }
    }

    fn close(&mut self, end: End) {
        self.state = State::Closed(end);
        self.requests.clear();
        self.out.clear();
    }

    /// Asks the server for something, not before `first`.
    fn request(&mut self, purpose: Purpose, tries: Tries, first: Instant) -> SipResult<()> {
        let id = random_id()?;
        let mut datagram = match purpose {
            Purpose::Allocate => allocate(id, self.with_ipv6),
            Purpose::Refresh => message(REFRESH, id),
            Purpose::Channel(address) => {
                let Some(channel) = self.peers.channel(address) else {
                    return Ok(());
                };
                bind_channel(id, channel, address)
            }
        };
        push_attribute(&mut datagram, SOFTWARE, crate::APP_NAME.as_bytes());
        if let Some(login) = &self.login {
            login.sign(&mut datagram)?;
        }
        let is_signed = self.login.is_some();
        let request = Request::new(purpose, (id, datagram), is_signed, tries, first);
        self.requests.push(request);
        Ok(())
    }

    /// Does what is due and returns what goes to the server.
    pub fn advance(&mut self, now: Instant) -> SipResult<Vec<Vec<u8>>> {
        self.renew(now)?;
        let mut unanswered = Vec::new();
        let mut out = Vec::new();
        let reliable = self.reliable;
        self.requests
            .retain_mut(|request| match request.step(reliable, now) {
                Step::Wait => true,
                Step::Send => {
                    out.push(request.datagram.clone());
                    true
                }
                Step::GiveUp => {
                    unanswered.push(request.purpose);
                    false
                }
            });
        for purpose in unanswered {
            self.give_up(purpose);
        }
        // The channel is asked for before anything is sent through it.
        out.append(&mut self.out);
        let is_open = matches!(self.state, State::Open { .. });
        if out.is_empty() && is_open && self.last_sent + KEEP_ALIVE <= now {
            out.push(keep_alive()?);
        }
        if !out.is_empty() {
            self.last_sent = now;
        }
        Ok(out)
    }

    /// Asks again for what would run out.
    fn renew(&mut self, now: Instant) -> SipResult<()> {
        let State::Open { refresh_at, .. } = &mut self.state else {
            return Ok(());
        };
        if *refresh_at <= now {
            // The answer says when next.
            *refresh_at = now + Duration::from_secs(DEFAULT_LIFETIME.into());
            self.request(Purpose::Refresh, Tries::default(), now)?;
        }
        for address in self.peers.renew(now) {
            self.request(Purpose::Channel(address), Tries::default(), now)?;
        }
        Ok(())
    }

    /// When `advance` has something to do.
    pub fn due(&self) -> Option<Instant> {
        if !self.out.is_empty() {
            return Some(self.last_sent);
        }
        let repeats = self.requests.iter().map(Request::due).min();
        let open = match self.state {
            State::Open { refresh_at, .. } => Some(refresh_at.min(self.last_sent + KEEP_ALIVE)),
            _ => return repeats,
        };
        [repeats, open, self.peers.due()]
            .into_iter()
            .flatten()
            .min()
    }

    /// Gives the addresses back, which the server would otherwise keep until their time is up. Also
    /// when it may just have lent them and we no longer wait for its answer.
    pub fn release(&self) -> Option<Vec<u8>> {
        let is_lent = match self.state {
            State::Asking => self.requests.iter().any(|r| r.is_signed && r.is_sent()),
            State::Open { .. } => true,
            State::Closed(_) => false,
        };
        is_lent.then(|| self.goodbye())?
    }

    fn goodbye(&self) -> Option<Vec<u8>> {
        let mut datagram = message(REFRESH, random_id().ok()?);
        push_attribute(&mut datagram, LIFETIME, &[0; 4]);
        if let Some(login) = &self.login {
            login.sign(&mut datagram).ok()?;
        }
        Some(datagram)
    }
}

#[cfg(test)]
mod tests;
