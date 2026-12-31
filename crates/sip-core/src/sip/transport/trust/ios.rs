//! iOS does not let an app list the system's trusted certificates.

use rustls::pki_types::CertificateDer;

use crate::error::{SipError, SipResult};

pub(super) fn system_certificates() -> SipResult<Vec<CertificateDer<'static>>> {
    Err(SipError::Sip(String::from(
        "TLS system store is not available on iOS yet; provide certs/ca.pem or use UDP/TCP",
    )))
}
