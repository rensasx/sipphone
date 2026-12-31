//! RTCP socket setup, report scheduling, and SRTCP sealing/opening for a media session.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::net::UdpSocket;

use super::MediaStats;
use crate::media::rtcp::Feedback;
use crate::media::security::srtp::Srtp;

/// Seconds between RTCP reports (RFC 3550 §6.2 asks for at least 5 s on a call this small), and
/// the wait before the first, so the round trip shows early. Tests run faster.
pub(super) const RTCP_INTERVAL: Duration = if cfg!(test) {
    Duration::from_millis(150)
} else {
    Duration::from_secs(5)
};

pub(super) const RTCP_FIRST_REPORT: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(2)
};

/// An incoming RTCP datagram as a plain compound packet: decrypted and checked when the call is
/// encrypted (so plain RTCP is refused there).
pub(super) fn open_rtcp<'a>(
    srtp: Option<&mut Srtp>,
    data: &'a [u8],
) -> Option<std::borrow::Cow<'a, [u8]>> {
    match srtp {
        Some(srtp) => srtp.unprotect_rtcp(data).map(std::borrow::Cow::Owned),
        None => Some(std::borrow::Cow::Borrowed(data)),
    }
}

/// An outgoing RTCP packet as it goes on the wire; `None` when SRTCP cannot protect it.
pub(super) fn seal_rtcp(srtp: Option<&mut Srtp>, packet: Vec<u8>) -> Option<Vec<u8>> {
    match srtp {
        Some(srtp) => {
            let sealed = srtp.protect_rtcp(&packet);
            if sealed.is_none() {
                tracing::warn!("SRTCP could not protect a report; it was not sent");
            }
            sealed
        }
        None => Some(packet),
    }
}

/// The socket for RTCP: the port after the RTP one, where the far end looks for it by default
/// (RFC 3550 §11). `None` when that port is taken; the call then runs without reports.
pub(super) fn bind_rtcp(rtp: &UdpSocket) -> Option<UdpSocket> {
    let local = rtp.local_addr().ok()?;
    let port = local.port().checked_add(1)?;
    let socket = std::net::UdpSocket::bind((local.ip(), port))
        .inspect_err(
            |err| tracing::debug!(%err, port, "no RTCP port; the call runs without reports"),
        )
        .ok()?;
    socket.set_nonblocking(true).ok()?;
    UdpSocket::from_std(socket).ok()
}

/// Makes what the far end's reports said readable by `MediaSession::quality`.
pub(super) fn publish(stats: &MediaStats, feedback: Feedback) {
    if let Some(trip) = feedback.round_trip {
        stats
            .round_trip_us
            .store(trip.as_micros() as u64 + 1, Ordering::Relaxed);
    }
    if let Some(permille) = feedback.far_loss_permille {
        stats
            .far_loss_permille
            .store(u32::from(permille) + 1, Ordering::Relaxed);
    }
    if let Some(far_lost) = feedback.far_lost {
        stats.far_lost.store(far_lost + 1, Ordering::Relaxed);
    }
}

/// Where the far end's RTCP is: the RTP port when they share it, an explicit `a=rtcp:` port, or
/// RTP port + 1.
pub(super) fn rtcp_peer(
    remote: SocketAddr,
    rtcp_port: Option<u16>,
    rtcp_mux: bool,
) -> Option<SocketAddr> {
    if rtcp_mux {
        return Some(remote);
    }
    let port = rtcp_port.or_else(|| remote.port().checked_add(1))?;
    Some(SocketAddr::new(remote.ip(), port))
}

/// Completes at `at`, or never when RTCP is off.
pub(super) async fn report_due(enabled: bool, at: tokio::time::Instant) {
    if enabled {
        tokio::time::sleep_until(at).await;
    } else {
        std::future::pending::<()>().await;
    }
}
