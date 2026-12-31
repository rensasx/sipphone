//! How we show a TURN server who we are: the long-term credentials of RFC 8489 section 9.2.

use std::fmt;

use base64::Engine as _;
use icu_normalizer::ComposingNormalizer;
use md5::Md5;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::{SipError, SipResult};
use crate::media::nat::message::{self, Message, Proof, push_attribute};

const USERNAME: u16 = 0x0006;
pub(super) const REALM: u16 = 0x0014;
pub(super) const NONCE: u16 = 0x0015;
const PASSWORD_ALGORITHM: u16 = 0x001d;
const USERHASH: u16 = 0x001e;
const PASSWORD_ALGORITHMS: u16 = 0x8002;
/// The longest user name (RFC 8489 section 14.3), realm and nonce (sections 14.9 and 14.10).
const MAX_USERNAME: usize = 508;
const MAX_REALM: usize = 763;
/// A nonce of a server that knows RFC 8489 begins with this; what the server can do follows in
/// base64 (section 9.2).
const NONCE_COOKIE: &[u8] = b"obMatJos2";
const FEATURES_LEN: usize = 4;
/// RFC 8489 section 18.1, in the first of the three bytes.
const PASSWORD_ALGORITHMS_BIT: u8 = 0x80;
const USERNAME_ANONYMITY_BIT: u8 = 0x40;

/// A user of a TURN server.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    username: String,
    password: Zeroizing<String>,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

impl Account {
    pub fn new(username: &str, password: &str) -> SipResult<Self> {
        let username = opaque(username);
        if username.is_empty() || username.len() > MAX_USERNAME {
            let why = format!("the TURN server needs a user name (1 to {MAX_USERNAME} bytes)");
            return Err(SipError::Sip(why));
        }
        Ok(Self {
            username,
            password: Zeroizing::new(opaque(password)),
        })
    }

    pub fn username(&self) -> &str {
        &self.username
    }
}

/// The text as both sides have to write it before it is hashed: the profile `OpaqueString` (RFC 8265
/// section 4.2.2). Letters that can be typed in two ways become the same bytes.
fn opaque(text: &str) -> String {
    let is_line_end = |c| matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}');
    let is_other_space = |c: char| !c.is_ascii() && c.is_whitespace() && !is_line_end(c);
    let spaced = text.chars();
    let spaced = spaced.map(|c| if is_other_space(c) { ' ' } else { c });
    let spaced: Zeroizing<String> = Zeroizing::new(spaced.collect());
    ComposingNormalizer::new_nfc()
        .normalize(&spaced)
        .into_owned()
}

/// What the password is hashed with (RFC 8489 section 18.5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Md5,
    Sha256,
}

impl Algorithm {
    const ALL: [Self; 2] = [Self::Md5, Self::Sha256];

    fn number(self) -> u16 {
        match self {
            Self::Md5 => 1,
            Self::Sha256 => 2,
        }
    }

    fn hash(self, parts: &[&[u8]]) -> Vec<u8> {
        fn digest<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut hash = D::new();
            for part in parts {
                hash.update(part);
            }
            hash.finalize().to_vec()
        }
        match self {
            Self::Md5 => digest::<Md5>(parts),
            Self::Sha256 => digest::<Sha256>(parts),
        }
    }
}

/// What every request bears once the server has said how it wants to know us.
pub(super) struct Login {
    /// The attribute with our name, or with its hash for a server that wants no names in the open.
    name: (u16, Vec<u8>),
    realm: Vec<u8>,
    nonce: Vec<u8>,
    /// The list of the server, word for word, and what we have chosen from it. A server from before
    /// RFC 8489 has none.
    algorithms: Option<(Vec<u8>, Algorithm)>,
    key: Zeroizing<Vec<u8>>,
}

