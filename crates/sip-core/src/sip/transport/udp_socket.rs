//! A UDP socket of the engine. RFC 3261 section 18.1.1: a SIP message may fill a whole datagram.
//!
//! WORKAROUND(rsipstack 0.8.13): it reads 8 KiB of a datagram, so a longer message (a list of twenty
//! parking places) is read here and handed to the endpoint directly. Delete when it reads 64 KiB:
//! `Introduced`, `connection_to` and what calls them. The filter for strangers (`Door`) stays.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex as SyncMutex, PoisonError};

use rsipstack::platform::CancellationToken;
use rsipstack::platform::net::UdpSocket as PlatformSocket;
use rsipstack::sip::SipMessage;
use rsipstack::sip::transport::Transport;
use rsipstack::transport::channel::ChannelConnection;
use rsipstack::transport::connection::{SipConnection, TransportSender};
use rsipstack::transport::udp::UdpConnection;
use rsipstack::transport::{SipAddr, TransportEvent};
use tokio::net::UdpSocket;
use tokio::sync::{Mutex, mpsc};

use super::TrustedPeers;
use super::known_dialogs::KnownDialogs;
use crate::error::{SipError, SipResult};
use crate::media::rtp::socket;

/// The longest datagram there can be.
const MAX_DATAGRAM: usize = 65_535;

/// Only names a peer to `rsipstack`; it never reaches the endpoint or the network.
const INTRODUCTION: &[u8] = b"OPTIONS sip:peer.invalid SIP/2.0\r\nVia: SIP/2.0/UDP peer.invalid;branch=z9hG4bKpeer\r\nFrom: <sip:peer.invalid>;tag=peer\r\nTo: <sip:peer.invalid>\r\nCall-ID: peer\r\nCSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n";

/// What the endpoint has to serve for one UDP socket.
pub(super) struct UdpListener {
    pub socket: SipConnection,
    /// Brings the messages that are too long for `rsipstack`.
    pub long_messages: SipConnection,
}

pub(super) async fn open(
    local: SocketAddr,
    trusted_peers: TrustedPeers,
    cancel: CancellationToken,
) -> SipResult<UdpListener> {
    // Opened as the audio sockets are, so that the IPv6 one is the same on every system.
    let socket = socket::bind_udp(local).map_err(refused)?;
    let socket = UdpSocket::from_std(socket).map_err(refused)?;
    let socket = Arc::new(socket);
    let (long, incoming) = mpsc::unbounded_channel();
    // Nothing is ever sent through the courier: answers go out by the connection in the event.
    let (unused, _) = mpsc::unbounded_channel();
    let address = SipAddr {
        r#type: Some(Transport::Udp),
        addr: socket.local_addr().map_err(refused)?.into(),
    };
    let courier =
        ChannelConnection::create_connection(incoming, unused, address, Some(cancel.clone()))
            .await
            .map_err(refused)?;
    let whole = WholeDatagrams {
        socket,
        buffer: Mutex::new(vec![0; MAX_DATAGRAM]),
        long,
        door: Arc::new(Door {
            trusted_peers,
            dialogs: SyncMutex::default(),
        }),
    };
    let connection = UdpConnection::from_socket(Arc::new(whole), None, Some(cancel))
        .await
        .map_err(refused)?;
    Ok(UdpListener {
        socket: connection.into(),
        long_messages: SipConnection::Channel(courier),
    })
}

fn refused(err: impl std::fmt::Display) -> SipError {
    SipError::Sip(err.to_string())
}

/// Decides which datagrams are read at all: strangers get no answer and take up no memory.
struct Door {
    trusted_peers: TrustedPeers,
    dialogs: SyncMutex<KnownDialogs>,
}

impl Door {
    fn admits(&self, datagram: &[u8], from: SocketAddr) -> bool {
        let trusted = self.trusted_peers.is_trusted(from.ip());
        let mut dialogs = self.dialogs.lock().unwrap_or_else(PoisonError::into_inner);
        if trusted {
            dialogs.note(datagram);
        }
        trusted || dialogs.admits(datagram)
    }

