//! What is known of the lines, and how much of it a line leaves behind.

use std::net::SocketAddr;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::sip::transport::TrustedPeers;
use crate::{SipEvent, SipLine};

pub(super) const LINE: LineId = LineId::from_u128(1);
pub(super) const OTHER: LineId = LineId::from_u128(2);

pub(super) fn ip(last: u8) -> IpAddr {
    IpAddr::from([192, 0, 2, last])
}

fn at(address: &str) -> HostWithPort {
    HostWithPort::try_from(address).expect("an address")
}

pub(super) fn params(line_id: LineId, username: &str) -> Arc<LineParams> {
    let mut line = SipLine::new_template(line_id, 1);
    line.domain = String::from("192.0.2.1");
    line.username = String::from(username);
    line.password = String::from("secret");
    line.has_password = true;
    Arc::new(LineParams::from_line(&line).expect("valid"))
}

/// A table, the peers as the transport sees them, and the news it tells.
pub(super) fn table() -> (LineTable, TrustedPeers, UnboundedReceiver<SipEvent>) {
    let (events, news) = unbounded_channel();
    let peers = Peers::default();
    let view = peers.view();
    (
        LineTable::new(peers, events, crate::NetworkBackend::System),
        view,
        news,
    )
}

/// A line of `alice` that its server at `ip(1)` has registered.
fn registered() -> (LineTable, TrustedPeers) {
    let (lines, peers, _) = table();
    lines.starts(params(LINE, "alice"));
    lines.use_server(LINE, SocketAddr::new(ip(1), 5060));
    lines.seen_at(LINE, at("198.51.100.7:5060"));
    (lines, peers)
}

fn ids(lines: Vec<ServedLine>) -> Vec<LineId> {
    let mut ids: Vec<LineId> = lines.into_iter().map(|line| line.id).collect();
    ids.sort();
    ids
}

#[test]
fn a_line_that_stops_leaves_its_contact_user_and_its_servers() {
    let (lines, peers) = registered();
    let contact_user = lines.contact_user(LINE);
    lines.check_way_back(LINE);
    lines.missed(LINE);

    lines.stopped(LINE);
    assert!(lines.served_by(ip(1)).is_empty());
    assert_eq!(lines.public_address(LINE), None);
    assert!(!lines.is_silent(LINE));
    assert!(!peers.is_trusted(ip(1)), "nobody may send it requests");
    assert_eq!(peers.in_use(LINE), None);

    // An old registration must not be left behind, and the BYE of a call that still runs has to
    // answer a challenge.
    assert_eq!(lines.contact_user(LINE), contact_user);
    assert!(peers.servers_beside(ip(1)).contains(&ip(1)));
}

#[test]
fn a_line_that_stops_takes_nothing_from_the_others() {
    let (lines, _) = registered();
    lines.starts(params(OTHER, "bob"));
    lines.use_server(OTHER, SocketAddr::new(ip(1), 5060));
    lines.seen_at(OTHER, at("198.51.100.7:5061"));
    assert_eq!(ids(lines.served_by(ip(1))), [LINE, OTHER]);

    lines.stopped(LINE);
    assert_eq!(ids(lines.served_by(ip(1))), [OTHER]);
    assert_eq!(lines.public_address(OTHER), Some(at("198.51.100.7:5061")));
}

#[test]
fn a_line_that_was_never_there_can_stop() {
    let (lines, _, mut news) = table();
    lines.stopped(LINE);
    lines.forget_public_address(LINE);
    assert_eq!(lines.public_address(LINE), None);
    assert!(news.try_recv().is_err());
}

#[test]
fn every_line_has_a_contact_user_of_its_own_that_stays() {
    let (lines, _, _) = table();
    let first = lines.contact_user(LINE);
    assert_eq!(first.len(), CONTACT_USER_LEN);
    assert_ne!(first, lines.contact_user(OTHER));
    lines.starts(params(LINE, "alice"));
    lines.starts(params(LINE, "carol"));
    assert_eq!(lines.contact_user(LINE), first);
}

