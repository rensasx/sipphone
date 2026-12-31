//! AES-GCM for SRTP and SRTCP (RFC 7714): `AEAD_AES_128_GCM` and `AEAD_AES_256_GCM`.
//!
//! The packet header is authenticated but not encrypted, the payload is encrypted, and a 16-byte
//! tag follows it. There is no separate HMAC key: a session needs only an encryption key and a
//! 12-byte salt.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Aes256Gcm, KeyInit};

pub(super) const NONCE_LEN: usize = 12;
pub(super) const TAG_LEN: usize = 16;

/// The salt XORed with the packet's own 12 bytes (RFC 7714 §8.1 for RTP, §9.1 for RTCP).
pub(super) fn nonce(salt: &[u8], packet_part: [u8; NONCE_LEN]) -> [u8; NONCE_LEN] {
    let mut out = packet_part;
    for (byte, salt_byte) in out.iter_mut().zip(salt) {
        *byte ^= salt_byte;
    }
    out
}

/// Encrypts `plaintext`; the result is the ciphertext followed by the tag.
pub(super) fn seal(
    key: &[u8],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Option<Vec<u8>> {
    let payload = Payload {
        msg: plaintext,
        aad,
    };
    match key.len() {
        16 => Aes128Gcm::new_from_slice(key)
            .ok()?
            .encrypt(&(*nonce).into(), payload)
            .ok(),
        32 => Aes256Gcm::new_from_slice(key)
            .ok()?
            .encrypt(&(*nonce).into(), payload)
            .ok(),
        _ => None,
    }
}

/// Checks the tag at the end of `sealed` and decrypts; `None` when it does not match.
pub(super) fn open(
    key: &[u8],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    sealed: &[u8],
) -> Option<Vec<u8>> {
    let payload = Payload { msg: sealed, aad };
    match key.len() {
        16 => Aes128Gcm::new_from_slice(key)
            .ok()?
            .decrypt(&(*nonce).into(), payload)
            .ok(),
        32 => Aes256Gcm::new_from_slice(key)
            .ok()?
            .decrypt(&(*nonce).into(), payload)
            .ok(),
        _ => None,
    }
}
