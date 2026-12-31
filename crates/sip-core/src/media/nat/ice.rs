//! ICE (RFC 8445): both sides name the addresses they may be reached at, try every pair and send
//! the audio where the checks came through. One component, so RTCP has to share the port.

use std::fmt;
use std::net::SocketAddr;
use std::time::Instant;

use is::stun::{StunMessage, StunPacket};
use is::{Candidate, CandidateKind, IceAgent, IceAgentEvent, IceCreds, Protocol};

use super::route::Route;
use crate::error::{SipError, SipResult};
use crate::media::sdp::candidates::IceDescription;

/// The two addresses the checks have chosen for the audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPair {
    /// Which checks these were: the name in our description.
    pub ufrag: String,
    pub ours: Candidate,
    pub theirs: SocketAddr,
    /// We are the side that chooses.
    pub controlling: bool,
}

impl SelectedPair {
    /// The audio goes over a TURN server of ours.
    pub fn is_relayed(&self) -> bool {
        self.ours.kind() == CandidateKind::Relayed
    }
}

fn unusable(err: impl fmt::Display) -> SipError {
    SipError::Sip(format!("ICE cannot use our address: {err}"))
}

impl IceDescription {
    /// Ours, with new credentials: the address of the socket, the one a STUN server saw and the one a
    /// TURN server has lent us, at most one of each kind of IP.
    pub fn ours(
        local: SocketAddr,
        public: Option<SocketAddr>,
        relayed: &[SocketAddr],
    ) -> SipResult<Self> {
        let IceCreds { ufrag, pass } = IceCreds::new();
        let mut candidates = vec![Candidate::host(local, "udp").map_err(unusable)?];
        if let Some(public) = public.filter(|public| *public != local) {
            // Behind a NAT64 the far end sees IPv4 and we have none. It gets that address to try, and
            // our own checks go out from the other one.
            let same_kind = public.is_ipv4() == local.is_ipv4();
            let base = if same_kind { local } else { public };
            let seen = Candidate::server_reflexive(public, base, "udp").map_err(unusable)?;
            candidates.push(seen);
        }
        for relayed in relayed {
            candidates.push(Candidate::relayed(*relayed, local, "udp").map_err(unusable)?);
        }
        Ok(Self {
            ufrag,
            password: pass,
            candidates,
            lite: false,
            chosen: None,
        })
    }

    /// This description in a later offer or answer: once the checks are over it names only the
    /// address they have chosen, which is returned too (RFC 8839 sections 4.4.1.2.2 and 4.4.2).
    /// `asked` is the offer that is being answered; it may already name an address the checks here
    /// are not done with. `None`: there is nothing chosen yet.
    pub fn settled(
        &self,
        pair: Option<&SelectedPair>,
        asked: Option<&Self>,
    ) -> Option<(Self, SocketAddr)> {
        let named = asked.and_then(|offer| offer.chosen);
        let selected = pair.map(|pair| &pair.ours);
        let ours = selected
            .into_iter()
            .chain(&self.candidates)
            .find(|candidate| Some(candidate.addr()) == named)
            .or(selected)?;
        let chosen = pair.filter(|pair| pair.controlling && asked.is_none());
        let settled = Self {
            candidates: vec![ours.clone()],
            chosen: chosen.map(|pair| pair.theirs),
            ..self.clone()
        };
        Some((settled, ours.addr()))
    }

    /// The addresses of ours that a TURN server has lent us.
    pub fn relayed(&self) -> Vec<SocketAddr> {
        let candidates = self.candidates.iter();
        let relayed = candidates.filter(|candidate| candidate.kind() == CandidateKind::Relayed);
        relayed.map(Candidate::addr).collect()
    }

    /// The TURN server has taken its addresses back: nobody is told of them any more.
    pub fn forget_relayed(&mut self) {
        let is_ours = |candidate: &Candidate| candidate.kind() != CandidateKind::Relayed;
        self.candidates.retain(is_ours);
    }

    fn credentials(&self) -> IceCreds {
        IceCreds {
            ufrag: self.ufrag.clone(),
            pass: self.password.clone(),
        }
    }
}

/// Everything the checks need: both descriptions, and which side has the last word.
#[derive(Debug, Clone)]
pub struct IceTerms {
    pub ours: IceDescription,
    pub theirs: IceDescription,
    /// The address our socket has on this device.
    pub local: SocketAddr,
    /// We made the first offer of the call.
    pub we_offered: bool,
}

/// The running checks of one call.
pub struct Ice {
    agent: IceAgent,
    local: SocketAddr,
    /// Our addresses on a TURN server.
    relayed: Vec<SocketAddr>,
    /// Where the audio goes; `None` until a check has come through.
    path: Option<Route>,
    /// Addresses of the far end that have passed a check.
    proven: Vec<SocketAddr>,
    /// Under which address of ours each address of the far end has seen our checks.
    seen: Vec<(Route, SocketAddr)>,
    selected: Option<SelectedPair>,
    /// The agent has a clock only once it has been told the time, so the first step is ours.
    begun: bool,
}

