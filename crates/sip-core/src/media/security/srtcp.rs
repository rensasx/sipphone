//! SRTCP (RFC 3711 §3.4): the secure form of RTCP, keyed from the same SDES master key as the
//! call's SRTP but with its own session keys (labels 3, 4 and 5) and its own 31-bit packet index.
//!
//! A protected packet is `header+SSRC (8 bytes, clear) | encrypted rest | E bit + index | tag`.
//! The tag is always 80 bits, also with the `_32` suite (RFC 4568 §6.2.1), and covers everything
//! before it.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

use super::gcm;
use super::srtp::{Labels, SessionKeys, apply_keystream, iv};
use super::stream::Streams;
use crate::media::sdp::keys::{Crypto, Suite};

const LABEL_ENCRYPTION: u8 = 0x03;
const LABEL_AUTHENTICATION: u8 = 0x04;
const LABEL_SALT: u8 = 0x05;

/// Version, flags, packet type, length and SSRC: never encrypted.
const CLEAR_PREFIX: usize = 8;
const INDEX_LEN: usize = 4;
const TAG_LEN: usize = 10;
/// The "encrypted" flag, the top bit of the index word.
const ENCRYPTED: u32 = 1 << 31;
const INDEX_MASK: u32 = !ENCRYPTED;
/// Packets behind the newest one that are still accepted, once.
const REPLAY_WINDOW: u32 = 64;

/// What was seen of one sender's index numbers.
#[derive(Clone, Default)]
struct Seen {
    highest: u32,
    /// Bit n is set when `highest - n` has been received.
    window: u64,
}

impl Seen {
    fn is_replay(&self, index: u32) -> bool {
        if index > self.highest {
            return false;
        }
        let behind = self.highest - index;
        behind >= REPLAY_WINDOW || self.window >> behind & 1 == 1
    }

    fn accept(&mut self, index: u32) {
        if index > self.highest {
            let ahead = index - self.highest;
            self.window = if ahead >= REPLAY_WINDOW {
                1
            } else {
                self.window << ahead | 1
            };
            self.highest = index;
        } else {
            self.window |= 1 << (self.highest - index);
        }
    }
}

/// SRTCP state for one direction: protects what we send, or checks what we receive.
pub struct Srtcp {
    suite: Suite,
    keys: SessionKeys,
    /// Index of the last packet we sent.
    sent: u32,
    seen: Streams<Seen>,
}

impl fmt::Debug for Srtcp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Srtcp").finish_non_exhaustive()
    }
}

fn is_rtcp(packet: &[u8]) -> bool {
    packet.len() >= CLEAR_PREFIX && packet.len().is_multiple_of(4) && packet[0] >> 6 == 2
}

fn ssrc_of(packet: &[u8]) -> u32 {
    u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]])
}

