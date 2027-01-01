//! The network side of a session: its sockets, encryption and where the far end is.

use std::borrow::Cow;
use std::io;
use std::net::SocketAddr;
use std::time::Instant;

use tokio::net::UdpSocket;

use super::Security;
use super::link::{Keys, Link};
use super::rtcp_io::{bind_rtcp, open_rtcp, rtcp_peer, seal_rtcp};
use crate::contract::{AudioEncryption, ErrorStatistics, IceCandidate, IceState};
use crate::media::nat::ice::{Ice, IceTerms, SelectedPair};
use crate::media::nat::lease::Lease;
use crate::media::nat::route::Route;
use crate::media::nat::socket::{Arrival, AudioSocket};
use crate::media::rtp::socket::hear;
use crate::media::security::srtp::Srtp;

/// RFC 5761 §4: RTCP packets multiplexed on the RTP socket have PT in 64..=95.
fn is_rtcp(data: &[u8]) -> bool {
    data.get(1).is_some_and(|b| (64..=95).contains(&(b & 0x7f)))
}

pub(super) struct Wire {
    socket: AudioSocket,
    /// The separate RTCP socket; `None` when RTCP shares the RTP one or cannot run.
    rtcp_socket: Option<UdpSocket>,
    rtcp_port: Option<u16>,
    rtcp_mux: bool,
    remote: SocketAddr,
    /// Where the far end's SDP said its audio is.
    announced_remote: SocketAddr,
    /// The far end's real address is known from a valid packet.
    latched: bool,
    /// The far end has switched the audio off (port 0 in its SDP): nothing at all is sent.
    pub(super) closed: bool,
    pub(super) keys: Keys,
    pub(super) link: Link,
    pub sent_packets: u64,
    pub sent_bytes: u64,
    /// Audio and digits that passed every check.
    pub received_bytes: u64,
    pub errors: ErrorStatistics,
}

impl Wire {
    pub fn new(
        mut socket: AudioSocket,
        remote: SocketAddr,
        rtcp_port: Option<u16>,
        rtcp_mux: bool,
        security: Security,
        ice: Option<&IceTerms>,
    ) -> Self {
        let (link, keys) = Link::new(security, ice);
        // Neither the checks nor the handshake cover a second port.
        if ice.is_none() {
            // Only the checks can tell the far end of this address.
            socket.set_lease(None);
        }
        let one_port = rtcp_mux || ice.is_some() || matches!(keys, Keys::Awaited);
        Self {
            rtcp_socket: (!one_port).then(|| bind_rtcp(socket.as_udp())).flatten(),
            socket,
            rtcp_port,
            rtcp_mux,
            remote,
            announced_remote: remote,
            latched: false,
            closed: false,
            keys,
            link,
            sent_packets: 0,
            sent_bytes: 0,
            received_bytes: 0,
            errors: ErrorStatistics::default(),
        }
    }

    pub async fn receive(&self, buf: &mut [u8]) -> io::Result<(usize, Arrival)> {
        self.socket.receive(buf).await
    }

