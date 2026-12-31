//! STUN messages (RFC 8489): how they are put together, read and signed. What they are used for is
//! in `stun` and `turn`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::Sha256;

use crate::error::{SipError, SipResult};

const HEADER_LEN: usize = 20;
const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const FAMILY_IPV4: u8 = 1;
const FAMILY_IPV6: u8 = 2;
/// An HMAC of everything before it (RFC 8489 sections 14.5 and 14.6).
pub(super) const MESSAGE_INTEGRITY: u16 = 0x0008;
pub(super) const MESSAGE_INTEGRITY_SHA256: u16 = 0x001c;
/// Attributes from here on may be ignored by whoever does not know them (RFC 8489 section 14).
pub(super) const OPTIONAL_ATTRIBUTES: u16 = 0x8000;
/// The first two bits of every message are zero (RFC 8489 section 5).
const NOT_STUN: u16 = 0xc000;

/// Which HMAC proves who a message comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Proof {
    Sha1,
    Sha256,
}

impl Proof {
    fn attribute(self) -> u16 {
        match self {
            Self::Sha1 => MESSAGE_INTEGRITY,
            Self::Sha256 => MESSAGE_INTEGRITY_SHA256,
        }
    }

    /// The bytes of the HMAC. It may not be cut short: neither STUN nor TURN allows that.
    fn len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
        }
    }

    /// The HMAC of `before`, a message whose length already counts the signature.
    fn sign(self, before: &[u8], key: &[u8]) -> Option<Vec<u8>> {
        Some(match self {
            Self::Sha1 => hmac::<Hmac<Sha1>>(before, key)?
                .finalize()
                .into_bytes()
                .to_vec(),
            Self::Sha256 => hmac::<Hmac<Sha256>>(before, key)?
                .finalize()
                .into_bytes()
                .to_vec(),
        })
    }

    pub(super) fn check(self, before: &[u8], key: &[u8], signature: &[u8]) -> Option<()> {
        match self {
            Self::Sha1 => hmac::<Hmac<Sha1>>(before, key)?.verify_slice(signature),
            Self::Sha256 => hmac::<Hmac<Sha256>>(before, key)?.verify_slice(signature),
        }
        .ok()
    }
}

fn hmac<M: Mac + KeyInit>(before: &[u8], key: &[u8]) -> Option<M> {
    let mut mac = <M as KeyInit>::new_from_slice(key).ok()?;
    mac.update(before);
    Some(mac)
}

/// What an answer is recognized by.
pub(super) type Id = [u8; 12];

pub(super) fn random_id() -> SipResult<Id> {
    let mut id = Id::default();
    getrandom::fill(&mut id)
        .map_err(|err| SipError::Sip(format!("no random numbers for STUN: {err}")))?;
    Ok(id)
}

/// A message without attributes.
pub(super) fn message(kind: u16, id: Id) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&COOKIE);
    out.extend_from_slice(&id);
    out
}

pub(super) fn push_attribute(message: &mut Vec<u8>, kind: u16, value: &[u8]) {
    message.extend_from_slice(&kind.to_be_bytes());
    message.extend_from_slice(&(value.len() as u16).to_be_bytes());
    message.extend_from_slice(value);
    message.resize(message.len().next_multiple_of(4), 0);
    let len = message.len() - HEADER_LEN;
    set_length(message, len);
}

fn set_length(message: &mut [u8], len: usize) {
    message[2..4].copy_from_slice(&(len as u16).to_be_bytes());
}

/// Adds an address, hidden with the id of the message.
pub(super) fn push_address(message: &mut Vec<u8>, kind: u16, id: Id, address: SocketAddr) {
    let (family, mut ip) = match address.ip().to_canonical() {
        IpAddr::V4(ip) => (FAMILY_IPV4, ip.octets().to_vec()),
        IpAddr::V6(ip) => (FAMILY_IPV6, ip.octets().to_vec()),
    };
    let mask = mask(id);
    ip.iter_mut().zip(mask).for_each(|(o, m)| *o ^= m);
    let port = address.port().to_be_bytes();
    let mut value = vec![0, family, port[0] ^ mask[0], port[1] ^ mask[1]];
    value.append(&mut ip);
    push_attribute(message, kind, &value);
}

