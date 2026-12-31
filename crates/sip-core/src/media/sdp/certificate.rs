//! Who the far end of a DTLS handshake has to be, and which side opens it (`a=fingerprint`, `a=setup`,
//! RFC 5763): reading and writing it. The handshake itself is in `media/security/`.

use std::fmt;

use sha2::{Digest, Sha256};

/// The SHA-256 fingerprint of a certificate (`a=fingerprint`, RFC 8122), the hash every DTLS-SRTP
/// implementation has to know.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn of(certificate: &[u8]) -> Self {
        Self(Sha256::digest(certificate).into())
    }

    /// Reads the value of the attribute; `None` for another hash or a malformed one.
    pub fn parse(value: &str) -> Option<Self> {
        let (hash, digits) = value.trim().split_once(' ')?;
        if !hash.eq_ignore_ascii_case("sha-256") {
            return None;
        }
        let mut bytes = [0u8; 32];
        let mut parts = digits.trim().split(':');
        for byte in &mut bytes {
            let part = parts.next().filter(|part| part.len() == 2)?;
            *byte = u8::from_str_radix(part, 16).ok()?;
        }
        parts.next().is_none().then_some(Self(bytes))
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sha-256 ")?;
        for (i, byte) in self.0.iter().enumerate() {
            let colon = if i == 0 { "" } else { ":" };
            write!(f, "{colon}{byte:02X}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// Who opens the handshake (`a=setup`, RFC 4145).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    /// Either; the answer decides.
    ActPass,
    Active,
    Passive,
}

impl Setup {
    pub fn name(self) -> &'static str {
        match self {
            Self::ActPass => "actpass",
            Self::Active => "active",
            Self::Passive => "passive",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::ActPass, Self::Active, Self::Passive]
            .into_iter()
            .find(|setup| setup.name() == value.trim())
    }
}

/// What one side says about its handshake in the SDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DtlsDescription {
    pub fingerprint: Fingerprint,
    /// `None`: not said, which means `active` in an offer and `passive` in an answer (RFC 4145
    /// section 4).
    pub setup: Option<Setup>,
}

impl DtlsDescription {
    /// The SDP lines, each ending in CRLF.
    pub fn attributes(&self) -> String {
        let mut out = format!("a=fingerprint:{}\r\n", self.fingerprint);
        if let Some(setup) = self.setup {
            out.push_str(&format!("a=setup:{}\r\n", setup.name()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_survives_its_text_and_nothing_else_is_taken_for_one() {
        let ours = Fingerprint::of(b"a certificate");
        let text = ours.to_string();
        assert_eq!(text.len(), "sha-256 ".len() + 32 * 3 - 1);
        assert_eq!(Fingerprint::parse(&text), Some(ours));
        assert_eq!(Fingerprint::parse(&text.to_lowercase()), Some(ours));
        let long = format!("{text}:00");
        for bad in [
            "",
            "sha-256",
            "sha-1 AA:BB",
            "sha-256 AA",
            "sha-256 ą:b",
            &text[..60],
            &long,
        ] {
            assert_eq!(Fingerprint::parse(bad), None, "{bad}");
        }
    }
}
