//! The audio socket of a call and, when the line has one, its address on a TURN server.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::time::sleep_until;

use super::lease::Lease;
use super::route::Route;
use super::stun::Query;
use crate::media::rtp::socket::hear;

/// How often the way to a STUN server is used before the call needs it (RFC 8445 section 11).
const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// What the far end may send before the call has begun, such as its first ICE checks.
const MAX_EARLY: usize = 64;
const MAX_DATAGRAM: usize = 2048;

/// Where something has come from.
#[derive(Debug)]
pub enum Arrival {
    Direct(SocketAddr),
    /// The TURN server; who sent it, the message says.
    Leased,
    /// The connection to the TURN server has ended.
    Cut(io::Error),
}

impl From<SocketAddr> for Arrival {
    fn from(from: SocketAddr) -> Self {
        Self::Direct(from)
    }
}

pub struct AudioSocket {
    socket: UdpSocket,
    lease: Option<Box<Lease>>,
    /// Came while the call was still ringing.
    early: Mutex<VecDeque<(Vec<u8>, SocketAddr)>>,
}

impl From<UdpSocket> for AudioSocket {
    fn from(socket: UdpSocket) -> Self {
        Self {
            socket,
            lease: None,
            early: Mutex::default(),
        }
    }
}

fn take_in(buf: &mut [u8], data: &[u8]) -> usize {
    let len = data.len().min(buf.len());
    buf[..len].copy_from_slice(&data[..len]);
    len
}

impl AudioSocket {
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// The bare socket, for what has nothing to do with the relay.
    pub fn as_udp(&self) -> &UdpSocket {
        &self.socket
    }

    /// Goes on over another socket; the address on the TURN server stays.
    pub fn replace(&mut self, socket: UdpSocket) {
        self.socket = socket;
    }

    /// Goes on with these addresses on a TURN server, or without any. The old ones are given back.
    pub fn set_lease(&mut self, lease: Option<Lease>) {
        self.lease = lease.map(Box::new);
    }

    /// Our addresses on the TURN server.
    pub fn relayed(&self) -> &[SocketAddr] {
        self.lease.as_ref().map_or(&[], |lease| lease.addresses())
    }

    /// The addresses on the TURN server were ours and are no longer.
    pub fn has_lost_relay(&self) -> bool {
        self.lease.as_ref().is_some_and(|lease| lease.is_lost())
    }

    pub async fn receive(&self, buf: &mut [u8]) -> io::Result<(usize, Arrival)> {
        let early = self.early.lock();
        let early = early.unwrap_or_else(PoisonError::into_inner).pop_front();
        if let Some((data, from)) = early {
            return Ok((take_in(buf, &data), from.into()));
        }
        self.receive_new(buf).await
    }

    async fn receive_new(&self, buf: &mut [u8]) -> io::Result<(usize, Arrival)> {
        let leased = async {
            match &self.lease {
                Some(lease) => lease.receive().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            received = hear(&self.socket, buf) => {
                received.map(|(len, from)| (len, from.into()))
            }
            message = leased => Ok(match message {
                Ok(message) => (take_in(buf, &message), Arrival::Leased),
                Err(err) => (0, Arrival::Cut(err)),
            }),
        }
    }

    /// What the far end has sent, and over which way; `None` when it was about the relay itself.
    pub fn unwrap<'a>(&mut self, data: &'a [u8], arrival: &Arrival) -> Option<(&'a [u8], Route)> {
        let message = match arrival {
            Arrival::Direct(from) => return Some((data, Route::from(*from))),
            Arrival::Leased => Ok(data),
            Arrival::Cut(err) => Err(err),
        };
        let (far, data) = self.lease.as_mut()?.read(message)?;
        Some((data, Route::relayed(far)))
    }

    pub async fn send(&mut self, datagram: &[u8], to: Route) -> io::Result<()> {
        if !to.relayed {
            return self.socket.send_to(datagram, to.far).await.map(drop);
        }
        let lease = self.lease.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        lease.send(datagram, to.far).await
    }

    /// Does what the relay has to do now.
    pub async fn advance(&mut self) {
        if let Some(lease) = &mut self.lease {
            lease.advance().await;
        }
    }

    /// When `advance` has something to do.
    pub fn due(&self) -> Option<Instant> {
        self.lease.as_ref()?.due()
    }

    /// Keeps the addresses that the far end was told while it has not answered yet: the one that the
    /// server at `stun` has seen, and those on the TURN server (RFC 8445 section 5.1.1.4). Never ends;
    /// may be dropped at any time.
    pub async fn keep(&mut self, stun: Option<SocketAddr>) -> std::convert::Infallible {
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut asks_at = stun.map(|_| tokio::time::Instant::now() + KEEP_ALIVE);
        loop {
            let relay_due = self.due().map(Into::into);
            let due = [asks_at, relay_due].into_iter().flatten().min();
            let due = async {
                match due {
                    Some(due) => sleep_until(due).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                received = self.receive_new(&mut buf) => match received {
                    Ok((_, Arrival::Direct(from))) if Some(from) == stun => {}
                    Ok((len, Arrival::Direct(from))) => self.put_by(&buf[..len], from),
                    // Nobody has been let in there yet.
                    Ok((len, arrival)) => drop(self.unwrap(&buf[..len], &arrival)),
                    Err(err) => {
                        tracing::debug!(%err, "RTP receive error while ringing");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                },
                () = due => {
                    self.advance().await;
                    if let (Some(stun), Some(at)) = (stun, asks_at)
                        && at <= tokio::time::Instant::now()
                    {
                        asks_at = Some(tokio::time::Instant::now() + KEEP_ALIVE);
                        self.ask_again(stun).await;
                    }
                }
            }
        }
    }

    fn put_by(&self, data: &[u8], from: SocketAddr) {
        let early = self.early.lock();
        let mut early = early.unwrap_or_else(PoisonError::into_inner);
        if early.len() == MAX_EARLY {
            early.pop_front();
        }
        early.push_back((data.to_vec(), from));
    }

    async fn ask_again(&self, stun: SocketAddr) {
        let asked = match Query::new() {
            Ok(query) => self.socket.send_to(&query.request(), stun).await,
            Err(err) => Err(io::Error::other(err)),
        };
        if let Err(err) = asked {
            tracing::debug!(%err, "our public address is not kept open");
        }
    }
}
