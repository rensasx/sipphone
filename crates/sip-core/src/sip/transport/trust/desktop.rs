//! The certificate store of macOS, Windows and Linux.

use rustls::pki_types::CertificateDer;

use crate::error::SipResult;

pub(super) fn system_certificates() -> SipResult<Vec<CertificateDer<'static>>> {
    let loaded = rustls_native_certs::load_native_certs();
    for err in &loaded.errors {
        tracing::warn!(%err, "skipped an unreadable system certificate");
    }
    Ok(loaded.certs)
}
