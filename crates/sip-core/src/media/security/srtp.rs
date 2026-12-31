//! SRTP (RFC 3711) and AES-GCM SRTP (RFC 7714), and new keys for them. How a key is written in the SDP
//! is in `media/sdp/keys.rs`.
//!
//! One [`Srtp`] protects the packets we send (it owns the rollover counter) or checks the ones we
//! receive (it owns the replay window); a call uses one of each, with the two sides' own keys.

use std::fmt;

use aes::{Aes128, Aes256};
use ctr::Ctr128BE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use zeroize::{Zeroize, Zeroizing};

use super::gcm;
use super::srtcp::Srtcp;
use super::stream::{ReceiveState, SendState, Streams, header_len, seq_of, ssrc_of};
use crate::error::{SipError, SipResult};
use crate::media::sdp::keys::{Crypto, MAX_KEY_LEN, MasterKey, SALT_LEN, Suite};

pub(super) const AUTH_KEY_LEN: usize = 20;
/// Labels of the key derivation function (RFC 3711 §4.3.2).
const LABEL_ENCRYPTION: u8 = 0x00;
const LABEL_AUTHENTICATION: u8 = 0x01;
const LABEL_SALT: u8 = 0x02;

/// Labels of the three session keys of one protocol (RFC 3711 §4.3.2): SRTP uses 0, 1 and 2,
/// SRTCP 3, 4 and 5.
#[derive(Clone, Copy)]
pub(super) struct Labels {
    pub(super) encryption: u8,
    pub(super) authentication: u8,
    pub(super) salt: u8,
}

/// The session keys of one protocol, derived from a master key.
pub(super) struct SessionKeys {
    suite: Suite,
    encryption: [u8; MAX_KEY_LEN],
    pub(super) authentication: [u8; AUTH_KEY_LEN],
    salt: [u8; SALT_LEN],
}

impl SessionKeys {
    pub(super) fn derive(crypto: &Crypto, labels: Labels) -> Self {
        let suite = crypto.suite;
        let mut this = Self {
            suite,
            encryption: [0; MAX_KEY_LEN],
            authentication: [0; AUTH_KEY_LEN],
            salt: [0; SALT_LEN],
        };
        derive(
            &crypto.key,
            labels.encryption,
            &mut this.encryption[..suite.key_len()],
        );
        // The AEAD suites have no HMAC key (RFC 7714 §11).
        if !suite.is_aead() {
            derive(&crypto.key, labels.authentication, &mut this.authentication);
        }
        derive(&crypto.key, labels.salt, &mut this.salt[..suite.salt_len()]);
        this
    }

    pub(super) fn encryption(&self) -> &[u8] {
        &self.encryption[..self.suite.key_len()]
    }

    pub(super) fn salt(&self) -> &[u8] {
        &self.salt[..self.suite.salt_len()]
    }

    /// The counter-mode salt, always 14 bytes.
    pub(super) fn salt14(&self) -> &[u8; SALT_LEN] {
        &self.salt
    }
}

impl Drop for SessionKeys {
    fn drop(&mut self) {
        self.encryption.zeroize();
        self.authentication.zeroize();
        self.salt.zeroize();
    }
}

impl Crypto {
    /// A fresh random key for `suite`.
    pub fn generate(tag: u32, suite: Suite) -> SipResult<Self> {
        let mut bytes = Zeroizing::new([0u8; MAX_KEY_LEN + SALT_LEN]);
        let used = &mut bytes[..suite.key_len() + suite.salt_len()];
        getrandom::fill(used)
            .map_err(|err| SipError::Sip(format!("no random numbers for the SRTP key: {err}")))?;
        let key = MasterKey::from_bytes(suite, used)
            .ok_or_else(|| SipError::Sip("SRTP key has the wrong length".into()))?;
        Ok(Self { tag, suite, key })
    }
}

/// Length of the authentication tag appended to every RTP packet.
fn tag_len(suite: Suite) -> usize {
    match suite {
        Suite::Aes128Sha1_80 => 10,
        Suite::Aes128Sha1_32 => 4,
        Suite::Aead128Gcm | Suite::Aead256Gcm => gcm::TAG_LEN,
    }
}

/// SRTP state for one direction of one media stream.
pub struct Srtp {
    suite: Suite,
    keys: SessionKeys,
    send: SendState,
    receive: Streams<ReceiveState>,
    /// The RTCP half of the same master key.
    rtcp: Srtcp,
}

impl fmt::Debug for Srtp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Srtp").field("suite", &self.suite).finish()
    }
}

/// AES in counter mode over `data` (RFC 3711 §4.1.1); the key length picks AES-128 or AES-256.
pub(super) fn apply_keystream(key: &[u8], iv: &[u8; 16], data: &mut [u8]) {
    match key.len() {
        16 => {
            if let Ok(mut cipher) = Ctr128BE::<Aes128>::new_from_slices(key, iv) {
                cipher.apply_keystream(data);
            }
        }
        32 => {
            if let Ok(mut cipher) = Ctr128BE::<Aes256>::new_from_slices(key, iv) {
                cipher.apply_keystream(data);
            }
        }
        _ => {}
    }
}

