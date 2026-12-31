use super::*;
use crate::config::simulated_network::{Kind, SimulatedNetwork, TRANSLATED_BY_OS};

const WIFI: Ways = over_ipv4(Ipv4Addr::new(192, 168, 1, 5));
const MOBILE: Ways = over_ipv4(Ipv4Addr::new(10, 40, 0, 9));
const OFFLINE: Ways = Ways {
    to_server: None,
    beside: None,
};
const HERE: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));

const fn over_ipv4(address: Ipv4Addr) -> Ways {
    Ways {
        to_server: Some(IpAddr::V4(address)),
        beside: None,
    }
}

/// Our address in a network that leads to no IPv4 server.
const fn over_ipv6(last: u16) -> Ways {
    Ways {
        to_server: None,
        beside: Some(IpAddr::V6(Ipv6Addr::new(
            0x2001, 0xdb8, 0, 0, 0, 0, 0, last,
        ))),
    }
}

fn path_with(ways: Ways) -> Path {
    Path {
        ways,
        ..Path::default()
    }
}

#[test]
fn only_another_address_or_a_network_that_is_back_counts_as_a_change() {
    let mut path = path_with(WIFI);
    assert!(!path.moved_to(WIFI), "nothing changed");
    assert!(path.moved_to(MOBILE), "Wi-Fi to 5G");
    assert!(!path.moved_to(OFFLINE), "nothing to do without a network");
    assert!(!path.moved_to(OFFLINE));
    assert!(path.moved_to(MOBILE), "the network is back");
    assert!(!path.moved_to(MOBILE));
}

#[test]
fn a_network_with_the_other_ip_version_only_is_a_change_once() {
    let mut path = path_with(WIFI);
    assert!(path.moved_to(over_ipv6(1)), "Wi-Fi to a mobile network");
    assert!(
        !path.moved_to(over_ipv6(1)),
        "the server was not found there"
    );
    assert!(path.moved_to(over_ipv6(2)), "another network");
    assert!(!path.moved_to(OFFLINE));
    assert!(path.moved_to(over_ipv6(2)), "it is back");
    assert!(path.moved_to(WIFI), "and Wi-Fi again");
}

#[test]
fn the_other_ip_version_does_not_matter_while_there_is_a_way_to_the_server() {
    let both = Ways {
        beside: over_ipv6(1).beside,
        ..WIFI
    };
    let mut path = path_with(WIFI);
    assert!(!path.moved_to(both));
    assert!(!path.moved_to(WIFI));
}

#[test]
fn a_device_that_slept_has_to_register_again_from_the_same_address_too() {
    let on_time = CHECK_INTERVAL;
    let after_sleep = CHECK_INTERVAL + SLEEP_GAP;
    let mut path = path_with(WIFI);
    assert!(!path.is_due(WIFI, on_time), "nothing happened");
    assert!(path.is_due(WIFI, after_sleep), "slept, same address");
    assert!(path.is_due(MOBILE, after_sleep), "slept, another address");
    assert!(!path.is_due(OFFLINE, after_sleep), "awake, no network yet");
    assert!(path.is_due(MOBILE, on_time), "and now it is back");
    let mut path = path_with(over_ipv6(1));
    assert!(path.is_due(over_ipv6(1), after_sleep), "slept, still lost");
}

#[test]
fn a_lost_line_finds_its_new_address_on_the_way_to_the_same_server() {
    let server = SocketAddr::from((Ipv4Addr::LOCALHOST, 5060));
    let mut path = Path {
        server: Some(server),
        ..path_with(WIFI)
    };
    path.follow(server);
    assert_eq!(path.ways, WIFI, "a change is left for `changed` to report");
    path.look_again();
    assert_eq!(path.ways.to_server, HERE);
}

#[tokio::test]
async fn a_line_that_started_on_another_address_notices_it() {
    let mut path = Path {
        server: Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 5060))),
        ..path_with(WIFI)
    };
    path.changed().await;
    assert_eq!(path.ways.to_server, HERE);
    let quiet = tokio::time::timeout(CHECK_INTERVAL * 3 / 2, path.changed()).await;
    assert!(quiet.is_err(), "a steady network is not reported");
}

#[test]
fn a_look_finds_the_way_out_of_each_network() {
    let network = SimulatedNetwork::new(Kind::Ipv4);
    let mut path = Path::new(NetworkBackend::Simulated(network.clone()));
    let six = Some(IpAddr::V6(Ipv6Addr::LOCALHOST));
    let expected = [
        (Kind::Ipv4, HERE, None),
        (Kind::Both, HERE, six),
        (TRANSLATED_BY_OS, None, six),
        (Kind::Ipv6, None, six),
        (Kind::Nothing, None, None),
    ];
    for server in ["192.0.2.1:5060", "[2001:db8::1]:5060"] {
        let server: SocketAddr = server.parse().expect("an address");
        path.follow(server);
        for (kind, four, six) in expected {
            network.become_a(kind);
            path.look_again();
            let (to_server, beside) = if server.is_ipv4() {
                (four, six)
            } else {
                (six, four)
            };
            assert_eq!(path.ways, Ways { to_server, beside }, "{kind:?} {server}");
        }
    }
}
