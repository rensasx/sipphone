//! Who may send requests to a line, and where its password may go.

use super::*;

const LINE: LineId = LineId::from_u128(1);
const OTHER: LineId = LineId::from_u128(2);

fn ip(last: u8) -> IpAddr {
    IpAddr::from([192, 0, 2, last])
}

fn all(of: &[u8]) -> HashSet<IpAddr> {
    of.iter().map(|last| ip(*last)).collect()
}

#[test]
fn nobody_is_trusted_before_a_line_has_a_server() {
    let peers = Peers::default();
    assert!(!peers.is_trusted(ip(1)));
    assert!(!peers.is_trusted_by(LINE, ip(1)));
    assert!(peers.servers_beside(ip(1)).is_empty());
    assert_eq!(peers.in_use(LINE), None);
}

/// So a sender over IPv4 is named when it writes to our IPv6 socket. A server reached over IPv4 is
/// spoken to from the other socket and never comes this way.
#[test]
fn an_ipv4_address_written_as_ipv6_is_a_stranger() {
    let peers = Peers::default();
    peers.trust(LINE, ip(1));
    let IpAddr::V4(server) = ip(1) else {
        unreachable!("an IPv4 address")
    };
    assert!(!peers.is_trusted_by(LINE, server.to_ipv6_mapped().into()));
}

#[test]
fn a_server_of_one_line_is_a_stranger_to_the_other() {
    let peers = Peers::default();
    peers.trust(LINE, ip(1));
    peers.trust(OTHER, ip(2));
    assert!(peers.is_trusted_by(LINE, ip(1)) && peers.is_trusted_by(OTHER, ip(2)));
    assert!(!peers.is_trusted_by(LINE, ip(2)) && !peers.is_trusted_by(OTHER, ip(1)));
    assert!(peers.is_trusted(ip(1)) && peers.is_trusted(ip(2)));
    assert!(!peers.is_trusted(ip(3)));
}

#[test]
fn where_a_call_is_sent_gets_the_digest_but_may_not_ask_for_anything() {
    let peers = Peers::default();
    peers.trust(LINE, ip(1));
    peers.add_server(LINE, ip(2));
    assert_eq!(peers.servers_beside(ip(2)), all(&[1, 2]));
    assert!(!peers.is_trusted_by(LINE, ip(2)));
    assert!(!peers.is_trusted(ip(2)));
}

#[test]
fn the_servers_of_every_line_that_uses_an_address_belong_together() {
    let peers = Peers::default();
    peers.trust(LINE, ip(1));
    peers.trust(LINE, ip(2));
    peers.trust(OTHER, ip(2));
    peers.trust(OTHER, ip(3));
    assert_eq!(peers.servers_beside(ip(1)), all(&[1, 2]));
    assert_eq!(peers.servers_beside(ip(2)), all(&[1, 2, 3]));
    assert!(peers.servers_beside(ip(4)).is_empty());
}

#[test]
fn the_server_in_use_may_call_and_is_the_last_one_named() {
    let peers = Peers::default();
    let (first, backup) = (SocketAddr::new(ip(1), 5060), SocketAddr::new(ip(2), 5062));
    peers.use_server(LINE, first);
    peers.use_server(LINE, backup);
    assert_eq!(peers.in_use(LINE), Some(backup));
    assert_eq!(peers.in_use(OTHER), None);
    assert!(peers.is_trusted_by(LINE, ip(1)) && peers.is_trusted_by(LINE, ip(2)));
}

#[test]
fn a_server_is_found_at_the_address_that_its_line_uses_now() {
    let peers = Peers::default();
    let six: IpAddr = "2001:db8::1".parse().expect("an address");
    peers.use_server(LINE, SocketAddr::new(ip(1), 5060));
    assert_eq!(peers.moved_from(ip(1)), None, "it is still there");
    peers.use_server(LINE, SocketAddr::new(six, 5060));
    peers.use_server(OTHER, SocketAddr::new(ip(2), 5060));
    assert_eq!(peers.moved_from(ip(1)), Some(six));
    assert_eq!(peers.moved_from(ip(2)), None);
    assert_eq!(peers.moved_from(ip(3)), None, "nobody knows it");
}

#[test]
fn new_settings_choose_a_server_anew_and_forget_no_trust() {
    let peers = Peers::default();
    peers.use_server(LINE, SocketAddr::new(ip(1), 5060));
    peers.choose_anew(LINE);
    assert_eq!(peers.in_use(LINE), None);
    assert!(peers.is_trusted_by(LINE, ip(1)));
}

/// The BYE of a call that outlives its line has to answer a challenge.
#[test]
fn a_line_that_is_gone_hears_nobody_but_its_servers_still_get_the_digest() {
    let peers = Peers::default();
    peers.use_server(LINE, SocketAddr::new(ip(1), 5060));
    peers.trust(OTHER, ip(2));
    peers.forget(LINE);
    assert!(!peers.is_trusted_by(LINE, ip(1)) && !peers.is_trusted(ip(1)));
    assert_eq!(peers.in_use(LINE), None);
    assert_eq!(peers.servers_beside(ip(1)), all(&[1]));
    assert!(peers.is_trusted_by(OTHER, ip(2)), "the other line stays");
}
