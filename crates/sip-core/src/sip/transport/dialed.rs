//! The connections that we open ourselves. Lines of one server share a connection: requests find it by
//! the address alone.
//!
//! WORKAROUND(rsipstack 0.8.13): it knows only the address of the server and not the name that its
//! certificate has to be for. Delete when `tls.rs` and `websocket.rs` are deleted.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use rsipstack::transport::TransportLayer;
use rsipstack::transport::connection::SipConnection;

use crate::error::SipResult;

/// One connection, held while it is being opened, so that lines starting together open one.
type Slot = Arc<tokio::sync::Mutex<Option<SipConnection>>>;

#[derive(Default)]
pub(super) struct Dialed(Mutex<HashMap<(String, SocketAddr), Slot>>);

impl Dialed {
    /// Opens the connection to `server` (`host:port`) at `address`, unless it is open.
    pub async fn ensure(
        &self,
        layer: &TransportLayer,
        (server, address): (&str, SocketAddr),
        dial: impl Future<Output = SipResult<SipConnection>>,
    ) -> SipResult<()> {
        let slot = {
            let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(slots.entry((server.to_owned(), address)).or_default())
        };
        let mut open = slot.lock().await;
        if !open.as_ref().is_some_and(is_alive) {
            let connection = dial.await?;
            layer.add_connection(connection.clone());
            *open = Some(connection);
        }
        Ok(())
    }
}

fn is_alive(connection: &SipConnection) -> bool {
    connection
        .cancel_token()
        .is_some_and(|ended| !ended.is_cancelled())
}

/// The host in `host:port`, without the brackets of an IPv6 address.
pub(super) fn host_of(server: &str) -> &str {
    let host = server.rsplit_once(':').map_or(server, |(host, _)| host);
    host.trim_start_matches('[').trim_end_matches(']')
}
