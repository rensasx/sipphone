//! Opens the connection of a WSS line (RFC 7118): TLS that trusts what the other lines trust, then
//! the WebSocket handshake. From there on `rsipstack` reads, writes and closes it.
//!
//! WORKAROUND(rsipstack 0.8.13): it dials only the IP address and without our certificates and
//! pins, so that way is blocked (`UNUSABLE_PATH`). Delete when it takes a server name and a TLS
//! configuration for WebSocket; then its `lookup` replaces this file.

use std::net::SocketAddr;
use std::sync::Arc;

use futures_util::StreamExt as _;
use rsipstack::platform::CancellationToken;
use rsipstack::sip::Transport as Wire;
use rsipstack::transport::connection::SipConnection;
use rsipstack::transport::websocket::{WebSocketConnection, WebSocketInner};
use rsipstack::transport::{SipAddr, TransportLayer};
use rustls::ClientConfig;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::SEC_WEBSOCKET_PROTOCOL;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, client_async_with_config};

use super::dialed::{Dialed, host_of};
use super::pinning::crypto_provider;
use crate::error::{SipError, SipResult};

/// The path `rsipstack` would dial. It makes no valid URL, so it never opens a connection whose
/// certificate nobody checked, nor one without TLS.
pub(super) const UNUSABLE_PATH: &str = " ";

/// The name of SIP in the WebSocket handshake (RFC 7118 section 4).
const SUBPROTOCOL: HeaderValue = HeaderValue::from_static("sip");

/// No SIP message is longer; the default of the library is 64 MiB.
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// `verifier` checks the certificate of the server; `identity` is our certificate and its key, as PEM.
pub(super) fn client_config(
    verifier: Arc<dyn ServerCertVerifier>,
    identity: Option<(&[u8], &[u8])>,
) -> SipResult<ClientConfig> {
    let failed = |err: &dyn std::fmt::Display| SipError::Sip(format!("TLS setup: {err}"));
    let config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| failed(&err))?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    match identity {
        Some((certificate, key)) => {
            let chain = CertificateDer::pem_slice_iter(certificate)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| failed(&err))?;
            let key = PrivateKeyDer::from_pem_slice(key).map_err(|err| failed(&err))?;
            config
                .with_client_auth_cert(chain, key)
                .map_err(|err| failed(&err))
        }
        None => Ok(config.with_no_client_auth()),
    }
}

/// What every WSS connection of the app has in common.
pub(crate) struct WebSocketDialer {
    tls: TlsConnector,
    cancel: CancellationToken,
    open: Dialed,
}

impl WebSocketDialer {
    /// `verifier` checks the certificate of the server; `identity` is our certificate and its key,
    /// as PEM.
    pub(super) fn new(
        verifier: Arc<dyn ServerCertVerifier>,
        identity: Option<(&[u8], &[u8])>,
        cancel: CancellationToken,
    ) -> SipResult<Self> {
        let config = client_config(verifier, identity)?;
        Ok(Self {
            tls: TlsConnector::from(Arc::new(config)),
            cancel,
            open: Dialed::default(),
        })
    }

    /// Makes sure of a connection to `address`, which has to prove that it is `server`
    /// (`host:port`).
    pub(in crate::sip) async fn ensure(
        &self,
        layer: &TransportLayer,
        (server, address): (&str, SocketAddr),
        path: &str,
    ) -> SipResult<()> {
        let dial = self.connect(server, address, path);
        self.open.ensure(layer, (server, address), dial).await
    }

    async fn connect(
        &self,
        server: &str,
        address: SocketAddr,
        path: &str,
    ) -> SipResult<SipConnection> {
        let failed = |err: &dyn std::fmt::Display| SipError::Sip(format!("WebSocket: {err}"));
        let name = ServerName::try_from(host_of(server).to_owned()).map_err(|err| failed(&err))?;
        let mut request = format!("wss://{server}{path}")
            .into_client_request()
            .map_err(|err| failed(&err))?;
        let headers = request.headers_mut();
        headers.insert(SEC_WEBSOCKET_PROTOCOL, SUBPROTOCOL);

        let tcp = TcpStream::connect(address)
            .await
            .map_err(|err| failed(&err))?;
        tcp.set_nodelay(true).map_err(|err| failed(&err))?;
        let own_address = tcp.local_addr().map_err(|err| failed(&err))?;
        let tls = self.tls.connect(name, tcp).await;
        let stream = MaybeTlsStream::Rustls(tls.map_err(|err| failed(&err))?);
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        // It also checks that the server speaks SIP: the subprotocol has to come back.
        let (socket, _) = client_async_with_config(request, stream, Some(limits))
            .await
            .map_err(|err| failed(&err))?;
        let (sink, read) = socket.split();
        Ok(SipConnection::WebSocket(WebSocketConnection {
            inner: Arc::new(WebSocketInner {
                local_addr: secure(own_address),
                remote_addr: secure(address),
                ws_sink: Mutex::new(sink),
                ws_read: Mutex::new(Some(read)),
            }),
            cancel_token: Some(self.cancel.child_token()),
        }))
    }
}

/// The address as `rsipstack` looks for a WSS connection.
pub(super) fn secure(address: SocketAddr) -> SipAddr {
    let mut address = SipAddr::from(address);
    address.r#type = Some(Wire::Wss);
    address
}