impl Ice {
    pub fn new(terms: &IceTerms) -> Self {
        let mut agent = IceAgent::new(terms.ours.credentials());
        // Who made the offer decides, but never a lite far end (RFC 8445 section 6.1.1).
        agent.set_controlling(terms.we_offered || terms.theirs.lite);
        for candidate in &terms.ours.candidates {
            agent.add_local_candidate(candidate.clone());
        }
        agent.set_remote_credentials(terms.theirs.credentials());
        for candidate in &terms.theirs.candidates {
            agent.add_remote_candidate(candidate.clone());
        }
        Self {
            agent,
            local: terms.local,
            relayed: terms.ours.relayed(),
            path: None,
            proven: Vec::new(),
            seen: Vec::new(),
            selected: None,
            begun: false,
        }
    }

    /// The checks start anew, for example from another network. The audio stays on the old path
    /// until there is a better one (RFC 8445 section 12.1).
    pub fn restart(&mut self, terms: &IceTerms) {
        let (path, proven) = (self.path, std::mem::take(&mut self.proven));
        *self = Self {
            path,
            proven,
            ..Self::new(terms)
        };
    }

    pub fn path(&self) -> Option<Route> {
        self.path
    }

    pub fn selected(&self) -> Option<SelectedPair> {
        self.selected.clone()
    }

    /// Notes which address of ours leads to `theirs`.
    fn select(&mut self, theirs: Route) {
        let seen = self.seen.iter().find(|(from, _)| *from == theirs);
        let seen = seen.map_or(self.local, |(_, ours)| *ours);
        let ours = self.relayed_to(theirs).unwrap_or(seen);
        let mut candidates = self.agent.local_candidates();
        let Some(ours) = candidates.find(|candidate| candidate.addr() == ours) else {
            tracing::debug!(%ours, "ICE has chosen an address of ours that has no candidate");
            return;
        };
        self.selected = Some(SelectedPair {
            ufrag: self.agent.local_credentials().ufrag.clone(),
            ours,
            theirs: theirs.far,
            controlling: self.agent.controlling(),
        });
    }

    /// Whether audio from this address may be the far end's.
    pub fn is_proven(&self, from: SocketAddr) -> bool {
        self.path.is_some_and(|path| path.far == from) || self.proven.contains(&from)
    }

    /// Takes a STUN message; one that is not about these checks is ignored.
    pub fn receive(&mut self, data: &[u8], from: Route, now: Instant) {
        // The checks tell the two ways apart by the address of ours that they came to.
        let ours = if from.relayed {
            self.relayed_to(from)
        } else {
            Some(self.local)
        };
        let Some(ours) = ours else {
            return;
        };
        let message = match StunMessage::parse(data) {
            Ok(message) if self.agent.accepts_message(&message) => message,
            Ok(_) => return,
            Err(err) => {
                tracing::debug!(%err, "a STUN message that cannot be read");
                return;
            }
        };
        if message.is_successful_binding_response()
            && let Some(seen) = message.mapped_address()
        {
            self.seen.retain(|(theirs, _)| *theirs != from);
            self.seen.push((from, seen));
        }
        let packet = StunPacket {
            proto: Protocol::Udp,
            source: from.far,
            destination: ours,
            message,
        };
        self.agent.handle_packet(now, packet);
    }

    /// Goes on with the checks and returns what has to be sent for them.
    pub fn advance(&mut self, now: Instant) -> Vec<(Vec<u8>, Route)> {
        self.begun = true;
        self.agent.handle_timeout(now);
        while let Some(event) = self.agent.poll_event() {
            match event {
                IceAgentEvent::DiscoveredRecv { source, .. } => {
                    if !self.proven.contains(&source) {
                        self.proven.push(source);
                    }
                }
                IceAgentEvent::NominatedSend {
                    source,
                    destination,
                    ..
                } => {
                    let route = self.route(source, destination);
                    tracing::info!(
                        %destination,
                        relayed = route.relayed,
                        "ICE has found the path of the audio"
                    );
                    self.path = Some(route);
                    self.select(route);
                }
                IceAgentEvent::IceConnectionStateChange(state) => {
                    tracing::debug!(?state, "ICE");
                }
                IceAgentEvent::IceRestart(_) => {}
            }
        }
        let mut out = Vec::new();
        while let Some(packet) = self.agent.poll_transmit() {
            let route = self.route(packet.source, packet.destination);
            // Our socket has one kind of IP; what it reaches of the other stands there translated.
            if !route.relayed && route.far.is_ipv4() != self.local.is_ipv4() {
                continue;
            }
            out.push((Vec::from(packet.contents), route));
        }
        out
    }

    /// The way from one of our addresses to one of theirs.
    fn route(&self, ours: SocketAddr, far: SocketAddr) -> Route {
        Route {
            far,
            relayed: self.relayed.contains(&ours),
        }
    }

    /// The address on the TURN server that `route` leads over: the one of the same kind of IP.
    fn relayed_to(&self, route: Route) -> Option<SocketAddr> {
        let same_kind = |ours: &&SocketAddr| ours.is_ipv4() == route.far.is_ipv4();
        let relayed = self.relayed.iter().filter(|_| route.relayed);
        relayed.copied().find(|ours| same_kind(&ours))
    }

    /// When to go on. The first checks are due at once: behind NAT nobody reaches us before them.
    pub fn due(&mut self) -> Option<Instant> {
        if self.begun {
            self.agent.poll_timeout()
        } else {
            Some(Instant::now())
        }
    }
}

#[cfg(test)]
mod tests;
