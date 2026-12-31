//! DTLS-SRTP (RFC 5763, RFC 5764): the two sides make the SRTP keys in a handshake on the audio
//! socket. Each shows a certificate of its own making, and the SDP says which one it has to be.

mod identity;

use std::fmt;
use std::sync::Arc;
use std::time::Instant;

pub use identity::Identity;

use dimpl::{Config, Dtls, KeyingMaterial, Output, SrtpProfile};
use zeroize::Zeroizing;

use super::sdes::SrtpKeys;
use crate::error::{SipError, SipResult};
use crate::media::sdp::certificate::{Fingerprint, Setup};
use crate::media::sdp::keys::{Crypto, MasterKey, Suite};

/// First room for an outgoing datagram; the handshake asks for more when it needs it.
const DATAGRAM: usize = 2048;

/// Our side of the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// We open it.
    Client,
    Server,
}

impl Role {
    /// Ours when we answer this offer. Given the choice we open the handshake, as RFC 5763 section 5
    /// recommends: the path is open for us as soon as the answer is sent.
    pub fn answering(offer: Option<Setup>) -> Self {
        match offer {
            Some(Setup::ActPass | Setup::Passive) => Self::Client,
            Some(Setup::Active) | None => Self::Server,
        }
    }

    /// Ours when our `actpass` offer got this answer.
    pub fn answered(answer: Option<Setup>) -> Self {
        match answer {
            Some(Setup::Active) => Self::Server,
            Some(Setup::Passive | Setup::ActPass) | None => Self::Client,
        }
    }

    pub fn setup(self) -> Setup {
        match self {
            Self::Client => Setup::Active,
            Self::Server => Setup::Passive,
        }
    }
}

fn failed(err: impl fmt::Display) -> SipError {
    SipError::Sip(format!("the encryption handshake failed: {err}"))
}

/// What a step of the handshake brought.
#[derive(Default)]
pub struct Progress {
    pub datagrams: Vec<Vec<u8>>,
    pub keys: Option<SrtpKeys>,
}

/// The handshake of one call. It lives as long as the call: the far end may miss our last message
/// and ask for it again.
pub struct Handshake {
    dtls: Dtls,
    role: Role,
    /// The certificate the far end has to show.
    expected: Fingerprint,
    verified: bool,
    due: Option<Instant>,
}

impl fmt::Debug for Handshake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handshake")
            .field("role", &self.role)
            .field("expected", &self.expected)
            .field("verified", &self.verified)
            .finish_non_exhaustive()
    }
}

impl Handshake {
    /// Whether the far end has to open the handshake.
    pub fn is_passive(&self) -> bool {
        self.role == Role::Server
    }

    pub fn new(
        identity: Identity,
        role: Role,
        expected: Fingerprint,
        now: Instant,
    ) -> SipResult<Self> {
        let config = Config::builder().build().map_err(failed)?;
        let mut dtls = Dtls::new_12(Arc::new(config), identity.0, now);
        dtls.set_active(role == Role::Client);
        Ok(Self {
            dtls,
            role,
            expected,
            verified: false,
            due: Some(now),
        })
    }

    /// Takes a datagram of the far end. An error is final.
    pub fn receive(&mut self, data: &[u8], now: Instant) -> SipResult<Progress> {
        let mut progress = self.advance(now)?;
        self.dtls.handle_packet(data).map_err(failed)?;
        let more = self.drain()?;
        progress.datagrams.extend(more.datagrams);
        progress.keys = progress.keys.or(more.keys);
        Ok(progress)
    }

    /// Repeats what got lost. An error is final.
    pub fn advance(&mut self, now: Instant) -> SipResult<Progress> {
        self.dtls.handle_timeout(now).map_err(failed)?;
        self.drain()
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    fn drain(&mut self) -> SipResult<Progress> {
        let mut progress = Progress::default();
        let mut buf = vec![0u8; DATAGRAM];
        loop {
            match self.dtls.poll_output(&mut buf) {
                Output::Packet(packet) => progress.datagrams.push(packet.to_vec()),
                Output::BufferTooSmall { needed } => buf.resize(needed, 0),
                Output::Timeout(at) => {
                    self.due = Some(at);
                    return Ok(progress);
                }
                Output::PeerCert(certificate) => {
                    // The SDP vouches for the certificate, nobody else does (RFC 5763 section 5).
                    if Fingerprint::of(certificate) != self.expected {
                        return Err(failed("the far end is not who the call says it is"));
                    }
                    self.verified = true;
                }
                // No key is used that was not made with the right certificate.
                Output::KeyingMaterial(..) if !self.verified => {
                    return Err(failed("the far end showed no certificate"));
                }
                Output::KeyingMaterial(material, profile) => {
                    progress.keys = Some(keys_from(&material, profile, self.role)?);
                }
                _ => {}
            }
        }
    }
}

/// Splits what the handshake exported: both keys, then both salts, the client's first
/// (RFC 5764 section 4.2).
fn keys_from(material: &KeyingMaterial, profile: SrtpProfile, role: Role) -> SipResult<SrtpKeys> {
    let suite = match profile {
        SrtpProfile::AES128_CM_SHA1_80 => Suite::Aes128Sha1_80,
        SrtpProfile::AEAD_AES_128_GCM => Suite::Aead128Gcm,
        SrtpProfile::AEAD_AES_256_GCM => Suite::Aead256Gcm,
        other => return Err(failed(format!("unknown SRTP profile {other}"))),
    };
    let (key_len, salt_len) = (suite.key_len(), suite.salt_len());
    let side = |index: usize| {
        let key = index * key_len;
        let salt = 2 * key_len + index * salt_len;
        let mut bytes = Zeroizing::new(Vec::with_capacity(key_len + salt_len));
        bytes.extend_from_slice(material.get(key..key + key_len)?);
        bytes.extend_from_slice(material.get(salt..salt + salt_len)?);
        let key = MasterKey::from_bytes(suite, &bytes)?;
        Some(Crypto { tag: 0, suite, key })
    };
    let missing = || failed("the keys are too short");
    let (client, server) = (side(0).ok_or_else(missing)?, side(1).ok_or_else(missing)?);
    let (local, remote) = match role {
        Role::Client => (client, server),
        Role::Server => (server, client),
    };
    Ok(SrtpKeys { local, remote })
}

#[cfg(test)]
mod tests;
