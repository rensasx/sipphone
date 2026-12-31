//! Reports a running call's detailed statistics for as long as the shell asks for them.

use std::net::SocketAddr;
use std::time::Duration;

use rsipstack::sip::Host;
use rsipstack::transaction::key::TransactionRole;
use tokio::sync::watch;
use tokio::time::Instant;

use super::active::{RunningCall, at};
use super::port::in_ipv4;
use crate::{CallEvent, CallStatistics, IceState, OutsideAddress, SeenBy, SessionRefresh};

/// Says when the next report is due, and notices at once when the interval changes.
pub(super) struct StatisticsClock {
    interval: watch::Receiver<Option<Duration>>,
    next: Option<Instant>,
}

impl StatisticsClock {
    pub fn new(mut interval: watch::Receiver<Option<Duration>>) -> Self {
        let next = interval.borrow_and_update().map(|_| Instant::now());
        Self { interval, next }
    }

    pub fn is_on(&self) -> bool {
        self.interval.borrow().is_some()
    }

    /// Completes when a report is due; never while nobody asks for one.
    pub async fn due(&mut self) {
        loop {
            tokio::select! {
                () = at(self.next) => {
                    let every = *self.interval.borrow();
                    self.next = every.map(|every| Instant::now() + every);
                    return;
                }
                changed = self.interval.changed() => {
                    if changed.is_err() {
                        self.next = None;
                        return std::future::pending().await;
                    }
                    let on = self.interval.borrow_and_update().is_some();
                    self.next = on.then(Instant::now);
                }
            }
        }
    }
}

/// Our address outside, from whoever knows most about the audio: the far end (ICE), then the STUN or
/// TURN server, then the SIP server.
fn outside(
    ice: &IceState,
    told: Option<(SocketAddr, SeenBy)>,
    sip: Option<Host>,
) -> Option<OutsideAddress> {
    let of_audio = |address: SocketAddr, seen_by| OutsideAddress {
        ip: address.ip(),
        port: Some(address.port()),
        seen_by,
    };
    if let IceState::Connected { ours: Some(ours) } = ice {
        return Some(of_audio(ours.address, SeenBy::Ice));
    }
    if let Some((address, seen_by)) = told {
        return Some(of_audio(address, seen_by));
    }
    match sip? {
        Host::IpAddr(ip) => Some(OutsideAddress {
            ip,
            port: None,
            seen_by: SeenBy::Sip,
        }),
        Host::Domain(_) => None,
    }
}

impl RunningCall {
    pub(super) async fn report_statistics(&self) {
        let Some(media) = self.session.statistics().await else {
            return;
        };
        let ours = &self.local_sdp;
        let sip = self.hub.lines.public_address(self.params.line_id);
        // An address that we have from the SIP server is not one that STUN has told.
        let from_sip = in_ipv4(sip.clone(), self.local);
        let told = self.public().filter(|told| Some(*told) != from_sip);
        // A line without a STUN server has asked its TURN server.
        let asked = match self.params.stun_server {
            Some(_) => SeenBy::Stun,
            None => SeenBy::Turn,
        };
        let told = told.map(|address| (address, asked));
        let sip = sip.map(|address| address.host);
        let statistics = CallStatistics {
            incoming: self.dialog.role() == TransactionRole::Server,
            number: self.other_side.clone(),
            lasted: self.answered_at.elapsed(),
            far_end_software: self.software.clone(),
            session_refresh: self.timer.map(|timer| SessionRefresh {
                expires: timer.interval,
                by_us: timer.we_refresh,
            }),
            transport: self.params.transport,
            sip_server: self.params.server.host_with_port.to_string(),
            sip_call_id: self.dialog.id().call_id,
            local_media: self.local,
            announced_local: SocketAddr::new(ours.addr, ours.port),
            outside: outside(&media.path.ice, told, sip),
            sdp_profile: ours.profile.name(),
            dtls: self.protection.parties(self.fingerprint()),
            media,
        };
        self.hub.emit(CallEvent::Statistics(Box::new(statistics)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IceCandidate;

    fn address(text: &str) -> SocketAddr {
        text.parse().expect("an address")
    }

    fn seen(ip: &str, port: Option<u16>, seen_by: SeenBy) -> Option<OutsideAddress> {
        let ip = ip.parse().expect("an IP address");
        Some(OutsideAddress { ip, port, seen_by })
    }

    #[test]
    fn the_outside_address_comes_from_whoever_knows_most_about_the_audio() {
        let found = IceState::Connected {
            ours: Some(IceCandidate {
                kind: String::from("prflx"),
                address: address("192.0.2.1:30000"),
            }),
        };
        let nameless = IceState::Connected { ours: None };
        let public = address("198.51.100.7:41000");
        let stun = Some((public, SeenBy::Stun));
        let turn = Some((public, SeenBy::Turn));
        let sip = || Some(Host::IpAddr("203.0.113.9".parse().expect("an IP address")));

        let by_ice = seen("192.0.2.1", Some(30000), SeenBy::Ice);
        let by_stun = seen("198.51.100.7", Some(41000), SeenBy::Stun);
        let by_sip = seen("203.0.113.9", None, SeenBy::Sip);
        assert_eq!(outside(&found, stun, sip()), by_ice);
        let by_turn = seen("198.51.100.7", Some(41000), SeenBy::Turn);
        assert_eq!(outside(&IceState::Off, turn, sip()), by_turn);
        for ice in [IceState::Off, IceState::Checking, nameless] {
            assert_eq!(outside(&ice, stun, sip()), by_stun);
            assert_eq!(outside(&ice, None, sip()), by_sip);
            assert_eq!(outside(&ice, None, None), None);
        }
    }

    #[test]
    fn a_name_is_no_address_and_ipv6_is_one() {
        let name = Host::Domain("phone.example.com".into());
        assert_eq!(outside(&IceState::Off, None, Some(name)), None);
        let v6 = Host::IpAddr("2001:db8::7".parse().expect("an IP address"));
        let by_sip = seen("2001:db8::7", None, SeenBy::Sip);
        assert_eq!(outside(&IceState::Off, None, Some(v6)), by_sip);
    }
}
