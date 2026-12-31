//! Android's system CA certificates.

use rustls::pki_types::CertificateDer;

use super::directory::first_with_certificates;
use crate::error::SipResult;

/// Since Android 14 the certificates come with the Conscrypt module, which is updated apart from the
/// system; the old directory is still there, but nobody keeps it up to date.
const CA_DIRS: [&str; 2] = [
    "/apex/com.android.conscrypt/cacerts",
    "/system/etc/security/cacerts",
];

pub(super) fn system_certificates() -> SipResult<Vec<CertificateDer<'static>>> {
    first_with_certificates(&CA_DIRS)
}