impl Login {
    /// Follows a refusal that says how the server wants to know us (401), or that the old nonce is
    /// worn out (438); then `before` is what we have said until now. The error is what is wrong with
    /// the refusal: the request is not made again (RFC 8489 section 9.2.5).
    pub fn new(
        account: &Account,
        refusal: &Message,
        before: Option<&Self>,
    ) -> Result<Self, &'static str> {
        const SILENT: &str = "it does not say how it wants to know us";
        if hides_algorithms(refusal) {
            return Err("somebody has changed what it says about passwords");
        }
        let realm = short(refusal, REALM).or_else(|| Some(before?.realm.clone()));
        let realm = realm.ok_or(SILENT)?;
        let nonce = short(refusal, NONCE).ok_or(SILENT)?;
        let algorithms = match refusal.attribute(PASSWORD_ALGORITHMS) {
            Some(list) => {
                let chosen = first_known(list).ok_or("it knows no password hash that we know")?;
                Some((list.to_vec(), chosen))
            }
            None => None,
        };
        let is_anonymous = features(&nonce) & USERNAME_ANONYMITY_BIT != 0;
        let clean = clean_realm(&realm);
        let username = account.username.as_bytes();
        let name = if is_anonymous {
            let hash = Algorithm::Sha256.hash(&[username, b":", &clean]);
            (USERHASH, hash)
        } else {
            (USERNAME, username.to_vec())
        };
        let hash = algorithms.as_ref().map_or(Algorithm::Md5, |(_, a)| *a);
        let password = account.password.as_bytes();
        let key = hash.hash(&[username, b":", &clean, b":", password]);
        Ok(Self {
            name,
            nonce,
            realm,
            algorithms,
            key: Zeroizing::new(key),
        })
    }

    /// Whether the server asks for the same user as before, so that the same password would be tried
    /// again.
    pub fn is_same_user(&self, other: &Self) -> bool {
        self.realm == other.realm && self.algorithms == other.algorithms
    }

    /// Adds who we are, and the proof. It has to come last.
    pub fn sign(&self, request: &mut Vec<u8>) -> SipResult<()> {
        push_attribute(request, self.name.0, &self.name.1);
        push_attribute(request, REALM, &self.realm);
        push_attribute(request, NONCE, &self.nonce);
        if let Some((list, chosen)) = &self.algorithms {
            push_attribute(request, PASSWORD_ALGORITHMS, list);
            let [high, low] = chosen.number().to_be_bytes();
            push_attribute(request, PASSWORD_ALGORITHM, &[high, low, 0, 0]);
        }
        message::sign(request, &self.key, self.proof())
    }

    /// The answer in `data`, when it comes from somebody who knows our password.
    pub fn check<'a>(&self, data: &'a [u8]) -> Option<Message<'a>> {
        Message::read_signed(data, &self.key, self.proof())
    }

    /// A server that offers a choice of hashes is held to the stronger proof.
    fn proof(&self) -> Proof {
        match self.algorithms {
            Some(_) => Proof::Sha256,
            None => Proof::Sha1,
        }
    }
}

/// A server that says in its nonce that there is a choice of hashes, but does not show it: somebody on
/// the way has taken the choice out (RFC 8489 section 9.2.1).
pub(super) fn hides_algorithms(answer: &Message) -> bool {
    let nonce = answer.attribute(NONCE).unwrap_or_default();
    features(nonce) & PASSWORD_ALGORITHMS_BIT != 0
        && answer.attribute(PASSWORD_ALGORITHMS).is_none()
}

/// The first byte of what the server can do, as its nonce tells.
fn features(nonce: &[u8]) -> u8 {
    let told = nonce.strip_prefix(NONCE_COOKIE);
    let told = told.and_then(|rest| rest.get(..FEATURES_LEN));
    let bits = told.and_then(|text| {
        let decoded = base64::engine::general_purpose::STANDARD.decode(text);
        decoded.ok()?.first().copied()
    });
    bits.unwrap_or_default()
}

/// The first hash in the list of the server that we know. Neither has parameters.
fn first_known(mut list: &[u8]) -> Option<Algorithm> {
    while let Some((head, rest)) = list.split_at_checked(4) {
        let number = u16::from_be_bytes([head[0], head[1]]);
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let known = Algorithm::ALL.into_iter().find(|a| a.number() == number);
        if len == 0 && known.is_some() {
            return known;
        }
        list = rest.get(len.next_multiple_of(4)..)?;
    }
    None
}

/// The realm as it goes into the hashes: without quotes and zeros at its end (RFC 8489 section
/// 9.2.2).
fn clean_realm(realm: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(realm) else {
        return realm.to_vec();
    };
    opaque(text.trim_end_matches('\0').trim_matches('"')).into_bytes()
}