    /// What the far end has sent, and over which way; `None` when it was about our relay.
    pub fn unwrap<'a>(&mut self, data: &'a [u8], arrival: &Arrival) -> Option<(&'a [u8], Route)> {
        self.socket.unwrap(data, arrival)
    }

    /// Goes on with these addresses on a TURN server, or without any.
    pub fn set_lease(&mut self, lease: Option<Lease>) {
        self.socket.set_lease(lease);
    }

    pub fn has_lost_relay(&self) -> bool {
        self.socket.has_lost_relay()
    }

    pub(super) fn relay_due(&self) -> Option<Instant> {
        self.socket.due()
    }

    pub(super) async fn advance_relay(&mut self) {
        self.socket.advance().await;
    }

    /// Receives on the RTCP socket, or never completes when there is none.
    pub async fn receive_rtcp(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        match &self.rtcp_socket {
            Some(socket) => hear(socket, buf).await,
            None => std::future::pending().await,
        }
    }

    pub fn remote(&self) -> SocketAddr {
        self.path().map_or(self.remote, |path| path.far)
    }

    /// Where the audio goes; `None` while ICE is still looking for a way, or without audio.
    pub(super) fn path(&self) -> Option<Route> {
        if self.closed {
            return None;
        }
        match &self.link.ice {
            Some(ice) => ice.path(),
            None => Some(self.remote.into()),
        }
    }

    /// What ICE has chosen.
    pub fn selected(&self) -> Option<SelectedPair> {
        self.link.ice.as_ref().and_then(Ice::selected)
    }

    /// Sends what is not audio.
    pub(super) async fn send_signal(&mut self, datagram: &[u8], to: Route) {
        // One address of several may well be out of reach.
        if let Err(err) = self.socket.send(datagram, to).await {
            tracing::debug!(%err, ?to, "a check or handshake message was not sent");
        }
    }

    pub fn announced_remote(&self) -> SocketAddr {
        self.announced_remote
    }

    pub fn rtcp_mux(&self) -> bool {
        self.rtcp_mux
    }

    pub fn local_rtcp_port(&self) -> Option<u16> {
        let address = self.rtcp_socket.as_ref()?.local_addr().ok()?;
        Some(address.port())
    }

    pub fn remote_rtcp(&self) -> Option<SocketAddr> {
        rtcp_peer(self.remote, self.rtcp_port, self.rtcp_mux)
    }

    /// Told from the keys in use, not from what was asked for.
    pub fn encryption(&self) -> AudioEncryption {
        match &self.keys {
            Keys::Plain => AudioEncryption::Off,
            Keys::Awaited => AudioEncryption::AwaitingKeys,
            Keys::Ready { origin, send, .. } => AudioEncryption::On {
                keys: *origin,
                suite: send.suite().name(),
            },
        }
    }

    pub fn ice_state(&self) -> IceState {
        match &self.link.ice {
            None => IceState::Off,
            Some(ice) if ice.path().is_none() => IceState::Checking,
            Some(ice) => IceState::Connected {
                ours: ice.selected().map(|pair| IceCandidate {
                    kind: pair.ours.kind().to_string(),
                    address: pair.ours.addr(),
                }),
            },
        }
    }

    pub fn receive_failed(&mut self, err: &io::Error) {
        self.errors.receive_failed += 1;
        self.errors.last_network_error = Some(err.to_string());
    }

    pub fn has_rtcp(&self) -> bool {
        self.rtcp_mux || self.rtcp_socket.is_some()
    }

    /// Whether a datagram from the RTP socket is an RTCP packet.
    pub fn is_muxed_rtcp(&self, data: &[u8]) -> bool {
        self.rtcp_mux && is_rtcp(data)
    }

    /// Whether media from this address is taken. Until the first valid packet latches the source
    /// it may be any address (a PBX behind NAT announcing a private `c=`, or a separate media
    /// server). Afterwards the announced address still counts: see `latch`.
    pub fn accepts(&self, from: SocketAddr) -> bool {
        match &self.link.ice {
            Some(ice) => ice.is_proven(from),
            None => !self.latched || self.is_remote(from) || self.is_announced(from),
        }
    }

    pub(super) fn is_announced(&self, from: SocketAddr) -> bool {
        from.ip() == self.announced_remote.ip()
    }

    pub fn is_remote(&self, from: SocketAddr) -> bool {
        from.ip() == self.remote.ip()
    }

    /// Symmetric RTP, or latching (RFC 7362 describes it): from the first packet that parsed (and, on
    /// an encrypted call, passed SRTP authentication) we send to where it came from, whatever the SDP
    /// said. On a plain call that packet may be anybody's, so the address of the SDP takes the audio
    /// back as soon as it is heard. Behind NAT it never is, and the first source stays.
    pub fn latch(&mut self, from: SocketAddr) {
        // The checks have found the path already.
        if self.link.ice.is_some() {
            return;
        }
        let taken_back = self.is_announced(from) && !self.is_remote(from);
        if self.latched && !taken_back {
            return;
        }
        self.latched = true;
        if from != self.remote {
            tracing::debug!(%from, remote = %self.remote, "RTP source differs from SDP; latching");
            self.remote = from;
        }
    }

    /// The far end moved: its real address has to be learned again.
    pub fn move_to(&mut self, remote: SocketAddr) {
        self.remote = remote;
        self.announced_remote = remote;
        self.latched = false;
    }

    /// Goes on over another socket. The far end is heard from another address now, too, when it is
    /// behind a NAT64 in one of the two networks.
    pub fn replace_socket(&mut self, socket: UdpSocket) {
        if self.rtcp_socket.is_some() {
            self.rtcp_socket = bind_rtcp(&socket);
        }
        self.socket.replace(socket);
        self.latched = false;
    }

    /// Switches the audio off, or on again. It starts with a pause, so that nothing is overdue.
    pub fn set_closed(&mut self, closed: bool) {
        self.closed = closed;
        self.link.sent();
    }

    pub fn rekey_receive(&mut self, receive: Srtp) {
        if let Keys::Ready { receive: old, .. } = &mut self.keys {
            **old = receive;
        }
    }

    /// An incoming datagram as plain RTP: decrypted and checked when the call is encrypted (RFC 3711
    /// section 3.3). Packets that fail the check (forged, damaged, replayed) give `None`.
    pub fn open<'a>(&mut self, data: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        match &mut self.keys {
            Keys::Ready { receive, .. } => receive.unprotect(data).map(Cow::Owned),
            Keys::Plain => Some(Cow::Borrowed(data)),
            Keys::Awaited => None,
        }
    }

    pub fn open_rtcp<'a>(&mut self, data: &'a [u8]) -> Option<Cow<'a, [u8]>> {
        match &mut self.keys {
            Keys::Ready { receive, .. } => open_rtcp(Some(receive), data),
            Keys::Plain => open_rtcp(None, data),
            Keys::Awaited => None,
        }
    }

    /// Sends an RTP packet, encrypted on SRTP calls; returns whether it went out.
    pub async fn send(&mut self, packet: Vec<u8>) -> bool {
        let Some(path) = self.path() else {
            return false;
        };
        let sealed = match &mut self.keys {
            Keys::Ready { send, .. } => send.protect(&packet),
            Keys::Plain => Some(packet),
            // Not one packet may go out unprotected.
            Keys::Awaited => return false,
        };
        let Some(sealed) = sealed else {
            self.errors.send_failed += 1;
            tracing::warn!("SRTP could not protect a packet; it was not sent");
            return false;
        };
        match self.socket.send(&sealed, path).await {
            Ok(()) => {
                self.link.sent();
                self.sent_packets += 1;
                self.sent_bytes += sealed.len() as u64;
                true
            }
            Err(err) => {
                tracing::debug!(%err, "RTP send failed");
                self.errors.send_failed += 1;
                self.errors.last_network_error = Some(err.to_string());
                false
            }
        }
    }

    /// Returns whether the report went out.
    pub async fn send_rtcp(&mut self, packet: Vec<u8>) -> bool {
        let Some(path) = self.path() else {
            return false;
        };
        let srtp = match &mut self.keys {
            Keys::Ready { send, .. } => Some(&mut **send),
            Keys::Plain => None,
            Keys::Awaited => return false,
        };
        let Some(sealed) = seal_rtcp(srtp, packet) else {
            return false;
        };
        let sent = if self.rtcp_mux {
            self.socket.send(&sealed, path).await
        } else {
            let peer = rtcp_peer(path.far, self.rtcp_port, false);
            let (Some(socket), Some(peer)) = (&self.rtcp_socket, peer) else {
                return false;
            };
            socket.send_to(&sealed, peer).await.map(drop)
        };
        if let Err(err) = sent {
            tracing::debug!(%err, "RTCP send failed");
            return false;
        }
        // On a shared port the report keeps the audio's way open as well.
        if self.rtcp_mux {
            self.link.sent();
        }
        true
    }
}
