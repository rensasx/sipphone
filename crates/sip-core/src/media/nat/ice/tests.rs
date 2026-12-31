//! Two sides in memory: datagrams are carried over by hand and the clock is moved on by hand.

use std::time::Duration;

use super::*;

const STEP: Duration = Duration::from_millis(50);

fn at(address: &str) -> SocketAddr {
    address.parse().unwrap()
}

struct Side {
    ice: Ice,
    /// Where the socket is, and where the other side sees it.
    local: SocketAddr,
    outside: SocketAddr,
    /// Time only goes forward, also over several runs.
    now: Instant,
}

/// The offerer and the answerer, each with its address on the device and outside.
fn sides(a: (&str, &str), b: (&str, &str)) -> (Side, Side) {
    let (a_local, b_local) = (at(a.0), at(b.0));
    let ours = IceDescription::ours(a_local, None, &[]).unwrap();
    let theirs = IceDescription::ours(b_local, None, &[]).unwrap();
    let side = |ours: &IceDescription, theirs: &IceDescription, local, outside, we_offered| Side {
        ice: Ice::new(&IceTerms {
            ours: ours.clone(),
            theirs: theirs.clone(),
            local,
            we_offered,
        }),
        local,
        outside: at(outside),
        now: Instant::now(),
    };
    (
        side(&ours, &theirs, a_local, a.1, true),
        side(&theirs, &ours, b_local, b.1, false),
    )
}

/// Carries datagrams over for a while. Nothing gets through to an address behind a NAT that is
/// only known on the inside.
fn run(a: &mut Side, b: &mut Side) {
    let mut now = a.now.max(b.now);
    for _ in 0..100 {
        for _ in 0..2 {
            for (data, to) in a.ice.advance(now) {
                if to == b.outside.into() {
                    b.ice.receive(&data, a.outside.into(), now);
                }
            }
            for (data, to) in b.ice.advance(now) {
                if to == a.outside.into() {
                    a.ice.receive(&data, b.outside.into(), now);
                }
            }
        }
        now += STEP;
    }
    (a.now, b.now) = (now, now);
}

#[test]
fn both_sides_find_each_other() {
    let (a, b) = ("192.0.2.1:4000", "198.51.100.2:5000");
    let (mut a, mut b) = sides((a, a), (b, b));
    assert_eq!(a.ice.path(), None, "no audio before a check came through");
    run(&mut a, &mut b);
    assert_eq!(a.ice.path(), Some(b.local.into()));
    assert_eq!(b.ice.path(), Some(a.local.into()));
    assert!(a.ice.is_proven(b.local) && !a.ice.is_proven(at("203.0.113.9:9")));
}

/// Found on a real PBX: it cannot reach us behind NAT, and we waited for it to begin.
#[test]
fn the_first_checks_are_due_at_once_also_after_a_restart() {
    let (a, b) = ("192.0.2.1:4000", "198.51.100.2:5000");
    let (mut a, b) = sides((a, a), (b, b));
    assert!(a.ice.due().is_some_and(|due| due <= Instant::now()));
    assert!(!a.ice.advance(Instant::now()).is_empty());

    a.ice.restart(&IceTerms {
        ours: IceDescription::ours(a.local, None, &[]).unwrap(),
        theirs: IceDescription::ours(b.local, None, &[]).unwrap(),
        local: a.local,
        we_offered: true,
    });
    assert!(a.ice.due().is_some_and(|due| due <= Instant::now()));
}

#[test]
fn a_side_behind_nat_is_found_at_the_address_its_checks_come_from() {
    let server = "198.51.100.2:5000";
    let (mut a, mut b) = sides(("10.0.0.5:4000", "203.0.113.7:61000"), (server, server));
    run(&mut a, &mut b);
    assert_eq!(a.ice.path(), Some(b.local.into()));
    assert_eq!(b.ice.path(), Some(a.outside.into()));
}

