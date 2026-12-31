//! The server of a line, and the way that its REGISTER takes.

use std::net::SocketAddr;

use rsipstack::transport::SipAddr;

use super::LineContext;
use crate::Transport;
use crate::sip::line::params::LineParams;
use crate::sip::line::place::Place;
use crate::sip::transport::way::{Way, way_to};

/// Where the line's requests go, and over which transport.
fn stream_target(params: &LineParams, server: SocketAddr) -> SipAddr {
    let mut target = SipAddr::from(server);
    target.r#type = Some(match params.transport {
        Transport::Auto | Transport::Udp => rsipstack::sip::Transport::Udp,
        Transport::Tcp => rsipstack::sip::Transport::Tcp,
        Transport::Tls => rsipstack::sip::Transport::Tls,
        Transport::Wss => rsipstack::sip::Transport::Wss,
    });
    target
}

/// The way that REGISTER takes.
pub(super) async fn flow_to_server(
    ctx: &LineContext,
    params: &LineParams,
    proxy: Option<SocketAddr>,
) -> Result<Way, String> {
    let target = stream_target(params, proxy.ok_or("the server has no usable address")?);
    way_to(ctx.lines.network(), &ctx.endpoint, &target).await
}

/// Opens the connection that `rsipstack` must not open by itself (TLS, WSS); for the other lines
/// there is nothing to do. `address` is one of `place`.
pub(super) async fn open_connection(
    ctx: &LineContext,
    params: &LineParams,
    place: &Place,
    address: SocketAddr,
) -> Result<(), String> {
    if !place.transport.is_encrypted() {
        return Ok(());
    }
    let layer = &ctx.endpoint.transport_layer;
    let server = place.certified_name();
    let opened = if place.transport == Transport::Tls {
        ctx.tls.clone()?.ensure(layer, &server, address).await
    } else {
        let dialer = ctx.websocket.clone()?;
        dialer
            .ensure(layer, (&server, address), &params.ws_path)
            .await
    };
    opened.map_err(|err| err.to_string())
}
