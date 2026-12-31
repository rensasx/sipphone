//! A directory of CA certificates with one certificate per file, PEM or DER, as Android keeps them.

use std::path::Path;

use rustls::pki_types::{CertificateDer, pem::PemObject};

use crate::error::{SipError, SipResult};

const PEM_MARKER: &[u8] = b"BEGIN CERTIFICATE";

/// The certificates of the first of these directories that has any.
pub(super) fn first_with_certificates(
    directories: &[&str],
) -> SipResult<Vec<CertificateDer<'static>>> {
    for directory in directories {
        match certificates_in(Path::new(directory)) {
            Ok(certificates) if !certificates.is_empty() => return Ok(certificates),
            Ok(_) => tracing::debug!(directory, "no CA certificates there"),
            Err(err) => tracing::debug!(%err, directory, "no CA certificates there"),
        }
    }
    Err(SipError::Sip(format!(
        "no system CA certificates in {}",
        directories.join(" or ")
    )))
}

fn certificates_in(directory: &Path) -> std::io::Result<Vec<CertificateDer<'static>>> {
    let mut certificates = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(%err, path = %path.display(), "skipped an unreadable system certificate");
                continue;
            }
        };
        if bytes.windows(PEM_MARKER.len()).any(|w| w == PEM_MARKER) {
            certificates.extend(CertificateDer::pem_slice_iter(&bytes).flatten());
        } else {
            certificates.push(CertificateDer::from(bytes));
        }
    }
    Ok(certificates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn certificate() -> rcgen::Certificate {
        let key = rcgen::KeyPair::generate().expect("key");
        let params = rcgen::CertificateParams::new(vec![String::from("ca.test")]).expect("params");
        params.self_signed(&key).expect("self-signed")
    }

    #[test]
    fn the_first_directory_with_certificates_is_the_one_read() {
        let root = std::env::temp_dir().join(format!("sip-core-ca-{}", uuid::Uuid::new_v4()));
        let [missing, empty, new, old] =
            ["missing", "empty", "new", "old"].map(|name| root.join(name));
        for directory in [&empty, &new, &old] {
            std::fs::create_dir_all(directory).expect("directory");
        }
        let (pem, der, outdated) = (certificate(), certificate(), certificate());
        std::fs::write(new.join("1.0"), format!("text before it\n{}", pem.pem())).expect("PEM");
        std::fs::write(new.join("2.0"), der.der()).expect("DER");
        std::fs::write(old.join("1.0"), outdated.der()).expect("DER");

        let paths = [&missing, &empty, &new, &old].map(|path| path.to_str().expect("UTF-8"));
        let mut found = first_with_certificates(&paths).expect("certificates");
        let nothing = first_with_certificates(&paths[..2]);
        std::fs::remove_dir_all(&root).expect("clean up");

        let mut wanted = [pem.der().clone(), der.der().clone()];
        found.sort_by(|a, b| a.as_ref().cmp(b.as_ref()));
        wanted.sort_by(|a, b| a.as_ref().cmp(b.as_ref()));
        assert_eq!(found, wanted);
        assert!(nothing.is_err());
    }
}