#[test]
fn a_line_that_goes_on_with_other_settings_is_known_by_them() {
    let (lines, peers) = registered();
    lines.starts(params(LINE, "carol"));
    let served = lines.served_by(ip(1));
    assert_eq!(served.len(), 1);
    assert_eq!(served[0].params.username, "carol");
    assert_eq!(served[0].contact_user, lines.contact_user(LINE));
    // Its old server may still call until the new one is found.
    assert_eq!(peers.in_use(LINE), None);
}

#[test]
fn only_a_line_in_use_that_trusts_the_address_is_served_by_it() {
    let (lines, _) = registered();
    assert_eq!(ids(lines.served_by(ip(1))), [LINE]);
    assert!(lines.served_by(ip(2)).is_empty(), "a stranger");
    // Trusted late, by a task of the line that has not ended yet.
    lines.stopped(LINE);
    lines.trust(LINE, ip(1));
    assert!(lines.served_by(ip(1)).is_empty());
}

#[test]
fn a_public_address_is_forgotten_for_one_line_or_for_all() {
    let (lines, _) = registered();
    lines.seen_at(OTHER, at("198.51.100.7:5061"));
    lines.seen_at(LINE, at("203.0.113.9:5060"));
    assert_eq!(lines.public_address(LINE), Some(at("203.0.113.9:5060")));
    lines.forget_public_address(LINE);
    assert_eq!(lines.public_address(LINE), None);
    assert!(lines.public_address(OTHER).is_some());

    lines.seen_at(LINE, at("203.0.113.9:5060"));
    lines.forget_public_addresses();
    assert_eq!(lines.public_address(LINE), None);
    assert_eq!(lines.public_address(OTHER), None);
    assert_eq!(ids(lines.served_by(ip(1))), [LINE], "it is still in use");
}

#[tokio::test]
async fn requests_go_to_the_server_in_use_and_before_that_to_the_one_of_the_settings() {
    let (lines, _, _) = table();
    let alice = params(LINE, "alice");
    lines.starts(Arc::clone(&alice));
    let host = |server: rsipstack::transport::SipAddr| server.addr.host.to_string();
    let first = lines.server_in_use(&alice).await.expect("a server");
    assert_eq!(host(first), "192.0.2.1");
    lines.use_server(LINE, SocketAddr::new(ip(9), 5060));
    let backup = lines.server_in_use(&alice).await.expect("a server");
    assert_eq!(host(backup), "192.0.2.9");
    lines.starts(Arc::clone(&alice));
    let again = lines.server_in_use(&alice).await.expect("a server");
    assert_eq!(host(again), "192.0.2.1");
}

#[test]
fn an_address_learned_from_a_message_never_gets_the_digest() {
    let (lines, peers) = registered();
    let digest_goes_to = |ip| !peers.servers_beside(ip).is_empty();
    assert!(digest_goes_to(ip(1)));
    // What messages say: where the server sees us, and who sent a request that names the line.
    lines.seen_at(LINE, at("192.0.2.66:5060"));
    lines.heard_from(ip(66), "alice");
    lines.heard_from(ip(66), &lines.contact_user(LINE));
    lines.heard(LINE);
    assert!(!digest_goes_to(ip(66)));
    assert!(!lines.is_trusted(ip(66)));
}

#[test]
fn a_server_that_we_only_call_through_may_get_the_digest_but_sends_no_requests() {
    let (lines, peers) = registered();
    lines.add_server(LINE, ip(2));
    assert!(peers.servers_beside(ip(1)).contains(&ip(2)));
    assert!(!lines.is_trusted(ip(2)) && !lines.is_trusted_by(LINE, ip(2)));
    assert_eq!(lines.registrar(LINE), Some(SocketAddr::new(ip(1), 5060)));
}

/// The end of a registration comes after its last REGISTER; the line may have settings again by then.
#[test]
fn a_registration_that_ends_does_not_take_the_settings_along() {
    let (lines, peers) = registered();
    lines.distrust(LINE);
    assert!(!peers.is_trusted(ip(1)));
    assert_eq!(lines.registrar(LINE), None);
    lines.use_server(LINE, SocketAddr::new(ip(1), 5060));
    assert_eq!(ids(lines.served_by(ip(1))), [LINE]);
}
