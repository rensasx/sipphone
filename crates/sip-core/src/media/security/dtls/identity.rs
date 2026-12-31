//! Our certificate for one call and its private key: ECDSA made by `dimpl`, or RSA made here.
//!
//! WORKAROUND(dimpl 0.10.0): it takes ECDSA certificates only, so RSA is made here and the library is
//! built from a patched copy (`vendor/dimpl-rsa.patch`). Delete when a release checks and shows RSA
//! certificates: `RsaSigner`, `vendor/dimpl`, the patch, and `[patch.crates-io]` in the workspace.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dimpl::DtlsCertificate as KeyPair;
use dimpl::certificate::generate_self_signed_certificate;
use rcgen::{
    CertificateParams, DnType, PKCS_RSA_SHA256, PublicKeyData, SignatureAlgorithm, date_time_ymd,
};
use rsa::pkcs1::EncodeRsaPublicKey;
use rsa::pkcs8::EncodePrivateKey;
use rsa::sha2::Sha256;

use super::Fingerprint;
use crate::error::{SipError, SipResult};
use crate::line::DtlsCertificate;

/// The shortest RSA key that far ends still take, and the quickest to make.
const RSA_BITS: usize = 2048;
/// How far the clock of the far end may be behind ours.
const CLOCK_DIFFERENCE: Duration = Duration::from_hours(24);
/// As long as `dimpl` gives its own certificates; the call ends far earlier.
const VALID_FOR: Duration = Duration::from_hours(365 * 24);

fn no_certificate(err: impl fmt::Display) -> SipError {
    SipError::Sip(format!("no certificate for DTLS: {err}"))
}

pub struct Identity(pub(super) KeyPair);

impl Identity {
    /// Makes a new one. An RSA key takes many milliseconds: never call this on an async thread.
    pub fn generate(kind: DtlsCertificate) -> SipResult<Self> {
        match kind {
            DtlsCertificate::Ecdsa => generate_self_signed_certificate()
                .map(Self)
                .map_err(no_certificate),
            DtlsCertificate::Rsa => Self::rsa(RSA_BITS),
        }
    }

    pub(super) fn rsa(bits: usize) -> SipResult<Self> {
        let key = rsa::PrivateKey::new(&mut getrandom::SysRng, bits).map_err(no_certificate)?;
        let public = key.to_public_key().to_pkcs1_der().map_err(no_certificate)?;
        let private_key = key.to_pkcs8_der().map_err(no_certificate)?;
        let mut params = CertificateParams::new(Vec::<String>::new()).map_err(no_certificate)?;
        // The name `dimpl` gives its own certificates; it says nothing about the user.
        params
            .distinguished_name
            .push(DnType::CommonName, "DTLS Peer");
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(no_certificate)?;
        params.serial_number = Some(serial.to_vec().into());
        // Without dates of our own the certificate would end in the year 4096, which a far end that
        // counts seconds in 32 bits cannot read.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(no_certificate)?;
        let now = date_time_ymd(1970, 1, 1) + now;
        params.not_before = now - CLOCK_DIFFERENCE;
        params.not_after = now + VALID_FOR;
        let signer = RsaSigner {
            key,
            public: public.as_bytes().to_vec(),
        };
        let certificate = params.self_signed(&signer).map_err(no_certificate)?;
        Ok(Self(KeyPair {
            certificate: certificate.der().to_vec(),
            private_key: private_key.as_bytes().to_vec(),
        }))
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.0.certificate)
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({})", self.fingerprint())
    }
}

/// Signs our own certificate; `rcgen` only writes it.
struct RsaSigner {
    key: rsa::PrivateKey,
    /// The public key as PKCS #1 (RFC 8017 appendix A.1.1).
    public: Vec<u8>,
}

impl PublicKeyData for RsaSigner {
    fn der_bytes(&self) -> &[u8] {
        &self.public
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &PKCS_RSA_SHA256
    }
}

impl rcgen::SigningKey for RsaSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        self.key
            .pkcs1v15_sign::<Sha256>(message)
            .map_err(|_| rcgen::Error::RemoteKeyError)
    }
}
