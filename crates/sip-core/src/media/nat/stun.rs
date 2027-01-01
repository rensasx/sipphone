//! What we ask a STUN server (RFC 8489): under which address the world sees our audio socket. Also
//! the small messages between the two sides of a call: the one that keeps an ICE path open, and the
//! check that a call with DTLS but without ICE begins with (RFC 5763 section 6.7.2).

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::UdpSocket;

use super::message::{Id, Message, message, push_address, push_attribute, random_id};
use crate::error::{SipError, SipResult};

/// How often the question is asked, and how long each time waits for the answer. A server that is
/// down delays a call by the product of the two.
pub const ATTEMPTS: u32 = 3;
pub const ATTEMPT_WAIT: Duration = Duration::from_millis(500);

const BINDING_REQUEST: u16 = 0x0001;
const BINDING_INDICATION: u16 = 0x0011;
const BINDING_SUCCESS: u16 = 0x0101;
const BINDING_ERROR: u16 = 0x0111;
const MAPPED_ADDRESS: u16 = 0x0001;
pub(super) const ERROR_CODE: u16 = 0x0009;
const UNKNOWN_ATTRIBUTES: u16 = 0x000a;
pub(super) const XOR_MAPPED_ADDRESS: u16 = 0x0020;
/// 420 "Unknown Attribute", as class and number (RFC 8489 section 6.3.1).
const UNKNOWN_ATTRIBUTE: [u8; 4] = [0, 0, 4, 20];

/// The answer to a check without credentials that came from `from`: where we see it. `None` when
/// `data` is something else.
pub fn answer(data: &[u8], from: SocketAddr) -> Option<Vec<u8>> {
    let asked = Message::read(data).filter(|asked| asked.kind == BINDING_REQUEST)?;
    let id = asked.id;
    let unknown: Vec<u8> = asked.unknown(&[]).flat_map(u16::to_be_bytes).collect();
    if !unknown.is_empty() {
        let mut out = message(BINDING_ERROR, id);
        push_attribute(&mut out, ERROR_CODE, &UNKNOWN_ATTRIBUTE);
        push_attribute(&mut out, UNKNOWN_ATTRIBUTES, &unknown);
        return Some(out);
    }
    let mut out = message(BINDING_SUCCESS, id);
    push_address(&mut out, XOR_MAPPED_ADDRESS, id, from);
    Some(out)
}

/// A message nobody answers. It keeps a path that ICE has found open (RFC 8445 section 11).
pub fn keep_alive() -> SipResult<Vec<u8>> {
    Ok(message(BINDING_INDICATION, random_id()?))
}

/// One question to a STUN server. Its random id is what an answer is recognized by.
#[derive(Debug)]
pub struct Query {
    id: Id,
}

impl Query {
    pub fn new() -> SipResult<Self> {
        Ok(Self { id: random_id()? })
    }

    pub fn request(&self) -> Vec<u8> {
        message(BINDING_REQUEST, self.id)
    }

    /// Our public address, when `data` is the answer to this question.
    pub fn read(&self, data: &[u8]) -> Option<SocketAddr> {
        let answer = Message::read(data)?;
        if answer.kind != BINDING_SUCCESS || answer.id != self.id {
            return None;
        }
        // Only a server from before RFC 5389 sends the plain one alone.
        let hidden = answer.address(XOR_MAPPED_ADDRESS);
        hidden.or_else(|| answer.plain_address(MAPPED_ADDRESS))
    }
}

/// Asks `server` for the public address of `socket`, before anything else uses the socket.
pub async fn public_address(socket: &UdpSocket, server: SocketAddr) -> SipResult<SocketAddr> {
    let query = Query::new()?;
    let mut buf = [0u8; 1024];
    for _ in 0..ATTEMPTS {
        socket
            .send_to(&query.request(), server)
            .await
            .map_err(|err| SipError::Sip(format!("cannot ask {server} (STUN): {err}")))?;
        let answer = tokio::time::timeout(ATTEMPT_WAIT, async {
            loop {
                match socket.recv_from(&mut buf).await {
                    Ok((len, from)) if from == server => {
                        if let Some(address) = query.read(&buf[..len]) {
                            return address;
                        }
                    }
                    Ok(_) => {}
                    // Windows says so when an earlier datagram of this socket found no listener;
                    // the answer may be next.
                    Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {}
                    Err(err) => {
                        tracing::debug!(%err, "STUN receive error");
                        tokio::time::sleep(ATTEMPT_WAIT).await;
                    }
                }
            }
        });
        if let Ok(address) = answer.await {
            return Ok(address);
        }
    }
    Err(SipError::Sip(format!(
        "the STUN server {server} does not answer"
    )))
}

#[cfg(test)]
mod tests;
