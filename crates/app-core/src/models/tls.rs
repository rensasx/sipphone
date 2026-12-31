//! The TLS files of the user as the engine gets them.

/// What the engine needs from the `certs/` folder or the configured paths.
#[derive(Clone, Default)]
pub struct TlsMaterial {
    pub ca_pem: Option<Vec<u8>>,
    /// The certificate and its private key.
    pub client_identity: Option<(Vec<u8>, Vec<u8>)>,
}

/// The key never reaches a log.
impl std::fmt::Debug for TlsMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsMaterial")
            .field("ca_pem", &self.ca_pem.is_some())
            .field(
                "client_identity",
                &self.client_identity.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_private_key_is_not_printed() {
        let material = TlsMaterial {
            ca_pem: None,
            client_identity: Some((b"cert".to_vec(), vec![75, 69, 89])),
        };
        let shown = format!("{material:?}");
        assert!(shown.contains("<redacted>"));
        assert!(!shown.contains("75"));
    }
}