#[test]
fn a_stranger_without_the_password_gets_nowhere() {
    let (a, b) = ("192.0.2.1:4000", "198.51.100.2:5000");
    let (mut a, mut b) = sides((a, a), (b, b));
    let (mut stranger, _) = sides(
        ("192.0.2.1:4000", "192.0.2.1:4000"),
        (&b.local.to_string(), "203.0.113.66:1"),
    );
    run(&mut stranger, &mut b);
    assert_eq!(b.ice.path(), None);
    run(&mut a, &mut b);
    assert_eq!(
        b.ice.path(),
        Some(a.local.into()),
        "and the right one still does"
    );
}

#[test]
fn a_restart_keeps_the_old_path_until_there_is_a_new_one() {
    let (old, server) = ("192.0.2.1:4000", "198.51.100.2:5000");
    let (mut a, mut b) = sides((old, old), (server, server));
    run(&mut a, &mut b);

    let (local, theirs) = (at("192.0.2.99:4000"), b.local);
    let ours = IceDescription::ours(local, None, &[]).unwrap();
    let answer = IceDescription::ours(theirs, None, &[]).unwrap();
    let terms = |ours: &IceDescription, theirs: &IceDescription, local, we_offered| IceTerms {
        ours: ours.clone(),
        theirs: theirs.clone(),
        local,
        we_offered,
    };
    a.ice.restart(&terms(&ours, &answer, local, true));
    b.ice.restart(&terms(&answer, &ours, theirs, false));
    assert_eq!(b.ice.path(), Some(at(old).into()));
    (a.local, a.outside) = (local, local);
    run(&mut a, &mut b);
    assert_eq!(b.ice.path(), Some(local.into()));
    assert_eq!(a.ice.path(), Some(theirs.into()));
}

#[test]
fn a_public_address_is_a_candidate_of_its_own_and_the_password_stays_out_of_logs() {
    let public = at("203.0.113.7:61000");
    let ours = IceDescription::ours(at("10.0.0.5:4000"), Some(public), &[]).unwrap();
    let lines = ours.attributes();
    assert!(lines.contains("10.0.0.5 4000 typ host"), "{lines}");
    assert!(lines.contains("203.0.113.7 61000 typ srflx"), "{lines}");
    assert!(ours.password.len() >= 22, "RFC 8445 asks for 128 bits");
    assert!(!format!("{ours:?}").contains(&ours.password));
}

#[test]
fn the_side_that_chooses_names_both_addresses_in_a_later_offer() {
    let server = "198.51.100.2:5000";
    let (a_local, b_local) = (at("10.0.0.5:4000"), at(server));
    let ours = IceDescription::ours(a_local, None, &[]).unwrap();
    let theirs = IceDescription::ours(b_local, None, &[]).unwrap();
    let side = |ours: &IceDescription, theirs: &IceDescription, local, outside, we_offered| Side {
        ice: Ice::new(&IceTerms {
            ours: ours.clone(),
            theirs: theirs.clone(),
            local,
            we_offered,
        }),
        local,
        outside: at(outside),
        now: Instant::now(),
    };
    let mut a = side(&ours, &theirs, a_local, "203.0.113.7:61000", true);
    let mut b = side(&theirs, &ours, b_local, server, false);
    assert!(ours.settled(a.ice.selected().as_ref(), None).is_none());
    run(&mut a, &mut b);

    let (offer, address) = ours.settled(a.ice.selected().as_ref(), None).unwrap();
    assert_eq!(address, a.outside, "as the far end sees us");
    assert_eq!((offer.candidates.len(), offer.chosen), (1, Some(b.local)));
    assert!(offer.is_same_session(&ours), "no new checks");
    let lines = offer.attributes();
    assert!(lines.contains("203.0.113.7 61000 typ prflx"), "{lines}");
    assert!(
        lines.contains("a=remote-candidates:1 198.51.100.2 5000\r\n"),
        "{lines}"
    );

    let selected = b.ice.selected();
    let (answer, address) = theirs.settled(selected.as_ref(), Some(&offer)).unwrap();
    assert_eq!((address, answer.chosen), (b.local, None));
    let (answer, _) = theirs.settled(None, Some(&offer)).unwrap();
    assert_eq!(
        answer.candidates.len(),
        1,
        "named before our checks are done"
    );
    let (offer, _) = theirs.settled(selected.as_ref(), None).unwrap();
    assert_eq!(offer.chosen, None, "only the side that chooses says it");
}

