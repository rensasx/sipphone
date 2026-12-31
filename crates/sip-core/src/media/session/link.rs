//! What has to happen on the audio socket before audio can flow, and what keeps it flowing: the
//! ICE checks, the DTLS handshake, a question to a STUN server, a sign of life through NAT. These
//! share the socket with the audio; the first byte tells them apart (RFC 7983).

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

use super::Security;
use super::wire::Wire;
use crate::contract::KeyExchange;
use crate::error::SipResult;
use crate::media::nat::ice::{Ice, IceTerms};
use crate::media::nat::route::Route;
use crate::media::nat::stun::{self, Query};
use crate::media::security::dtls::{Handshake, Progress};
use crate::media::security::srtp::Srtp;

/// How long nothing may be sent before a NAT could forget us (RFC 6263 section 4: 15 seconds).
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// What a datagram is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Stun,
    Dtls,
    /// RTP or RTCP, or nothing we know.
    Media,
}

impl Kind {
    /// The ranges of the first byte are those of RFC 7983 section 7.
    pub fn of(data: &[u8]) -> Self {
        match data.first() {
            Some(0..=3) => Self::Stun,
            Some(20..=63) => Self::Dtls,
            _ => Self::Media,
        }
    }
}

/// The keys of the audio.
pub(super) enum Keys {
    /// The call is not encrypted.
    Plain,
    /// The handshake is still making them; until then nothing goes out and nothing is taken.
    Awaited,
    Ready {
        origin: KeyExchange,
        send: Box<Srtp>,
        receive: Box<Srtp>,
    },
}

pub(super) struct Link {
    pub ice: Option<Ice>,
    handshake: Option<Handshake>,
    query: Option<(Query, oneshot::Sender<SocketAddr>)>,
    /// The far end opens the handshake, and a border controller on the way may let its first
    /// message through only after it has heard from us: we still have to say something (RFC 5763
    /// section 6.7.2).
    pinhole: bool,
    last_sent: Instant,
    /// Why the call cannot have audio.
    failure: Option<String>,
}

impl Link {
    pub fn new(security: Security, ice: Option<&IceTerms>) -> (Self, Keys) {
        let (handshake, keys) = match security {
            Security::Plain => (None, Keys::Plain),
            Security::Srtp(send, receive) => {
                let origin = KeyExchange::Sdes;
                (
                    None,
                    Keys::Ready {
                        origin,
                        send,
                        receive,
                    },
                )
            }
            Security::Dtls(handshake) => (Some(*handshake), Keys::Awaited),
        };
        let waits = handshake.as_ref().is_some_and(Handshake::is_passive);
        let link = Self {
            pinhole: waits && ice.is_none(),
            ice: ice.map(Ice::new),
            handshake,
            query: None,
            last_sent: Instant::now(),
            failure: None,
        };
        (link, keys)
    }

    pub fn sent(&mut self) {
        self.last_sent = Instant::now();
    }
}

impl Wire {
    /// Why the call cannot have audio, once that is certain.
    pub fn failure(&self) -> Option<&str> {
        self.link.failure.as_deref()
    }

    /// When `advance` has something to do.
    pub fn due(&mut self) -> Instant {
        // Our address on a TURN server has to be kept also while there is no audio.
        let call = self.call_due();
        self.relay_due().map_or(call, |relay| relay.min(call))
    }

    fn call_due(&mut self) -> Instant {
        if self.closed {
            return Instant::now() + KEEP_ALIVE;
        }
        let path = self.path();
        let link = &mut self.link;
        if link.pinhole {
            return Instant::now();
        }
        // Without a path there is nothing to keep open: look again later.
        let quiet = path.map_or_else(Instant::now, |_| link.last_sent) + KEEP_ALIVE;
        let checks = link.ice.as_mut().and_then(Ice::due);
        // Without a path the handshake would only talk to itself.
        let handshake = link.handshake.as_ref().filter(|_| path.is_some());
        let handshake = handshake.and_then(Handshake::due);
        [checks, handshake]
            .into_iter()
            .flatten()
            .fold(quiet, Instant::min)
    }

    /// The checks start, or start anew.
    pub fn use_ice(&mut self, terms: &IceTerms) {
        match &mut self.link.ice {
            Some(ice) => ice.restart(terms),
            None => self.link.ice = Some(Ice::new(terms)),
        }
    }

    /// Asks a STUN server for our address; the answer goes to `reply`.
    pub async fn ask_address(&mut self, server: SocketAddr, reply: oneshot::Sender<SocketAddr>) {
        match Query::new() {
            Ok(query) => {
                self.send_signal(&query.request(), server.into()).await;
                self.link.query = Some((query, reply));
            }
            Err(err) => tracing::warn!(%err, "cannot ask the STUN server"),
        }
    }

