//! What a server may answer, and what we make of it.

use super::*;

/// RFC 8656 section 7.4: what each refusal means for whoever wanted the address.
#[test]
fn every_refusal_of_an_address_has_its_consequence() {
    let refused = |number| End::Refused(format!("it answers {number}"));
    for (number, expected) in [
        ([4, 0], refused(400)),
        ([4, 3], refused(403)),
        ([4, 37], End::InUse),
        ([4, 40], refused(440)),
        ([4, 42], refused(442)),
        ([4, 86], End::Full),
        ([5, 8], End::Full),
        ([6, 0], refused(600)),
    ] {
        let mut pair = Pair::new(account());
        pair.server.refusals.push_back(number);
        pair.talk();
        assert_eq!(pair.relay.end(), Some(&expected), "{number:?}");
        assert_eq!(pair.relay.due(), None);
    }
}

#[test]
fn a_server_in_trouble_is_asked_again_but_not_for_ever() {
    for (times, helps) in [(4, true), (5, false)] {
        let mut pair = Pair::new(account());
        pair.server.refusals.extend(vec![[5, 0]; times]);
        pair.talk();
        assert!(pair.relay.end().is_none(), "it waits before it asks again");
        pair.pass(Duration::from_secs(60), |_| {});
        assert_eq!(pair.relay.addresses().is_empty(), !helps);
        assert_eq!(pair.relay.end().is_some(), !helps);
    }
}

#[test]
fn what_the_server_forgets_is_lost_whatever_we_ask_for() {
    // It has forgotten us, or the two sides disagree about the channels.
    for number in [[4, 37], [4, 0]] {
        let mut pair = Pair::open();
        pair.server.refusals.push_back(number);
        pair.send(b"one");
        assert!(matches!(pair.relay.end(), Some(End::Lost(_))), "{number:?}");
        assert!(pair.at_far.is_empty());
    }
    let mut pair = Pair::open();
    pair.server.refusals.push_back([4, 0]);
    pair.send(b"one");
    assert!(!pair.server.is_allocated(pair.now), "given back at once");
}

#[test]
fn a_server_that_sends_us_on_names_the_other_one() {
    let other = at("192.0.2.77:3479");
    let mut pair = Pair::new(account());
    pair.server.alternate = Some((other, Some("turn2.example")));
    pair.talk();
    let expected = End::Redirected {
        server: other,
        domain: Some("turn2.example".to_owned()),
    };
    assert_eq!(pair.relay.end(), Some(&expected));
}

#[test]
fn a_server_of_the_newest_rfc_gets_the_hashes_it_wants() {
    let mut pair = Pair::new(account());
    pair.server.is_modern = true;
    pair.talk();
    assert_eq!(pair.relay.addresses(), [lent()]);
    pair.send(b"one");
    pair.server.change_nonce();
    pair.pass(Duration::from_secs(700), |pair| pair.send(b"more"));
    assert!(pair.relay.end().is_none());
    assert!(pair.server.count(fake::REFRESH) > 0);
}

/// RFC 8489 section 9.2.1: somebody on the way wants us to use the weaker hash.
#[test]
fn a_choice_of_hashes_that_was_taken_out_is_noticed() {
    let mut pair = Pair::new(account());
    pair.server.is_modern = true;
    let request = pair.relay.advance(pair.now).unwrap().remove(0);
    let id: Id = request[8..20].try_into().unwrap();
    let mut challenge = message(ALLOCATE | REFUSAL, id);
    push_attribute(&mut challenge, ERROR_CODE, &[0, 0, 4, 1]);
    push_attribute(&mut challenge, REALM, b"relay.example");
    push_attribute(&mut challenge, NONCE, b"obMatJos2gAAA1");
    pair.relay.receive(&challenge, pair.now).unwrap();
    assert!(matches!(pair.relay.end(), Some(End::Refused(_))));
}

#[test]
fn both_kinds_of_ip_are_lent_and_used() {
    let lent_ipv6 = at("[2001:db8::9]:50000");
    let far_ipv6 = at("[2001:db8::2]:5000");
    let mut pair = Pair::new(account());
    pair.server.relayed_ipv6 = Some(lent_ipv6);
    pair.talk();
    assert_eq!(pair.relay.addresses(), [lent(), lent_ipv6]);
    pair.relay.send(b"six", far_ipv6, pair.now).unwrap();
    pair.send(b"four");
    assert_eq!(pair.at_far.len(), 2);
    assert!(pair.hear(b"x", far_ipv6).is_some());

    // Without one, an IPv6 address of the far end is out of reach, and the server is not bothered.
    let mut pair = Pair::open();
    assert_eq!(pair.relay.no_ipv6(), Some(440));
    pair.relay.send(b"six", far_ipv6, pair.now).unwrap();
    pair.talk();
    assert_eq!(pair.server.count(fake::CHANNEL_BIND), 0);
}

