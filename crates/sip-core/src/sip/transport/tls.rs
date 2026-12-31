//! Opens the connection of a TLS line. The certificate has to be for the server that the line names
//! (RFC 5922 section 7.2): its proxy, its registrar or its backup server.
//!
//! WORKAROUND(rsipstack 0.8.13): it checks the certificate for the bare address, once we have
//! resolved the name. Delete when it dials an address with a separate server name; then its `lookup`
//! replaces `TlsDialer`, `dialed.rs` and `UNUSABLE_NAME`, if it also takes our pins.

use std::net::SocketAddr;
use std::sync::Arc;

use rsipstack::platform::CancellationToken;
use rsipstack::sip::Transport as Wire;
use rsipstack::transport::connection::SipConnection;
use rsipstack::transport::tls::{TlsConfig, TlsConnection};
use rsipstack::transport::{SipAddr, TransportLayer};
use rustls::client::danger::ServerCertVerifier;

use super::dialed::{Dialed, host_of};
use crate::error::{SipError, SipResult};

/// The server name `rsipstack` would check. It is no valid name, so `rsipstack` never opens a TLS
/// connection by itself: it would ask for the bare address, which no certificate names.
pub(super) const UNUSABLE_NAME: &str = " ";

/// What every TLS connection of the lines has in common.
pub(crate) struct TlsDialer {
    /// Holds our own certificate; the one of the server is up to `verifier`.
    config: TlsConfig,
    verifier: Arc<dyn ServerCertVerifier>,
    cancel: CancellationToken,
    open: Dialed,
}

impl TlsDialer {
    /// `identity` is our certificate and its key, as PEM.
    pub(super) fn new(
        verifier: Arc<dyn ServerCertVerifier>,
        identity: Option<(Vec<u8>, Vec<u8>)>,
        cancel: CancellationToken,
    ) -> Self {
        let (client_cert, client_key) = identity.unzip();
        Self {
            config: TlsConfig {
                ca_certs: Some(Vec::new()),
                client_cert,
                client_key,
                ..Default::default()
            },
            verifier,
            cancel,
            open: Dialed::default(),
        }
    }

    /// Makes sure of a connection to `address`, which has to prove that it is `server`
    /// (`host:port`).
    pub(in crate::sip) async fn ensure(
        &self,
        layer: &TransportLayer,
        server: &str,
        address: SocketAddr,
    ) -> SipResult<()> {
        let dial = async {
            let mut target = SipAddr::from(address);
            target.r#type = Some(Wire::Tls);
            let config = TlsConfig {
                sni_hostname: Some(host_of(server).to_owned()),
                ..self.config.clone()
            };
            let connection = TlsConnection::connect(
                &target,
                Some(&config),
                Some(Arc::clone(&self.verifier)),
                Some(self.cancel.child_token()),
            );
            let connection = connection
                .await
                .map_err(|err| SipError::Sip(format!("TLS error: {err}")))?;
            Ok(SipConnection::Tls(connection))
        };
        self.open.ensure(layer, (server, address), dial).await
    }
}