    /// Takes a datagram that is not audio; false when nothing here waits for such a one.
    pub async fn signal(&mut self, kind: Kind, data: &[u8], from: Route) -> bool {
        match kind {
            Kind::Media => false,
            Kind::Stun => self.on_stun(data, from).await,
            Kind::Dtls => self.on_dtls(data, from).await,
        }
    }

    async fn on_stun(&mut self, data: &[u8], from: Route) -> bool {
        if let Some((query, _)) = &self.link.query
            && let Some(address) = query.read(data)
        {
            let asked = self.link.query.take();
            if asked.is_some_and(|(_, reply)| reply.send(address).is_err()) {
                tracing::debug!("nobody waits for our public address any more");
            }
            return true;
        }
        let Some(ice) = &mut self.link.ice else {
            return self.answer_check(data, from.far).await;
        };
        ice.receive(data, from, Instant::now());
        self.advance_call().await;
        true
    }

    /// The far end opens its own way for the handshake; it does so before it has any keys.
    async fn answer_check(&mut self, data: &[u8], from: SocketAddr) -> bool {
        if !matches!(self.keys, Keys::Awaited) {
            return false;
        }
        if !self.is_remote(from) && !self.is_announced(from) {
            // Whoever else asks learns nothing, not even that somebody listens.
            return true;
        }
        let Some(answer) = stun::answer(data, from) else {
            // The answer to our own check says nothing we need.
            return true;
        };
        self.send_signal(&answer, from.into()).await;
        true
    }

    async fn on_dtls(&mut self, data: &[u8], from: Route) -> bool {
        // Only the far end itself: a stranger could end the call with a wrong certificate.
        let is_known = match &self.link.ice {
            Some(ice) => ice.is_proven(from.far),
            None => self.is_remote(from.far) || self.is_announced(from.far),
        };
        let Some(handshake) = self.link.handshake.as_mut().filter(|_| is_known) else {
            return false;
        };
        let progress = handshake.receive(data, Instant::now());
        let to = self.path().unwrap_or(from);
        self.on_progress(progress, to).await;
        true
    }

    /// Does what is due.
    pub async fn advance(&mut self) {
        self.advance_relay().await;
        self.advance_call().await;
    }

    async fn advance_call(&mut self) {
        if self.closed {
            return;
        }
        let now = Instant::now();
        if let Some(ice) = &mut self.link.ice {
            for (datagram, to) in ice.advance(now) {
                self.send_signal(&datagram, to).await;
            }
        }
        let Some(path) = self.path() else {
            return;
        };
        if let Some(handshake) = &mut self.link.handshake
            && handshake.due().is_some_and(|due| due <= now)
        {
            let progress = handshake.advance(now);
            self.on_progress(progress, path).await;
        }
        if std::mem::take(&mut self.link.pinhole) {
            match Query::new() {
                Ok(check) => self.send_signal(&check.request(), path).await,
                Err(err) => tracing::warn!(%err, "cannot open the way for the handshake"),
            }
        }
        if self.link.ice.is_some() && self.link.last_sent + KEEP_ALIVE <= now {
            match stun::keep_alive() {
                Ok(message) => self.send_signal(&message, path).await,
                Err(err) => tracing::warn!(%err, "cannot keep the NAT open"),
            }
            self.link.sent();
        }
    }

    /// Whether an empty RTP packet has to keep the NAT open now. A far end without ICE need not
    /// know STUN, so it never gets any in the middle of a call (RFC 6263 section 5).
    pub fn needs_filler(&mut self) -> bool {
        let is_due = !self.closed
            && self.link.ice.is_none()
            && self.link.last_sent + KEEP_ALIVE <= Instant::now();
        if is_due {
            // Whether or not it goes out: the next one is due after another pause.
            self.link.sent();
        }
        is_due
    }

    async fn on_progress(&mut self, progress: SipResult<Progress>, to: Route) {
        match progress {
            Ok(Progress { datagrams, keys }) => {
                for datagram in datagrams {
                    self.send_signal(&datagram, to).await;
                }
                if let Some(keys) = keys {
                    tracing::info!(suite = keys.local.suite.name(), "DTLS has made the keys");
                    self.keys = Keys::Ready {
                        origin: KeyExchange::Dtls,
                        send: Box::new(Srtp::new(&keys.local)),
                        receive: Box::new(Srtp::new(&keys.remote)),
                    };
                }
            }
            Err(err) if matches!(self.keys, Keys::Awaited) => {
                self.link.handshake = None;
                self.link.failure = Some(err.to_string());
            }
            // The keys are made: what comes of the handshake now does not matter to the audio.
            Err(err) => {
                tracing::debug!(%err, "the DTLS association is over");
                self.link.handshake = None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