fn short(message: &Message, kind: u16) -> Option<Vec<u8>> {
    let value = message.attribute(kind)?;
    (!value.is_empty() && value.len() <= MAX_REALM).then(|| value.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8489 appendix B.1. Its length counts an attribute that is not printed there.
    const REQUEST: [u8; 156] = [
        0x00, 0x01, 0x00, 0x9c, 0x21, 0x12, 0xa4, 0x42, 0x78, 0xad, 0x34, 0x33, 0xc6, 0xad, 0x72,
        0xc0, 0x29, 0xda, 0x41, 0x2e, 0x00, 0x1e, 0x00, 0x20, 0x4a, 0x3c, 0xf3, 0x8f, 0xef, 0x69,
        0x92, 0xbd, 0xa9, 0x52, 0xc6, 0x78, 0x04, 0x17, 0xda, 0x0f, 0x24, 0x81, 0x94, 0x15, 0x56,
        0x9e, 0x60, 0xb2, 0x05, 0xc4, 0x6e, 0x41, 0x40, 0x7f, 0x17, 0x04, 0x00, 0x15, 0x00, 0x29,
        0x6f, 0x62, 0x4d, 0x61, 0x74, 0x4a, 0x6f, 0x73, 0x32, 0x41, 0x41, 0x41, 0x43, 0x66, 0x2f,
        0x2f, 0x34, 0x39, 0x39, 0x6b, 0x39, 0x35, 0x34, 0x64, 0x36, 0x4f, 0x4c, 0x33, 0x34, 0x6f,
        0x4c, 0x39, 0x46, 0x53, 0x54, 0x76, 0x79, 0x36, 0x34, 0x73, 0x41, 0x00, 0x00, 0x00, 0x00,
        0x14, 0x00, 0x0b, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x2e, 0x6f, 0x72, 0x67, 0x00,
        0x00, 0x1c, 0x00, 0x20, 0xe4, 0x68, 0x6c, 0x8f, 0x0e, 0xde, 0xb5, 0x90, 0x13, 0xe0, 0x70,
        0x90, 0x01, 0x0a, 0x93, 0xef, 0xcc, 0xbc, 0xcc, 0x54, 0x4c, 0x0a, 0x45, 0xd9, 0xf8, 0x30,
        0xaa, 0x6d, 0x6f, 0x73, 0x5a, 0x01,
    ];

    #[test]
    fn the_hash_of_the_name_is_the_one_of_the_rfc() {
        let hash = Algorithm::Sha256.hash(&["マトリックス".as_bytes(), b":", b"example.org"]);
        assert_eq!(&REQUEST[20..24], [0x00, 0x1e, 0x00, 0x20]);
        assert_eq!(REQUEST[24..56], hash);
    }

    #[test]
    fn the_key_and_the_proof_are_those_of_the_rfc() {
        let user = "マトリックス:example.org:TheMatrIX";
        let key = Algorithm::Sha256.hash(&[user.as_bytes()]);
        let (signed, signature) = (&REQUEST[..120], &REQUEST[124..]);
        assert!(Proof::Sha256.check(signed, &key, signature).is_some());
        assert!(
            Proof::Sha256
                .check(signed, &key, &signature[..16])
                .is_none()
        );
    }

    /// Bit 0 is the leftmost one (RFC 8489 section 18.1). The nonce in the sample above counts from the
    /// other end, against that text.
    #[test]
    fn the_nonce_tells_what_the_server_can_do() {
        let both = USERNAME_ANONYMITY_BIT | PASSWORD_ALGORITHMS_BIT;
        for (nonce, told) in [
            ("obMatJos2wAAAxyz", both),
            ("obMatJos2gAAAxyz", PASSWORD_ALGORITHMS_BIT),
            ("obMatJos2AAAA", 0),
            ("obMatJos2wAA", 0),
            ("another wAAA", 0),
        ] {
            assert_eq!(features(nonce.as_bytes()), told, "{nonce}");
        }
    }

    #[test]
    fn a_name_typed_in_two_ways_is_the_same_name() {
        let (one, two) = ("Žygimantas\u{a0}Ė", "Z\u{30c}ygimantas E\u{307}");
        let account = |name| Account::new(name, name).expect("an account");
        assert!(account(one) == account(two));
        assert_eq!(opaque("plain Text 1"), "plain Text 1");
        assert_eq!(clean_realm(b"\"realm\"\0\0"), b"realm");
    }

    #[test]
    fn the_first_hash_we_know_is_taken() {
        let unknown = [0, 9, 0, 3, 1, 2, 3, 0];
        let (md5, sha256) = ([0, 1, 0, 0], [0, 2, 0, 0]);
        let list = [&unknown[..], &sha256, &md5].concat();
        assert_eq!(first_known(&list), Some(Algorithm::Sha256));
        assert_eq!(first_known(&md5), Some(Algorithm::Md5));
        assert_eq!(first_known(&unknown), None);
        assert_eq!(first_known(&[0, 2, 0, 200, 1]), None);
    }
}
