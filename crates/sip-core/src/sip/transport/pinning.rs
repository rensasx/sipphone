//! SPKI SHA-256 certificate pinning verifier for `rustls`.

use std::fmt;
use std::sync::Arc;

use base64::Engine as _;
use rustls::DigitallySignedStruct;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, Error as TlsError, OtherError, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};

use crate::error::{SipError, SipResult};

#[derive(Debug)]
struct PinMismatch;

impl fmt::Display for PinMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("server certificate chain does not match any configured SPKI SHA-256 pin")
    }
}

impl std::error::Error for PinMismatch {}

/// Parses `sha256/<base64>` (padded or unpadded) or 64-char hex SPKI SHA-256 pins.
pub(crate) fn parse_spki_pins(raw: &[String]) -> SipResult<Vec<[u8; 32]>> {
    raw.iter().map(|entry| parse_one_pin(entry)).collect()
}

fn parse_one_pin(raw: &str) -> SipResult<[u8; 32]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SipError::Sip(String::from("empty SPKI pin entry")));
    }
    if let Some(b64) = trimmed
        .strip_prefix("sha256/")
        .or_else(|| trimmed.strip_prefix("SHA256/"))
    {
        let decoded = base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(b64.trim_end_matches('='))
            .map_err(|err| SipError::Sip(format!("invalid base64 SPKI pin '{trimmed}': {err}")))?;
        return decoded.try_into().map_err(|_| {
            SipError::Sip(format!(
                "invalid SPKI pin '{trimmed}': expected 32-byte SHA-256 digest"
            ))
        });
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = [0u8; 32];
        for (i, chunk) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let s = std::str::from_utf8(chunk)
                .map_err(|err| SipError::Sip(format!("invalid hex SPKI pin: {err}")))?;
            out[i] = u8::from_str_radix(s, 16)
                .map_err(|err| SipError::Sip(format!("invalid hex SPKI pin: {err}")))?;
        }
        return Ok(out);
    }
    Err(SipError::Sip(format!(
        "unsupported SPKI pin '{trimmed}': expected 'sha256/<base64>' or 64-char hex"
    )))
}

struct DerTlv<'a> {
    tag: u8,
    full: &'a [u8],
    value: &'a [u8],
    rest: &'a [u8],
}

/// Reads one ASN.1 DER TLV.
fn read_tlv(input: &[u8]) -> Option<DerTlv<'_>> {
    let &tag = input.first()?;
    let &len_byte = input.get(1)?;
    let (header_len, value_len) = if len_byte & 0x80 == 0 {
        (2usize, usize::from(len_byte))
    } else {
        let count = usize::from(len_byte & 0x7f);
        if count == 0 || count > 4 {
            return None;
        }
        let len_bytes = input.get(2..2 + count)?;
        let mut len = 0usize;
        for &b in len_bytes {
            len = (len << 8) | usize::from(b);
        }
        (2 + count, len)
    };
    let end = header_len.checked_add(value_len)?;
    let full = input.get(..end)?;
    let value = input.get(header_len..end)?;
    let rest = input.get(end..)?;
    Some(DerTlv {
        tag,
        full,
        value,
        rest,
    })
}

/// Extracts the DER-encoded `SubjectPublicKeyInfo` TLV from an X.509 certificate.
pub(crate) fn extract_spki_der(cert_der: &[u8]) -> Option<&[u8]> {
    let cert_tlv = read_tlv(cert_der)?;
    if cert_tlv.tag != 0x30 {
        return None;
    }
    let tbs = read_tlv(cert_tlv.value)?;
    if tbs.tag != 0x30 {
        return None;
    }
    let mut cursor = tbs.value;
    // Optional [0] EXPLICIT Version
    if cursor.first() == Some(&0xa0) {
        cursor = read_tlv(cursor)?.rest;
    }
    // serialNumber, signature, issuer, validity, subject (5 mandatory fields before SPKI)
    for _ in 0..5 {
        cursor = read_tlv(cursor)?.rest;
    }
    let spki = read_tlv(cursor)?;
    (spki.tag == 0x30).then_some(spki.full)
}