    fn sent(&self, datagram: &[u8]) {
        let mut dialogs = self.dialogs.lock().unwrap_or_else(PoisonError::into_inner);
        dialogs.note(datagram);
    }
}

/// Reads whole datagrams, and passes on by itself those that do not fit the reader's buffer.
struct WholeDatagrams {
    socket: Arc<UdpSocket>,
    buffer: Mutex<Vec<u8>>,
    long: TransportSender,
    door: Arc<Door>,
}

impl WholeDatagrams {
    async fn deliver(&self, datagram: &[u8], from: SocketAddr) -> SipResult<()> {
        let message = SipMessage::try_from(datagram).map_err(refused)?;
        let message =
            SipConnection::update_msg_received(message, from, Transport::Udp).map_err(refused)?;
        let connection =
            connection_to(Arc::clone(&self.socket), Arc::clone(&self.door), from).await?;
        let source = SipAddr {
            r#type: Some(Transport::Udp),
            addr: from.into(),
        };
        self.long
            .send(TransportEvent::Incoming(message, connection, source))
            .map_err(refused)
    }
}

#[async_trait::async_trait]
impl PlatformSocket for WholeDatagrams {
    async fn recv_from(&self, buf: &mut [u8]) -> rsipstack::Result<(usize, SocketAddr)> {
        let mut whole = self.buffer.lock().await;
        loop {
            let (len, from) = socket::hear(&self.socket, &mut whole).await?;
            let datagram = &whole[..len];
            if !self.door.admits(datagram, from) {
                tracing::debug!(%from, len, "dropped a datagram of a stranger");
                continue;
            }
            if let Some(fits) = buf.get_mut(..len) {
                fits.copy_from_slice(datagram);
                return Ok((len, from));
            }
            if let Err(err) = self.deliver(datagram, from).await {
                tracing::debug!(%from, len, %err, "dropped a long datagram that is no SIP message");
            }
        }
    }

    async fn send_to(&self, buf: &[u8], addr: SocketAddr) -> rsipstack::Result<usize> {
        self.door.sent(buf);
        Ok(self.socket.send_to(buf, addr).await?)
    }

    fn local_addr(&self) -> rsipstack::Result<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }
}

/// The engine trusts a request by the address its connection names, and only the reader of
/// `rsipstack` can write one there. So it reads one message from that peer.
async fn connection_to(
    socket: Arc<UdpSocket>,
    door: Arc<Door>,
    peer: SocketAddr,
) -> SipResult<SipConnection> {
    let introduced = Introduced {
        socket,
        door,
        peer: Mutex::new(Some(peer)),
    };
    let reader = UdpConnection::from_socket(Arc::new(introduced), None, None)
        .await
        .map_err(refused)?;
    let (events, mut heard) = mpsc::unbounded_channel();
    tokio::select! {
        ended = reader.serve_loop(events) => ended.map_err(refused)?,
        event = heard.recv() => if let Some(TransportEvent::Incoming(_, connection, _)) = event {
            return Ok(connection);
        },
    }
    Err(SipError::Sip(String::from(
        "the peer of a long datagram was not taken in",
    )))
}

/// Receives the introduction of one peer, and sends through the real socket.
struct Introduced {
    socket: Arc<UdpSocket>,
    door: Arc<Door>,
    peer: Mutex<Option<SocketAddr>>,
}

#[async_trait::async_trait]
impl PlatformSocket for Introduced {
    async fn recv_from(&self, buf: &mut [u8]) -> rsipstack::Result<(usize, SocketAddr)> {
        let peer = self.peer.lock().await.take();
        match (peer, buf.get_mut(..INTRODUCTION.len())) {
            (Some(peer), Some(fits)) => {
                fits.copy_from_slice(INTRODUCTION);
                Ok((INTRODUCTION.len(), peer))
            }
            _ => std::future::pending().await,
        }
    }

    async fn send_to(&self, buf: &[u8], addr: SocketAddr) -> rsipstack::Result<usize> {
        self.door.sent(buf);
        Ok(self.socket.send_to(buf, addr).await?)
    }

    fn local_addr(&self) -> rsipstack::Result<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }
}