#[test]
fn an_answer_that_wants_more_of_us_than_we_know_is_a_failure() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let request = relay.advance(now).unwrap().remove(0);
    let id: Id = request[8..20].try_into().unwrap();
    let mut answer = message(ALLOCATE | SUCCESS, id);
    push_address(&mut answer, XOR_RELAYED_ADDRESS, id, lent());
    push_attribute(&mut answer, 0x7777, b"");
    relay.receive(&answer, now).unwrap();
    assert!(why(&relay).contains("0x7777"));
}

/// A 400 that nobody has signed may be anybody's (RFC 8489 section 9.2.5).
#[test]
fn a_bad_request_without_a_signature_is_not_believed() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let request = relay.advance(now).unwrap().remove(0);
    let mut refusal = message(ALLOCATE | REFUSAL, request[8..20].try_into().unwrap());
    push_attribute(&mut refusal, ERROR_CODE, &[0, 0, 4, 0]);
    relay.receive(&refusal, now).unwrap();
    assert!(relay.end().is_none() && !relay.has_heard());
}

/// RFC 8489 sections 6.2.2 and 9.2.5.
#[test]
fn over_a_connection_nothing_is_repeated_and_a_wrong_signature_is_final() {
    let now = Instant::now();
    let start = || Relay::new(account(), true, true, now).unwrap();
    let mut relay = start();
    assert_eq!(relay.advance(now).unwrap().len(), 1);
    assert_eq!(relay.due(), Some(now + Duration::from_millis(39_500)));
    relay.advance(now + Duration::from_secs(40)).unwrap();
    assert_eq!(relay.end(), Some(&End::Silent));

    let mut relay = start();
    let mut server = FakeTurn::new(lent());
    let request = relay.advance(now).unwrap().remove(0);
    let Some(Out::Client(challenge)) = server.client_sent(&request, ours(), now) else {
        panic!("no answer");
    };
    relay.receive(&challenge, now).unwrap();
    let request = relay.advance(now).unwrap().remove(0);
    let mut forged = message(ALLOCATE | SUCCESS, request[8..20].try_into().unwrap());
    sign(&mut forged, b"another key", Proof::Sha1).unwrap();
    relay.receive(&forged, now).unwrap();
    assert!(why(&relay).contains("not signed"));
}

/// The call no longer waits, but the server may have lent the address a moment ago.
#[test]
fn an_address_that_came_too_late_is_given_back() {
    let mut pair = Pair::new(account());
    assert!(pair.relay.release().is_none(), "it does not know us yet");
    for _ in 0..2 {
        for data in pair.relay.advance(pair.now).unwrap() {
            if let Some(Out::Client(answer)) = pair.server.client_sent(&data, ours(), pair.now)
                && !pair.server.is_allocated(pair.now)
            {
                pair.relay.receive(&answer, pair.now).unwrap();
            }
        }
    }
    assert!(pair.server.is_allocated(pair.now));
    let goodbye = pair.relay.release().expect("a goodbye");
    pair.server.client_sent(&goodbye, ours(), pair.now);
    assert!(!pair.server.is_allocated(pair.now));
}

/// RFC 8489 section 9.2.5: the same in an answer that asks for no password at all; a true one may
/// still come.
#[test]
fn an_answer_without_the_promised_hashes_is_passed_over() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let request = relay.advance(now).unwrap().remove(0);
    let id: Id = request[8..20].try_into().unwrap();
    let mut answer = message(ALLOCATE | SUCCESS, id);
    push_address(&mut answer, XOR_RELAYED_ADDRESS, id, lent());
    let mut changed = answer.clone();
    push_attribute(&mut changed, NONCE, b"obMatJos2gAAA1");
    relay.receive(&changed, now).unwrap();
    assert!(relay.addresses().is_empty() && relay.end().is_none());
    relay.receive(&answer, now).unwrap();
    assert_eq!(relay.addresses(), [lent()]);
}

/// RFC 8656 section 7.3: an address that we cannot use is given back.
#[test]
fn an_address_of_no_known_kind_is_given_back() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let request = relay.advance(now).unwrap().remove(0);
    let answer = message(ALLOCATE | SUCCESS, request[8..20].try_into().unwrap());
    relay.receive(&answer, now).unwrap();
    assert!(matches!(relay.end(), Some(End::Refused(_))));
    let goodbye = relay.advance(now).unwrap().remove(0);
    let goodbye = Message::read(&goodbye).expect("a request");
    assert_eq!(goodbye.kind, fake::REFRESH);
    assert_eq!(goodbye.attribute(LIFETIME), Some(&[0; 4][..]));
}