/// Computes the SHA-256 digest of a certificate's `SubjectPublicKeyInfo`.
pub(crate) fn spki_sha256(cert_der: &[u8]) -> Option<[u8; 32]> {
    let spki = extract_spki_der(cert_der)?;
    Some(Sha256::digest(spki).into())
}

/// The cryptography of every TLS connection.
#[allow(deprecated)]
pub(super) fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Verifies standard WebPKI trust + hostname AND requires at least one cert in the chain
/// to match one of the configured SHA-256 SPKI pins.
#[derive(Debug)]
pub(crate) struct SpkiPinningVerifier {
    inner: Arc<WebPkiServerVerifier>,
    pins: Vec<[u8; 32]>,
}

impl SpkiPinningVerifier {
    pub(crate) fn new(inner: Arc<WebPkiServerVerifier>, pins: Vec<[u8; 32]>) -> Self {
        Self { inner, pins }
    }
}

/// Checks certificates against these authorities (PEM). One that cannot be read does not cost the
/// others; an error when none is left.
pub(super) fn trust_in(trust_pem: &[u8]) -> SipResult<Arc<WebPkiServerVerifier>> {
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(trust_pem) {
        let added = certificate
            .map_err(|err| err.to_string())
            .and_then(|certificate| roots.add(certificate).map_err(|err| err.to_string()));
        if let Err(err) = added {
            tracing::warn!(%err, "a CA certificate is left out");
        }
    }
    WebPkiServerVerifier::builder_with_provider(Arc::new(roots), crypto_provider())
        .build()
        .map_err(|err| SipError::Sip(format!("no usable CA certificate: {err}")))
}

impl ServerCertVerifier for SpkiPinningVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let verified = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        )?;
        let matched = std::iter::once(end_entity)
            .chain(intermediates.iter())
            .filter_map(|cert| spki_sha256(cert.as_ref()))
            .any(|digest| self.pins.contains(&digest));
        if matched {
            Ok(verified)
        } else {
            Err(TlsError::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(PinMismatch)),
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::PublicKeyData;

    #[test]
    fn parses_base64_and_hex_spki_pins() {
        let digest = [0xabu8; 32];
        let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
        let b64_no_pad = base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();

        let parsed =
            parse_spki_pins(&[format!("sha256/{b64}"), format!("sha256/{b64_no_pad}"), hex])
                .expect("valid pins");
        assert_eq!(parsed, vec![digest, digest, digest]);

        assert!(parse_spki_pins(&[String::from("sha256/not-valid!")]).is_err());
        assert!(parse_spki_pins(&[String::from("   ")]).is_err());
    }

    #[test]
    fn extracts_spki_and_hashes_certificate_public_key() {
        let key = rcgen::KeyPair::generate().expect("key");
        let params =
            rcgen::CertificateParams::new(vec![String::from("127.0.0.1")]).expect("params");
        let cert = params.self_signed(&key).expect("self-signed");
        let spki_der = extract_spki_der(cert.der().as_ref()).expect("spki");
        assert_eq!(spki_der, key.subject_public_key_info());
        let expected: [u8; 32] = Sha256::digest(key.subject_public_key_info()).into();
        assert_eq!(spki_sha256(cert.der().as_ref()), Some(expected));
    }

    #[test]
    fn a_broken_ca_certificate_does_not_take_the_others_with_it() {
        let key = rcgen::KeyPair::generate().expect("key");
        let params = rcgen::CertificateParams::new(vec![String::from("ca.test")]).expect("params");
        let good = params.self_signed(&key).expect("self-signed").pem();
        let broken = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        assert!(trust_in(format!("{broken}{good}").as_bytes()).is_ok());
        assert!(trust_in(broken.as_bytes()).is_err());
    }
}
