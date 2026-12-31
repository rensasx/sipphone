//! The way a datagram takes to the far end, or has taken from it.

use std::net::SocketAddr;

/// An address of the far end, reached straight from our socket or by way of our TURN server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub far: SocketAddr,
    pub relayed: bool,
}

impl Route {
    pub fn relayed(far: SocketAddr) -> Self {
        Self { far, relayed: true }
    }
}

impl From<SocketAddr> for Route {
    /// Straight from our socket.
    fn from(far: SocketAddr) -> Self {
        Self {
            far,
            relayed: false,
        }
    }
}
