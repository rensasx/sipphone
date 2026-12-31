//! The socket a call's audio uses, and what we can say about it: its addresses, our certificate and
//! the terms of the media that runs on it.

use std::net::{IpAddr, SocketAddr};

use rsipstack::sip::{Host, HostWithPort};

use super::helpers::{bind_rtp, sip_err};
use super::nat_servers::{Found, NatServers};
use crate::DtlsCertificate;
use crate::config::NetworkBackend;
use crate::error::{SipError, SipResult};
use crate::media::nat::ice::IceTerms;
use crate::media::nat::socket::AudioSocket;
use crate::media::nat::stun;
use crate::media::sdp::AudioSdp;
use crate::media::sdp::candidates::IceDescription;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::security::dtls::{Handshake, Identity};
use crate::media::security::protection::Protection;
use crate::media::security::srtp::Srtp;
use crate::media::session::Security;
use crate::sip::line::params::LineParams;

/// What a call wants of its port.
#[derive(Debug, Clone, Copy)]
pub(super) struct Needs {
    /// The far end may use ICE: without it nobody hears of an address on a TURN server.
    pub relay: bool,
    /// The keys are made with DTLS.
    pub certificate: bool,
}

pub(super) struct MediaPort {
    pub socket: AudioSocket,
    /// Our address on this device.
    pub local: SocketAddr,
    /// The address to tell instead: the one a STUN server saw, or see `in_ipv4`.
    public: Option<SocketAddr>,
    /// The server that has seen it; it has to be asked again until the call begins.
    stun: Option<SocketAddr>,
    /// Our certificate, when the keys are made with DTLS.
    pub identity: Option<Identity>,
    /// Why the TURN server refuses us, for the user.
    pub turn_refusal: Option<String>,
}

/// Our address in the kind of IP that the server speaks, when a NAT64 is between us: an IPv4 server
/// cannot read ours. The server has seen our IP, the port is a guess: as behind any NAT without STUN,
/// it has to send the audio to where ours comes from.
pub(super) fn in_ipv4(seen: Option<HostWithPort>, local: SocketAddr) -> Option<SocketAddr> {
    match seen?.host {
        Host::IpAddr(ip) if ip.is_ipv4() && local.is_ipv6() => Some((ip, local.port()).into()),
        _ => None,
    }
}

/// The address the far end is told, and our ICE description on a line that uses it. An address that
/// ICE cannot use costs ICE, not the call. Only the checks can tell whether the way over a TURN server
/// (`relayed`) is needed, so without them the far end does not hear of it.
pub(super) fn describe_address(
    sdp: &mut AudioSdp,
    local: SocketAddr,
    public: Option<SocketAddr>,
    relayed: &[SocketAddr],
    with_ice: bool,
) {
    let told = public.unwrap_or(local);
    (sdp.addr, sdp.port) = (told.ip(), told.port());
    sdp.ice = None;
    if with_ice {
        match IceDescription::ours(local, public, relayed) {
            Ok(ours) => sdp.ice = Some(ours),
            Err(err) => tracing::warn!(%err, "the call goes on without ICE"),
        }
    }
}

/// Making an RSA key takes too long for an async thread.
async fn new_identity(kind: DtlsCertificate) -> SipResult<Identity> {
    tokio::task::spawn_blocking(move || Identity::generate(kind))
        .await
        .map_err(sip_err)?
}

impl MediaPort {
    /// Opens a socket for one call. A server for NAT that is silent costs its address only.
    /// `seen` is where the server of the line sees us.
    pub async fn open(
        (network, nat): (&NetworkBackend, &NatServers),
        params: &LineParams,
        ip: IpAddr,
        seen: Option<HostWithPort>,
        needs: Needs,
    ) -> SipResult<Self> {
        let mut socket = AudioSocket::from(bind_rtp(ip).await?);
        let local = SocketAddr::new(ip, socket.local_addr().map_err(sip_err)?.port());
        let Found { stun, turn } = nat.find(network, params, ip).await;
        let turn = turn.filter(|_| needs.relay);
        let asking = async {
            let told = stun::public_address(socket.as_udp(), stun?).await;
            told.inspect_err(|err| tracing::debug!(%err, "STUN")).ok()
        };
        let (lease, told) = tokio::join!(nat.lease(turn), nat.public_address(stun, asking));
        let (lease, turn_refusal) = match lease {
            Ok(lease) => (lease, None),
            Err(why) => (None, Some(why)),
        };
        socket.set_lease(lease);
        let public = told.or_else(|| in_ipv4(seen, local));
        let identity = if needs.certificate {
            Some(new_identity(params.dtls_certificate).await?)
        } else {
            None
        };
        Ok(Self {
            socket,
            local,
            public,
            stun: told.and(stun),
            identity,
            turn_refusal,
        })
    }

    /// Keeps what the far end was told of us true while it has not answered. Never ends.
    pub async fn keep(&mut self) -> std::convert::Infallible {
        self.socket.keep(self.stun).await
    }

    pub fn fingerprint(&self) -> Option<Fingerprint> {
        self.identity.as_ref().map(Identity::fingerprint)
    }

    /// Tells the far end where this socket is.
    pub fn describe(&self, sdp: &mut AudioSdp, with_ice: bool) {
        let relayed = self.socket.relayed();
        describe_address(sdp, self.local, self.public, relayed, with_ice);
    }

    /// The socket with everything that protects its audio.
    pub fn secure(self, protection: &Protection) -> SipResult<(AudioSocket, Security)> {
        let security = match protection {
            Protection::Plain => Security::Plain,
            Protection::Sdes(keys) => Security::Srtp(
                Box::new(Srtp::new(&keys.local)),
                Box::new(Srtp::new(&keys.remote)),
            ),
            Protection::Dtls { role, theirs } => {
                let identity = self
                    .identity
                    .ok_or_else(|| SipError::Sip("the call has no certificate for DTLS".into()))?;
                let now = std::time::Instant::now();
                let handshake = Handshake::new(identity, *role, *theirs, now)?;
                Security::Dtls(Box::new(handshake))
            }
        };
        Ok((self.socket, security))
    }
}

/// The ICE checks both descriptions ask for; `None` when one side does without.
pub(super) fn ice_terms(
    ours: &AudioSdp,
    theirs: &AudioSdp,
    local: SocketAddr,
    we_offered: bool,
) -> Option<IceTerms> {
    Some(IceTerms {
        ours: ours.ice.clone()?,
        theirs: theirs.ice.clone()?,
        local,
        we_offered,
    })
}
