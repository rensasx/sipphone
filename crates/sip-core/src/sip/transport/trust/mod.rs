//! System TLS trust anchors as PEM, the format the SIP stack accepts for server verification.
//!
//! Each OS file only reads its certificate store; checking and encoding are shared here.

#[cfg(target_os = "android")]
mod android;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", test))]
mod directory;
#[cfg(target_os = "ios")]
mod ios;

#[cfg(target_os = "android")]
use android::system_certificates;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use desktop::system_certificates;
#[cfg(target_os = "ios")]
use ios::system_certificates;

use crate::error::{SipError, SipResult};

/// Loads the operating system's trusted CA certificates as one PEM bundle.
/// Blocking: reads the OS certificate store, so call it from `spawn_blocking`.
pub(super) fn system_roots_pem() -> SipResult<Vec<u8>> {
    let mut pem = String::new();
    for cert in system_certificates()? {
        // One malformed system certificate must not disable TLS for every line.
        if rustls::RootCertStore::empty().add(cert.clone()).is_err() {
            tracing::warn!("skipped a system certificate that is not a valid trust anchor");
            continue;
        }
        pem.push_str(&der_to_pem(cert.as_ref()));
    }
    if pem.is_empty() {
        return Err(SipError::Sip(String::from(
            "no usable system CA certificates were found",
        )));
    }
    Ok(pem.into_bytes())
}

/// PEM line width fixed by RFC 7468.
const PEM_LINE_WIDTH: usize = 64;

fn der_to_pem(der: &[u8]) -> String {
    use base64::Engine as _;
    let body = base64::engine::general_purpose::STANDARD.encode(der);
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in body.as_bytes().chunks(PEM_LINE_WIDTH) {
        // Base64 output is ASCII, so every chunk is valid UTF-8.
        pem.push_str(&String::from_utf8_lossy(chunk));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

#[cfg(test)]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn der_to_pem_wraps_and_round_trips() {
        let der: Vec<u8> = (0..=255u8).cycle().take(300).collect();
        let pem = der_to_pem(&der);

        let mut lines = pem.lines();
        assert_eq!(lines.next(), Some("-----BEGIN CERTIFICATE-----"));
        let body: Vec<&str> = lines
            .by_ref()
            .take_while(|l| !l.starts_with("-----"))
            .collect();
        assert!(body.iter().all(|l| l.len() <= PEM_LINE_WIDTH));
        assert!(body.len() > 1, "300 bytes need several 64-column lines");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(body.concat())
            .expect("base64 body");
        assert_eq!(decoded, der);
        assert!(pem.ends_with("-----END CERTIFICATE-----\n"));
    }

    #[test]
    fn system_store_yields_usable_roots() {
        let pem = system_roots_pem().expect("system roots");
        let text = String::from_utf8(pem).expect("utf8");
        assert!(text.matches("BEGIN CERTIFICATE").count() > 10);
    }
}