/// Signs a message. Nothing may be added to it afterwards.
pub(super) fn sign(message: &mut Vec<u8>, key: &[u8], proof: Proof) -> SipResult<()> {
    let len = message.len() - HEADER_LEN + 4 + proof.len();
    set_length(message, len);
    let signature = proof.sign(message, key);
    let signature = signature.ok_or_else(|| SipError::Sip("no key for STUN".into()))?;
    push_attribute(message, proof.attribute(), &signature);
    Ok(())
}

/// The pattern an address is hidden with, so that no NAT on the way rewrites it (RFC 8489 section
/// 14.2).
fn mask(id: Id) -> [u8; 16] {
    let mut mask = [0u8; 16];
    mask[..4].copy_from_slice(&COOKIE);
    mask[4..].copy_from_slice(&id);
    mask
}

/// A whole message; `None` for anything else (RFC 8489 sections 5 and 6.3).
pub(super) struct Message<'a> {
    pub kind: u16,
    pub id: Id,
    pub attributes: Vec<(u16, &'a [u8])>,
}

impl<'a> Message<'a> {
    pub fn read(data: &'a [u8]) -> Option<Self> {
        let (header, mut rest) = data.split_at_checked(HEADER_LEN)?;
        let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let kind = u16::from_be_bytes([header[0], header[1]]);
        if kind & NOT_STUN != 0 || header[4..8] != COOKIE || rest.len() != len {
            return None;
        }
        let mut attributes = Vec::new();
        while !rest.is_empty() {
            let (head, tail) = rest.split_at_checked(4)?;
            let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
            attributes.push((u16::from_be_bytes([head[0], head[1]]), tail.get(..len)?));
            // Every attribute is filled up to a multiple of four.
            rest = tail.get(len.next_multiple_of(4)..)?;
        }
        Some(Self {
            kind,
            id: header[8..].try_into().ok()?,
            attributes,
        })
    }

    /// The message in `data` as far as `key` has signed it; `None` when it has not. What stands after
    /// the signature is anybody's.
    pub fn read_signed(data: &'a [u8], key: &[u8], proof: Proof) -> Option<Self> {
        let mut read = Self::read(data)?;
        let signed = |(kind, _): &(u16, &[u8])| *kind == proof.attribute();
        let at = read.attributes.iter().position(signed)?;
        let (_, signature) = read.attributes[at];
        read.attributes.truncate(at);
        let before: usize = read
            .attributes
            .iter()
            .map(|(_, value)| 4 + value.len().next_multiple_of(4))
            .sum();
        let mut signed = data.get(..HEADER_LEN + before)?.to_vec();
        set_length(&mut signed, before + 4 + proof.len());
        proof.check(&signed, key, signature)?;
        Some(read)
    }

    pub fn attribute(&self, kind: u16) -> Option<&'a [u8]> {
        let found = self.attributes.iter().find(|(known, _)| *known == kind);
        found.map(|(_, value)| *value)
    }

    /// The hidden address in the attribute `kind`.
    pub fn address(&self, kind: u16) -> Option<SocketAddr> {
        self.addresses(kind).next()
    }

    /// Every hidden address in attributes of this kind; one in a kind of IP that we do not know is
    /// left out.
    pub fn addresses(&self, kind: u16) -> impl Iterator<Item = SocketAddr> {
        let mask = mask(self.id);
        let of_kind = self.attributes.iter().filter(move |(k, _)| *k == kind);
        of_kind.filter_map(move |(_, value)| read_address(value, mask))
    }

    /// The attributes that have to be understood and are not among `known`.
    pub fn unknown(&self, known: &[u16]) -> impl Iterator<Item = u16> {
        let kinds = self.attributes.iter().map(|(kind, _)| *kind);
        kinds.filter(|kind| *kind < OPTIONAL_ATTRIBUTES && !known.contains(kind))
    }

    /// The address in the attribute `kind`, which stands there as it is.
    pub fn plain_address(&self, kind: u16) -> Option<SocketAddr> {
        read_address(self.attribute(kind)?, [0; 16])
    }
}