/// The key derivation function with a key derivation rate of zero (RFC 3711 §4.3). A salt shorter
/// than 14 bytes (the AEAD suites) is padded with zeros on the right (RFC 7714 §11).
fn derive(master: &MasterKey, label: u8, out: &mut [u8]) {
    let mut iv = [0u8; 16];
    iv[..master.salt().len()].copy_from_slice(master.salt());
    // The 7-byte key id (label, then the zero index) lines up with the salt's low bytes.
    iv[7] ^= label;
    out.fill(0);
    apply_keystream(master.key(), &iv, out);
}

/// The initialisation vector of one packet (RFC 3711 equation 4.1). SRTCP builds it the same way
/// from its own salt and its 31-bit index (§4.1.1).
pub(super) fn iv(salt: &[u8; SALT_LEN], ssrc: u32, index: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[..SALT_LEN].copy_from_slice(salt);
    for (byte, ssrc_byte) in iv[4..8].iter_mut().zip(ssrc.to_be_bytes()) {
        *byte ^= ssrc_byte;
    }
    for (byte, index_byte) in iv[8..14].iter_mut().zip(&index.to_be_bytes()[2..]) {
        *byte ^= index_byte;
    }
    iv
}

impl Srtp {
    pub fn new(crypto: &Crypto) -> Self {
        Self {
            suite: crypto.suite,
            keys: SessionKeys::derive(
                crypto,
                Labels {
                    encryption: LABEL_ENCRYPTION,
                    authentication: LABEL_AUTHENTICATION,
                    salt: LABEL_SALT,
                },
            ),
            send: SendState::default(),
            receive: Streams::default(),
            rtcp: Srtcp::new(crypto),
        }
    }

    pub fn suite(&self) -> Suite {
        self.suite
    }

    fn iv(&self, ssrc: u32, index: u64) -> [u8; 16] {
        iv(self.keys.salt14(), ssrc, index)
    }

    /// The AES-GCM nonce of one RTP packet (RFC 7714 §8.1): two zero bytes, SSRC, ROC, sequence
    /// number, XORed with the salt.
    fn gcm_nonce(&self, ssrc: u32, index: u64) -> [u8; gcm::NONCE_LEN] {
        let mut part = [0u8; gcm::NONCE_LEN];
        part[2..6].copy_from_slice(&ssrc.to_be_bytes());
        part[6..].copy_from_slice(&index.to_be_bytes()[2..]);
        gcm::nonce(self.keys.salt(), part)
    }

    fn mac(&self, authenticated: &[u8], roc: u32) -> Option<Hmac<Sha1>> {
        let mut mac = Hmac::<Sha1>::new_from_slice(&self.keys.authentication).ok()?;
        mac.update(authenticated);
        mac.update(&roc.to_be_bytes());
        Some(mac)
    }

    /// Encrypts and authenticates one outgoing RTP packet. `None` when it is not valid RTP or the
    /// rollover counter is used up.
    pub fn protect(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        let header = header_len(packet)?;
        let (seq, ssrc) = (seq_of(packet), ssrc_of(packet));
        let roc = self.send.roc_for(seq)?;
        let index = u64::from(roc) << 16 | u64::from(seq);
        let out = if self.suite.is_aead() {
            let sealed = gcm::seal(
                self.keys.encryption(),
                &self.gcm_nonce(ssrc, index),
                &packet[..header],
                &packet[header..],
            )?;
            [&packet[..header], &sealed].concat()
        } else {
            let mut out = packet.to_vec();
            apply_keystream(
                self.keys.encryption(),
                &self.iv(ssrc, index),
                &mut out[header..],
            );
            let tag = self.mac(&out, roc)?.finalize().into_bytes();
            out.extend_from_slice(&tag[..tag_len(self.suite)]);
            out
        };
        self.send = SendState {
            roc,
            last_seq: Some(seq),
        };
        Some(out)
    }

    /// Encrypts and authenticates one outgoing RTCP compound packet (SRTCP).
    pub fn protect_rtcp(&mut self, rtcp: &[u8]) -> Option<Vec<u8>> {
        self.rtcp.protect(rtcp)
    }

    /// Checks and decrypts one incoming SRTCP packet.
    pub fn unprotect_rtcp(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        self.rtcp.unprotect(data)
    }

    /// Checks and decrypts one incoming SRTP packet. `None` for anything forged, damaged, replayed
    /// or too old.
    pub fn unprotect(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let header = header_len(data)?;
        let body_end = data.len().checked_sub(tag_len(self.suite))?;
        if body_end < header {
            return None;
        }
        let (seq, ssrc) = (seq_of(data), ssrc_of(data));
        // A new SSRC starts a new stream with its own counters, but only once a packet of it
        // has passed authentication.
        let mut state = self.receive.state(ssrc);
        let (roc, index) = state.estimate(seq)?;
        if state.is_replay(index) {
            return None;
        }
        let out = if self.suite.is_aead() {
            let plain = gcm::open(
                self.keys.encryption(),
                &self.gcm_nonce(ssrc, index),
                &data[..header],
                &data[header..],
            )?;
            [&data[..header], &plain].concat()
        } else {
            self.mac(&data[..body_end], roc)?
                .verify_truncated_left(&data[body_end..])
                .ok()?;
            let mut out = data[..body_end].to_vec();
            apply_keystream(
                self.keys.encryption(),
                &self.iv(ssrc, index),
                &mut out[header..],
            );
            out
        };
        state.accept(roc, seq, index);
        self.receive.keep(ssrc, state);
        Some(out)
    }
}

#[cfg(test)]
mod tests;
