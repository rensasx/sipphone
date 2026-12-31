//! The key lines of an encrypted call (`a=crypto`, RFC 4568): reading and writing them. The keys are
//! made and used in `media/security/`.

use std::fmt;

use base64::Engine as _;
use zeroize::{Zeroize, Zeroizing};

/// The longest encryption key of any suite (AES-256).
pub(in crate::media) const MAX_KEY_LEN: usize = 32;
/// The longest master or session salt of any suite (the counter-mode suites).
pub(in crate::media) const SALT_LEN: usize = 14;

/// The crypto suites we can run (RFC 4568 §6.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suite {
    Aes128Sha1_80,
    Aes128Sha1_32,
    Aead128Gcm,
    Aead256Gcm,
}

impl Suite {
    /// In our order of preference: the AEAD suites first, then the counter-mode ones every
    /// SRTP peer knows.
    pub const ALL: [Suite; 4] = [
        Suite::Aead256Gcm,
        Suite::Aead128Gcm,
        Suite::Aes128Sha1_80,
        Suite::Aes128Sha1_32,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Suite::Aes128Sha1_80 => "AES_CM_128_HMAC_SHA1_80",
            Suite::Aes128Sha1_32 => "AES_CM_128_HMAC_SHA1_32",
            Suite::Aead128Gcm => "AEAD_AES_128_GCM",
            Suite::Aead256Gcm => "AEAD_AES_256_GCM",
        }
    }

    fn from_name(name: &str) -> Option<Suite> {
        Suite::ALL.into_iter().find(|s| s.name() == name)
    }

    /// True for the AES-GCM suites (RFC 7714): no HMAC, a 16-byte tag, header as AAD.
    pub(in crate::media) fn is_aead(self) -> bool {
        matches!(self, Suite::Aead128Gcm | Suite::Aead256Gcm)
    }

    /// Length of the encryption key in bytes.
    pub(in crate::media) fn key_len(self) -> usize {
        match self {
            Suite::Aead256Gcm => 32,
            _ => 16,
        }
    }

    /// Length of the salt in bytes.
    pub(in crate::media) fn salt_len(self) -> usize {
        if self.is_aead() { 12 } else { 14 }
    }
}

/// A master key and master salt (RFC 3711 §3.2.1); their lengths depend on the suite.
#[derive(Clone, PartialEq, Eq)]
pub struct MasterKey {
    key: [u8; MAX_KEY_LEN],
    salt: [u8; SALT_LEN],
    key_len: usize,
    salt_len: usize,
}

impl MasterKey {
    /// Key then salt, in the lengths `suite` needs; `None` for any other length.
    pub(in crate::media) fn from_bytes(suite: Suite, bytes: &[u8]) -> Option<Self> {
        let (key_len, salt_len) = (suite.key_len(), suite.salt_len());
        if bytes.len() != key_len + salt_len {
            return None;
        }
        let mut this = Self {
            key: [0; MAX_KEY_LEN],
            salt: [0; SALT_LEN],
            key_len,
            salt_len,
        };
        this.key[..key_len].copy_from_slice(&bytes[..key_len]);
        this.salt[..salt_len].copy_from_slice(&bytes[key_len..]);
        Some(this)
    }

    pub(in crate::media) fn key(&self) -> &[u8] {
        &self.key[..self.key_len]
    }

    pub(in crate::media) fn salt(&self) -> &[u8] {
        &self.salt[..self.salt_len]
    }

    fn to_base64(&self) -> String {
        let mut bytes = [0u8; MAX_KEY_LEN + SALT_LEN];
        bytes[..self.key_len].copy_from_slice(self.key());
        bytes[self.key_len..self.key_len + self.salt_len].copy_from_slice(self.salt());
        let text = base64::engine::general_purpose::STANDARD
            .encode(&bytes[..self.key_len + self.salt_len]);
        bytes.zeroize();
        text
    }
}

impl Drop for MasterKey {
    fn drop(&mut self) {
        self.key.zeroize();
        self.salt.zeroize();
    }
}

impl fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MasterKey(..)")
    }
}

/// One `a=crypto` line of an SDP media section (RFC 4568 §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crypto {
    pub tag: u32,
    pub suite: Suite,
    pub(in crate::media) key: MasterKey,
}