fn read_address(value: &[u8], mask: [u8; 16]) -> Option<SocketAddr> {
    let (head, address) = value.split_at_checked(4)?;
    let port = u16::from_be_bytes([head[2] ^ mask[0], head[3] ^ mask[1]]);
    let ip = match head[1] {
        FAMILY_IPV4 => {
            let mut octets: [u8; 4] = address.try_into().ok()?;
            octets.iter_mut().zip(mask).for_each(|(o, m)| *o ^= m);
            IpAddr::V4(Ipv4Addr::from(octets))
        }
        FAMILY_IPV6 => {
            let mut octets: [u8; 16] = address.try_into().ok()?;
            octets.iter_mut().zip(mask).for_each(|(o, m)| *o ^= m);
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    (port != 0 && !ip.is_unspecified()).then(|| SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 5769 section 2.4: a request with long-term credentials.
    const REQUEST: [u8; 116] = [
        0x00, 0x01, 0x00, 0x60, 0x21, 0x12, 0xa4, 0x42, 0x78, 0xad, 0x34, 0x33, 0xc6, 0xad, 0x72,
        0xc0, 0x29, 0xda, 0x41, 0x2e, 0x00, 0x06, 0x00, 0x12, 0xe3, 0x83, 0x9e, 0xe3, 0x83, 0x88,
        0xe3, 0x83, 0xaa, 0xe3, 0x83, 0x83, 0xe3, 0x82, 0xaf, 0xe3, 0x82, 0xb9, 0x00, 0x00, 0x00,
        0x15, 0x00, 0x1c, 0x66, 0x2f, 0x2f, 0x34, 0x39, 0x39, 0x6b, 0x39, 0x35, 0x34, 0x64, 0x36,
        0x4f, 0x4c, 0x33, 0x34, 0x6f, 0x4c, 0x39, 0x46, 0x53, 0x54, 0x76, 0x79, 0x36, 0x34, 0x73,
        0x41, 0x00, 0x14, 0x00, 0x0b, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x2e, 0x6f, 0x72,
        0x67, 0x00, 0x00, 0x08, 0x00, 0x14, 0xf6, 0x70, 0x24, 0x65, 0x6d, 0xd6, 0x4a, 0x3e, 0x02,
        0xb8, 0xe0, 0x71, 0x2e, 0x85, 0xc9, 0xa2, 0x8c, 0xa8, 0x96, 0x66,
    ];

    fn key() -> [u8; 16] {
        use md5::Digest;
        md5::Md5::digest("マトリックス:example.org:TheMatrIX".as_bytes()).into()
    }

    #[test]
    fn the_signature_of_the_rfc_is_made_and_read() {
        let read = Message::read_signed(&REQUEST, &key(), Proof::Sha1).expect("a signed message");
        assert_eq!(read.attributes.len(), 3);
        let mut ours = message(read.kind, read.id);
        for (kind, value) in &read.attributes {
            push_attribute(&mut ours, *kind, value);
        }
        sign(&mut ours, &key(), Proof::Sha1).expect("a key");
        assert_eq!(ours, REQUEST);
    }

    #[test]
    fn a_changed_message_and_another_key_are_refused() {
        assert!(Message::read_signed(&REQUEST, b"another", Proof::Sha1).is_none());
        // The last byte is part of the signature, the bytes that only fill up are covered as well.
        for at in 0..REQUEST.len() {
            let mut changed = REQUEST;
            changed[at] ^= 1;
            assert!(
                Message::read_signed(&changed, &key(), Proof::Sha1).is_none(),
                "byte {at}"
            );
        }
    }

    #[test]
    fn what_stands_after_the_signature_is_not_believed() {
        let mut longer = REQUEST.to_vec();
        push_attribute(&mut longer, 0x0020, &[0, 1, 0, 0, 0, 0, 0, 0]);
        let read = Message::read_signed(&longer, &key(), Proof::Sha1).expect("a signed message");
        assert_eq!(read.attribute(0x0020), None);
    }

    #[test]
    fn an_address_comes_out_as_it_went_in() {
        for address in ["203.0.113.7:8080", "[2001:db8::7]:5000"] {
            let address = address.parse().expect("an address");
            let mut out = message(1, [7; 12]);
            push_address(&mut out, 0x0012, [7; 12], address);
            let read = Message::read(&out).expect("a message");
            assert_eq!(read.address(0x0012), Some(address));
        }
    }
}
