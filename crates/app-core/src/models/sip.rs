//! Rules for editing a line that every shell shares; the line itself lives in `sip-core`.

use std::num::NonZeroU16;

use sip_core::{SipLine, SrtpMode, Transport};

/// Changes the transport together with what depends on it: a port that was only the usual one of
/// the old transport, and the SRTP mode that suits the transport.
pub fn change_transport(line: &mut SipLine, transport: Transport) {
    if line.port.map(NonZeroU16::get) == Some(line.transport.default_port()) {
        line.port = None;
    }
    line.transport = transport;
    line.srtp = match transport {
        Transport::Udp => SrtpMode::Disabled,
        Transport::Auto | Transport::Tls | Transport::Tcp => SrtpMode::Optional,
        // A server takes the far end of a WebSocket for a WebRTC phone.
        Transport::Wss => SrtpMode::Dtls,
    };
}

/// The user and the host of `user@host[:port]`.
fn user_and_host(address: &str) -> Option<(&str, &str)> {
    let (user, host) = address.split_once('@')?;
    let user = user.trim();
    let host = host.split(':').next().unwrap_or_default().trim();
    (!user.is_empty() && !host.is_empty()).then_some((user, host))
}

/// The user part of `user@host`, or the whole text without a host.
pub fn user_of(address: &str) -> &str {
    address.split('@').next().unwrap_or(address)
}

/// The address of an extension on the PBX of this line.
pub(crate) fn address_on(line: &SipLine, extension: &str) -> String {
    let domain = line.domain.trim();
    let host = if domain.is_empty() {
        line.sip_server.trim()
    } else {
        domain
    };
    format!("{extension}@{host}")
}

/// The address is on the PBX of this line.
pub(crate) fn line_serves(line: &SipLine, address: &str) -> bool {
    user_and_host(address).is_some_and(|(_, host)| {
        [&line.domain, &line.sip_server]
            .iter()
            .any(|name| name.trim().eq_ignore_ascii_case(host))
    })
}

/// The address is this line itself: calls to it ring here.
pub(crate) fn line_owns(line: &SipLine, address: &str) -> bool {
    line_serves(line, address)
        && user_and_host(address).is_some_and(|(user, _)| {
            [&line.extension, &line.username]
                .iter()
                .any(|name| name.trim().eq_ignore_ascii_case(user))
        })
}