impl Crypto {
    /// The same key and suite under another tag (the answer repeats the offerer's tag).
    pub fn with_tag(&self, tag: u32) -> Self {
        Self {
            tag,
            ..self.clone()
        }
    }

    /// True when both lines carry the same suite and key material, whatever their tags.
    pub fn has_key_of(&self, other: &Crypto) -> bool {
        self.suite == other.suite && self.key == other.key
    }

    /// The attribute value after `a=`, e.g. `crypto:1 AES_CM_128_HMAC_SHA1_80 inline:...`.
    pub fn attribute(&self) -> String {
        format!(
            "crypto:{} {} inline:{}",
            self.tag,
            self.suite.name(),
            self.key.to_base64()
        )
    }

    /// Parses the text after `a=crypto:`. Lines this client cannot honour (an unknown suite, an
    /// MKI, several keys, session parameters such as `KDR`) give `None`, so the offerer's next
    /// line is tried instead (RFC 4568 §6.1).
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split_whitespace();
        let tag = parts.next()?.parse().ok()?;
        let suite = Suite::from_name(parts.next()?)?;
        let params = parts.next()?;
        if parts.next().is_some() || params.contains(';') {
            return None;
        }
        let mut fields = params.strip_prefix("inline:")?.split('|');
        let bytes = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(fields.next()?)
                .ok()?,
        );
        // A lifetime (`2^31`) is allowed; an MKI (`1:4`) is not.
        if fields.any(|f| f.contains(':')) {
            return None;
        }
        Some(Self {
            tag,
            suite,
            key: MasterKey::from_bytes(suite, &bytes)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crypto(suite: Suite, fill: u8) -> Crypto {
        let bytes = vec![fill; suite.key_len() + suite.salt_len()];
        Crypto {
            tag: 1,
            suite,
            key: MasterKey::from_bytes(suite, &bytes).unwrap(),
        }
    }

    #[test]
    fn crypto_attributes_round_trip_and_unsupported_ones_are_skipped() {
        let made = Crypto::generate(3, Suite::Aes128Sha1_32).unwrap();
        let attribute = made.attribute();
        let value = attribute.strip_prefix("crypto:").unwrap();
        assert_eq!(Crypto::parse(value), Some(made));

        let key = "d0RmdmcmVCspeEc3QGZiNWpVLFJhQX1cfHAwJSoj";
        let ok = format!("1 AES_CM_128_HMAC_SHA1_80 inline:{key}");
        assert!(Crypto::parse(&ok).is_some());
        assert!(Crypto::parse(&format!("{ok}|2^31")).is_some(), "lifetime");
        assert!(Crypto::parse(&format!("{ok}|2^31|1:4")).is_none(), "MKI");
        assert!(
            Crypto::parse(&format!("{ok} KDR=1")).is_none(),
            "session parameter"
        );
        assert!(
            Crypto::parse(&format!("{ok};inline:{key}")).is_none(),
            "two keys"
        );
        assert!(Crypto::parse(&format!("1 F8_128_HMAC_SHA1_80 inline:{key}")).is_none());
        assert!(
            Crypto::parse("1 AES_CM_128_HMAC_SHA1_80 inline:AAAA").is_none(),
            "short key"
        );
    }

    #[test]
    fn keys_never_show_up_in_debug_output() {
        let text = format!("{:?}", crypto(Suite::Aes128Sha1_80, 9));
        assert!(
            !text.contains("09") && text.contains("MasterKey(..)"),
            "{text}"
        );
    }

    #[test]
    fn the_gcm_suites_have_their_own_key_lengths_in_the_sdp() {
        for (suite, length) in [(Suite::Aead128Gcm, 28), (Suite::Aead256Gcm, 44)] {
            let line = Crypto::generate(2, suite).unwrap().attribute();
            let parsed = Crypto::parse(line.strip_prefix("crypto:").unwrap()).unwrap();
            assert_eq!(parsed.suite, suite);
            let encoded = line.rsplit("inline:").next().unwrap();
            assert_eq!(
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .unwrap()
                    .len(),
                length
            );
        }
        // A counter-mode key is the wrong length for a GCM suite.
        assert!(
            Crypto::parse("1 AEAD_AES_128_GCM inline:4AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
                .is_none()
        );
    }
}
