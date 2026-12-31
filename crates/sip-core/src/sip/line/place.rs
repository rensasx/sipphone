//! A place that the server of a line is at, and the line as it goes there.

use rsipstack::sip::Param;

use super::params::{LineParams, ServerName, contact_transport_params, registrar_uri};
use crate::Transport;

/// One way to speak to the server of a line, from the DNS or from what is usual (RFC 3263).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sip) struct Place {
    pub transport: Transport,
    /// The server as the user has typed it. Its certificate has to be for this name and not for one
    /// that only the DNS tells, which anybody on the way could forge (RFC 5922 section 7.3).
    pub name: String,
    pub host: String,
    pub port: u16,
}

impl Place {
    /// `server` itself, without a word from the DNS.
    pub fn usual(server: &ServerName, transport: Transport) -> Self {
        Self {
            transport,
            name: server.host.clone(),
            host: server.host.clone(),
            port: server.port.unwrap_or(transport.default_port()),
        }
    }

    pub fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// What the certificate has to be for, with the port of the connection.
    pub fn certified_name(&self) -> String {
        format!("{}:{}", self.name, self.port)
    }
}

impl LineParams {
    /// The same line with its server at `place`.
    pub fn at(&self, place: &Place) -> Self {
        let host = self.server.host_with_port.host.to_string();
        let mut params = self.clone();
        match registrar_uri(&host, self.port, place.transport) {
            Ok(server) => params.server = server,
            Err(err) => tracing::warn!(%err, "the address of the registrar stays as it was"),
        }
        params.transport = place.transport;
        params.hop = ServerName {
            host: place.host.clone(),
            port: Some(place.port),
        };
        params
    }

    /// The same line and server over TCP, for what does not fit into a UDP packet
    /// (RFC 3261 section 18.1.1).
    pub fn over_tcp(&self) -> Self {
        let mut params = self.clone();
        params.transport = Transport::Tcp;
        let server = &mut params.server.params;
        server.retain(|param| !matches!(param, Param::Transport(_)));
        server.extend(contact_transport_params(Transport::Tcp));
        params
    }

    /// Whether a subscription goes where the PBX routes it, and not always to the server of the line.
    pub fn follows_routes(&self) -> bool {
        self.hop_is_domain && !self.transport.is_encrypted()
    }
}
