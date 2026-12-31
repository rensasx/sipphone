use rsipstack::sip::SipMessage;

use super::*;
use crate::LineId;
use crate::sip::transport::Peers;

const LINE: LineId = LineId::from_u128(1);
const PBX: &str = "192.0.2.1";
const PBX_TOO: &str = "192.0.2.2";
const STRANGER: &str = "198.51.100.9";
const DIGEST: &str = "Digest username=\"alice\", realm=\"REALM\", nonce=\"n\", uri=\"sip:x\", response=\"r\", algorithm=MD5";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn request(method: &str, uri: &str, extra: &str) -> Request {
    let text = format!(
        "{method} {uri} SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.1;branch=z9hG4bKx\r\nFrom: <sip:alice@pbx.test>;tag=a\r\nCall-ID: c\r\nCSeq: 2 {method}\r\n{extra}Content-Length: 0\r\n\r\n"
    );
    match SipMessage::try_from(text.as_bytes()).unwrap() {
        SipMessage::Request(request) => request,
        SipMessage::Response(_) => panic!("a request"),
    }
}

fn digest(realm: &str) -> String {
    format!(
        "Proxy-Authorization: {}\r\n",
        DIGEST.replace("REALM", realm)
    )
}

/// A guard that has seen the line register at `PBX`; the name of the PBX has two addresses.
fn guard() -> DigestGuard {
    guard_and_peers().0
}

fn guard_and_peers() -> (DigestGuard, Peers) {
    let peers = Peers::default();
    peers.trust(LINE, ip(PBX));
    peers.trust(LINE, ip(PBX_TOO));
    let guard = DigestGuard::new(peers.view());
    let extra = format!("To: <sip:alice@pbx.test>\r\n{}", digest("pbx.test"));
    let register = request("REGISTER", "sip:pbx.test:5060", &extra);
    let sent = guard.check(register, Some(ip(PBX)));
    assert!(sent.headers.iter().any(is_digest), "to the own server");
    (guard, peers)
}

fn keeps(guard: &DigestGuard, request: Request, to: &str) -> bool {
    let sent = guard.check(request, Some(ip(to)));
    sent.headers.iter().any(is_digest)
}

fn in_call(method: &str, uri: &str, realm: &str, extra: &str) -> Request {
    let extra = format!("To: <sip:bob@x>;tag=b\r\n{extra}{}", digest(realm));
    request(method, uri, &extra)
}

#[test]
fn a_new_call_answers_only_the_realm_of_the_registration() {
    let guard = guard();
    let invite = |realm| {
        let extra = format!("To: <sip:200@pbx.test>\r\n{}", digest(realm));
        request("INVITE", "sip:200@pbx.test", &extra)
    };
    assert!(keeps(&guard, invite("pbx.test"), PBX));
    assert!(keeps(&guard, invite("pbx.test"), PBX_TOO));
    assert!(!keeps(&guard, invite("attacker"), PBX));
    assert!(!keeps(&guard, invite("pbx.test\\\", x=\\\""), PBX));
}

#[test]
fn a_request_inside_a_call_answers_only_the_server_itself() {
    let guard = guard();
    for (uri, extra, allowed) in [
        ("sip:asterisk@192.0.2.1:5060", "", true),
        ("sip:asterisk@192.0.2.2:5060", "", true),
        ("sip:asterisk@PBX.test", "", true),
        (
            "sip:asterisk@192.0.2.1",
            "Route: <sip:192.0.2.2;lr>\r\n",
            true,
        ),
        // The caller knows our realm but is not the server.
        ("sip:evil@198.51.100.9", "", false),
        ("sip:evil@evil.test", "", false),
        (
            "sip:evil@198.51.100.9",
            "Route: <sip:192.0.2.1;lr>\r\n",
            false,
        ),
        (
            "sip:asterisk@192.0.2.1",
            "Route: <sip:198.51.100.9;lr>\r\n",
            false,
        ),
        (
            "sip:asterisk@192.0.2.1",
            "Route: <sip:192.0.2.1;lr>, <sip:198.51.100.9;lr>\r\n",
            false,
        ),
        ("sip:asterisk@192.0.2.1;maddr=198.51.100.9", "", false),
    ] {
        for method in ["BYE", "INVITE", "REFER"] {
            let request = in_call(method, uri, "pbx.test", extra);
            assert_eq!(
                keeps(&guard, request, PBX),
                allowed,
                "{method} {uri} {extra}"
            );
        }
    }
    assert!(!keeps(
        &guard,
        in_call("BYE", "sip:a@192.0.2.1", "attacker", ""),
        PBX
    ));
}

#[test]
fn a_subscription_may_be_refreshed_at_another_host_of_the_server() {
    let guard = guard();
    let refresh = in_call("SUBSCRIBE", "sip:presence@10.1.1.1", "pbx.test", "");
    assert!(keeps(&guard, refresh, PBX));
    let refresh = in_call("SUBSCRIBE", "sip:presence@10.1.1.1", "attacker", "");
    assert!(!keeps(&guard, refresh, PBX));
}

#[test]
fn a_server_that_did_not_ask_at_the_registration_may_ask_at_a_call() {
    let peers = Peers::default();
    peers.trust(LINE, ip(PBX));
    let guard = DigestGuard::new(peers.view());
    let extra = format!("To: <sip:200@pbx.test>\r\n{}", digest("later.test"));
    let invite = request("INVITE", "sip:200@pbx.test", &extra);
    assert!(keeps(&guard, invite, PBX));
    // Without a known destination nothing can be said for the request.
    let extra = format!("To: <sip:200@pbx.test>\r\n{}", digest("later.test"));
    let sent = guard.check(request("INVITE", "sip:200@pbx.test", &extra), None);
    assert!(!sent.headers.iter().any(is_digest));
}

#[test]
fn a_stranger_gets_no_digest_for_any_request() {
    let guard = guard();
    let new_call = |method: &str, realm: &str| {
        let extra = format!("To: <sip:200@pbx.test>\r\n{}", digest(realm));
        request(method, "sip:200@pbx.test", &extra)
    };
    for realm in ["pbx.test", "attacker"] {
        for method in ["BYE", "INVITE", "REFER", "SUBSCRIBE"] {
            let at_stranger = in_call(method, "sip:evil@198.51.100.9", realm, "");
            assert!(!keeps(&guard, at_stranger, STRANGER), "{method} {realm}");
        }
        for method in ["INVITE", "SUBSCRIBE", "MESSAGE"] {
            let sent = new_call(method, realm);
            assert!(!keeps(&guard, sent, STRANGER), "new {method} {realm}");
        }
    }
}

#[test]
fn a_new_address_of_the_server_inherits_what_it_has_asked_for() {
    let (guard, peers) = guard_and_peers();
    let invite = |realm| {
        let extra = format!("To: <sip:200@pbx.test>\r\n{}", digest(realm));
        request("INVITE", "sip:200@pbx.test", &extra)
    };
    assert!(!keeps(&guard, invite("pbx.test"), "192.0.2.3"));
    peers.add_server(LINE, ip("192.0.2.3"));
    assert!(keeps(&guard, invite("pbx.test"), "192.0.2.3"));
    assert!(!keeps(&guard, invite("attacker"), "192.0.2.3"));
}

#[test]
fn a_call_of_a_removed_line_can_still_be_hung_up() {
    let (guard, peers) = guard_and_peers();
    peers.forget(LINE);
    let bye = in_call("BYE", "sip:asterisk@192.0.2.1", "pbx.test", "");
    assert!(keeps(&guard, bye, PBX));
    assert!(!peers.is_trusted(ip(PBX)));
}
