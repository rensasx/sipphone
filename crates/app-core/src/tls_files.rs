//! The TLS files of the user: an extra CA and a client certificate with its key.

use std::path::Path;

use crate::models::TlsMaterial;
use crate::outside_file;

/// Room for the certificates of every authority there is.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Reads the configured files; an empty path means the default file in `certs/` of the data folder.
pub fn read_tls_material(
    data_dir: Option<&Path>,
    ca_path: &str,
    cert_path: &str,
    key_path: &str,
) -> TlsMaterial {
    let certs_dir = data_dir.map(|d| d.join("certs"));
    let read_opt = |path: &str, default_name: &str, kind: &str| -> Option<Vec<u8>> {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return match outside_file::read(Path::new(trimmed), MAX_BYTES) {
                Ok(bytes) => Some(bytes),
                Err(err) => {
                    tracing::warn!(path = trimmed, %err, "cannot read TLS {kind} file");
                    None
                }
            };
        }
        let default_path = certs_dir.as_ref()?.join(default_name);
        match outside_file::read(&default_path, MAX_BYTES) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                tracing::warn!(path = %default_path.display(), %err, "cannot read TLS {kind} file");
                None
            }
        }
    };
    let ca_pem = read_opt(ca_path, "ca.pem", "CA");
    let client_identity = match (
        read_opt(cert_path, "client.pem", "client cert"),
        read_opt(key_path, "client.key", "client key"),
    ) {
        (Some(cert), Some(key)) => Some((cert, key)),
        _ => None,
    };
    TlsMaterial {
        ca_pem,
        client_identity,
    }
}
