use rsipstack::sip::SipMessage;

use super::subscription_state::State;
use super::*;

fn notify(headers: &str) -> Request {
    let text = format!(
        "NOTIFY sip:a@10.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.2;branch=z9hG4bKx\r\nCall-ID: c\r\nCSeq: 2 NOTIFY\r\n{headers}Content-Length: 0\r\n\r\n"
    );
    match SipMessage::try_from(text.as_bytes()).unwrap() {
        SipMessage::Request(request) => request,
        SipMessage::Response(_) => panic!("a request"),
    }
}

fn request(method: &str, headers: &str, body: &str) -> Request {
    let text = format!(
        "{method} sip:alice@10.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.2;branch=z9hG4bKx\r\nFrom: <sip:b@pbx.test>;tag=b\r\nTo: <sip:a@pbx.test>\r\nCall-ID: c\r\nCSeq: 2 {method}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    match SipMessage::try_from(text.as_bytes()).unwrap() {
        SipMessage::Request(request) => request,
        SipMessage::Response(_) => panic!("a request"),
    }
}

#[test]
fn the_state_of_a_subscription_is_found_in_any_case_and_may_be_missing() {
    let state = |headers: &str| subscription_state(&notify(headers));
    let found = state("subscription-STATE: Terminated;reason=timeout\r\n").unwrap();
    assert_eq!(found.state, State::Terminated);
    assert_eq!(found.reason.as_deref(), Some("timeout"));
    let found = state("Subscription-State: active;expires=60\r\n").unwrap();
    assert_eq!((found.state, found.expires), (State::Active, Some(60)));
    assert_eq!(state(""), None);
    assert_eq!(state("Subscription-State: \r\n"), None);
}

#[test]
fn the_type_of_a_body_keeps_its_case_and_parameters() {
    let list = "Multipart/Related;boundary=\"aBc\"";
    let request = notify(&format!("Content-Type:  {list} \r\n"));
    assert_eq!(content_type(&request).as_deref(), Some(list));
    assert_eq!(content_type(&notify("")), None);
}

#[test]
fn our_tag_comes_first() {
    let both = "From: <sip:b@pbx.test>;tag=theirs\r\nTo: <sip:a@pbx.test>;tag=ours\r\n";
    let named = |ours: Option<&str>, theirs: Option<&str>| {
        (ours.map(String::from), theirs.map(String::from))
    };
    assert_eq!(
        dialog_tags(&notify(both)),
        named(Some("ours"), Some("theirs"))
    );
    let first = "From: <sip:b@pbx.test>;tag=theirs\r\nTo: <sip:a@pbx.test>\r\n";
    assert_eq!(dialog_tags(&notify(first)), named(None, Some("theirs")));
    assert_eq!(dialog_tags(&notify("")), named(None, None));
}

#[test]
fn a_body_is_an_offer_only_when_it_can_be_read_as_one() {
    let sdp_in = |headers: &str| sdp_of(&request("INVITE", headers, "v=0")).to_vec();
    assert_eq!(sdp_in("Content-Type: application/sdp\r\n"), b"v=0");
    assert_eq!(sdp_in("Content-Type: Application/SDP;x=y\r\n"), b"v=0");
    assert_eq!(sdp_in(""), b"v=0", "a body without a type is taken for one");
    assert_eq!(sdp_in("Content-Encoding: identity\r\n"), b"v=0");
    assert_eq!(sdp_in("Content-Type: text/plain\r\n"), b"");
    let packed = "Content-Type: application/sdp\r\nContent-Encoding: gzip\r\n";
    assert_eq!(sdp_in(packed), b"");
}

#[test]
fn only_a_tag_of_ours_makes_it_a_request_of_a_dialog() {
    let inside = |to: &str| {
        let text = format!(
            "BYE sip:a@10.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.2;branch=z9hG4bKx\r\nFrom: <sip:b@pbx.test>;tag=b\r\n{to}Call-ID: c\r\nCSeq: 2 BYE\r\nContent-Length: 0\r\n\r\n"
        );
        match SipMessage::try_from(text.as_bytes()).unwrap() {
            SipMessage::Request(request) => names_dialog(&request),
            SipMessage::Response(_) => panic!("a request"),
        }
    };
    assert!(inside("To: <sip:a@pbx.test>;tag=ours\r\n"));
    assert!(!inside("To: <sip:a@pbx.test>\r\n"));
    assert!(!inside(""), "without a To there is no dialog");
}