#[test]
fn the_newer_kind_of_ice_is_announced() {
    let ours = IceDescription::ours(at("10.0.0.5:4000"), None, &[]).unwrap();
    assert!(ours.attributes().starts_with("a=ice-options:ice2\r\n"));
}

/// We have IPv6 only, the far end IPv4 only, and the NAT64 between us shows each of us to the other in
/// its own kind of address. Our outside address is known whole (STUN), without the true port (the SIP
/// server), or not at all.
#[test]
fn a_side_with_ipv6_only_finds_one_with_ipv4_only() {
    let (local, outside) = (at("[2001:db8::5]:4000"), at("203.0.113.7:61000"));
    let (server, translated) = (at("198.51.100.2:5000"), at("[64:ff9b::198.51.100.2]:5000"));
    for (told, we_offered) in [
        (Some(outside), true),
        (Some(at("203.0.113.7:4000")), true),
        (Some(at("203.0.113.7:4000")), false),
        (None, true),
    ] {
        let ours = IceDescription::ours(local, told, &[]).expect("our description");
        let theirs = IceDescription::ours(server, None, &[]).expect("their description");
        let mut reached = theirs.clone();
        reached.move_to(|_| translated.ip());
        let mut us = Ice::new(&IceTerms {
            ours: ours.clone(),
            theirs: reached,
            local,
            we_offered,
        });
        let mut them = Ice::new(&IceTerms {
            ours: theirs,
            theirs: ours,
            local: server,
            we_offered: !we_offered,
        });
        let mut now = Instant::now();
        for _ in 0..200 {
            for (data, to) in us.advance(now) {
                if to == translated.into() {
                    them.receive(&data, outside.into(), now);
                }
            }
            for (data, to) in them.advance(now) {
                if to == outside.into() {
                    us.receive(&data, translated.into(), now);
                }
            }
            now += STEP;
        }
        assert_eq!(us.path(), Some(translated.into()), "{told:?}");
        assert_eq!(them.path(), Some(outside.into()), "{told:?}");
        let selected = us.selected().expect("a pair");
        assert_eq!(selected.ours.addr(), outside, "a later offer names it");
    }
}

/// We have IPv6 only and the direct way is blocked. The far end is known by its own IPv4 address and by
/// the one that the NAT64 makes of it; the TURN server, which has IPv4, reaches the first.
#[test]
fn a_relay_reaches_the_address_that_the_nat64_has_translated() {
    let (local, relayed) = (at("[2001:db8::5]:4000"), at("192.0.2.200:50000"));
    let far = at("198.51.100.2:5000");
    let ours = IceDescription::ours(local, None, &[relayed]).expect("our description");
    let lines = ours.attributes();
    assert!(lines.contains("192.0.2.200 50000 typ relay"), "{lines}");
    let theirs = IceDescription::ours(far, None, &[]).expect("their description");
    let mut reached = theirs.clone();
    reached.move_to(|_| at("[64:ff9b::198.51.100.2]:5000").ip());
    let mut us = Ice::new(&IceTerms {
        ours: ours.clone(),
        theirs: reached,
        local,
        we_offered: true,
    });
    let mut them = Ice::new(&IceTerms {
        ours: theirs,
        theirs: ours,
        local: far,
        we_offered: false,
    });
    let mut now = Instant::now();
    for _ in 0..200 {
        for (data, to) in us.advance(now) {
            assert!(to.relayed || to.far.is_ipv6(), "our socket has no IPv4");
            if to == Route::relayed(far) {
                them.receive(&data, relayed.into(), now);
            }
        }
        for (data, to) in them.advance(now) {
            if to == relayed.into() {
                us.receive(&data, Route::relayed(far), now);
            }
        }
        now += STEP;
    }
    assert_eq!(us.path(), Some(Route::relayed(far)));
    assert_eq!(them.path(), Some(relayed.into()));
    assert_eq!(us.selected().expect("a pair").ours.addr(), relayed);
}