impl Srtcp {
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
            sent: 0,
            seen: Streams::default(),
        }
    }

    fn mac(&self, authenticated: &[u8]) -> Option<Hmac<Sha1>> {
        let mut mac = Hmac::<Sha1>::new_from_slice(&self.keys.authentication).ok()?;
        mac.update(authenticated);
        Some(mac)
    }

    /// The AES-GCM nonce of one RTCP packet (RFC 7714 §9.1): two zero bytes, SSRC, two zero bytes,
    /// the SRTCP index, XORed with the salt.
    fn gcm_nonce(&self, ssrc: u32, index: u32) -> [u8; gcm::NONCE_LEN] {
        let mut part = [0u8; gcm::NONCE_LEN];
        part[2..6].copy_from_slice(&ssrc.to_be_bytes());
        part[8..].copy_from_slice(&index.to_be_bytes());
        gcm::nonce(self.keys.salt(), part)
    }

    /// AES-GCM form of `protect`: `header | ciphertext | tag | E+index`, the header and the
    /// E+index word being the authenticated data (RFC 7714 §9).
    fn protect_gcm(&self, rtcp: &[u8], index: u32) -> Option<Vec<u8>> {
        let word = (ENCRYPTED | index).to_be_bytes();
        let aad = [&rtcp[..CLEAR_PREFIX], &word].concat();
        let sealed = gcm::seal(
            self.keys.encryption(),
            &self.gcm_nonce(ssrc_of(rtcp), index),
            &aad,
            &rtcp[CLEAR_PREFIX..],
        )?;
        Some([&rtcp[..CLEAR_PREFIX], &sealed, &word].concat())
    }

    /// AES-GCM form of `unprotect`. Only encrypted packets are accepted: GCM with the E bit clear
    /// would carry the payload as authenticated data, which no peer is known to send.
    fn unprotect_gcm(&self, data: &[u8]) -> Option<(Vec<u8>, u32)> {
        let word_start = data.len().checked_sub(INDEX_LEN)?;
        if word_start < CLEAR_PREFIX + gcm::TAG_LEN {
            return None;
        }
        let word = u32::from_be_bytes(data[word_start..].try_into().ok()?);
        if word & ENCRYPTED == 0 {
            return None;
        }
        let index = word & INDEX_MASK;
        let aad = [&data[..CLEAR_PREFIX], &data[word_start..]].concat();
        let plain = gcm::open(
            self.keys.encryption(),
            &self.gcm_nonce(ssrc_of(data), index),
            &aad,
            &data[CLEAR_PREFIX..word_start],
        )?;
        Some(([&data[..CLEAR_PREFIX], &plain].concat(), index))
    }

    /// Encrypts and authenticates one outgoing RTCP compound packet. `None` when it is not valid
    /// RTCP or the 31-bit index is used up (the key must be replaced before that).
    pub fn protect(&mut self, rtcp: &[u8]) -> Option<Vec<u8>> {
        if !is_rtcp(rtcp) {
            return None;
        }
        let index = self.sent.checked_add(1).filter(|i| *i <= INDEX_MASK)?;
        let out = if self.suite.is_aead() {
            self.protect_gcm(rtcp, index)?
        } else {
            let mut out = rtcp.to_vec();
            apply_keystream(
                self.keys.encryption(),
                &iv(self.keys.salt14(), ssrc_of(rtcp), u64::from(index)),
                &mut out[CLEAR_PREFIX..],
            );
            out.extend_from_slice(&(ENCRYPTED | index).to_be_bytes());
            let tag = self.mac(&out)?.finalize().into_bytes();
            out.extend_from_slice(&tag[..TAG_LEN]);
            out
        };
        self.sent = index;
        Some(out)
    }

    fn unprotect_aead(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let ssrc = ssrc_of(data.get(..CLEAR_PREFIX)?);
        let mut seen = self.seen.state(ssrc);
        let (out, index) = self.unprotect_gcm(data)?;
        if seen.is_replay(index) {
            return None;
        }
        seen.accept(index);
        self.seen.keep(ssrc, seen);
        Some(out)
    }

    /// Checks and decrypts one incoming SRTCP packet. `None` for anything forged, damaged,
    /// replayed or too old.
    pub fn unprotect(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.suite.is_aead() {
            return self.unprotect_aead(data);
        }
        let tag_start = data.len().checked_sub(TAG_LEN)?;
        let index_start = tag_start.checked_sub(INDEX_LEN)?;
        if !is_rtcp(&data[..index_start]) {
            return None;
        }
        let word = u32::from_be_bytes(data[index_start..tag_start].try_into().ok()?);
        let (encrypted, index) = (word & ENCRYPTED != 0, word & INDEX_MASK);
        let ssrc = ssrc_of(data);
        let mut seen = self.seen.state(ssrc);
        if seen.is_replay(index) {
            return None;
        }
        self.mac(&data[..tag_start])?
            .verify_truncated_left(&data[tag_start..])
            .ok()?;
        let mut out = data[..index_start].to_vec();
        if encrypted {
            apply_keystream(
                self.keys.encryption(),
                &iv(self.keys.salt14(), ssrc, u64::from(index)),
                &mut out[CLEAR_PREFIX..],
            );
        }
        seen.accept(index);
        self.seen.keep(ssrc, seen);
        Some(out)
    }
}

#[cfg(test)]
mod tests;
