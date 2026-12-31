use rsipstack::sip::SipMessage;

use tokio::sync::mpsc::unbounded_channel;

use super::*;
use crate::sip::tests::LINE_ID;
use crate::sip::transport::Peers;

fn at(address: &str) -> HostWithPort {
    HostWithPort::try_from(address).expect("an address")
}

fn table() -> LineTable {
    LineTable::new(
        Peers::default(),
        unbounded_channel().0,
        crate::NetworkBackend::System,
    )
}

fn line() -> SeenAddress {
    SeenAddress::new(LINE_ID, table())
}

fn answer(via: &str) -> Response {
    let text = format!(
        "SIP/2.0 200 OK\r\nVia: SIP/2.0/UDP 10.0.0.2:5060;branch=z9hG4bK1{via}\r\nCSeq: 1 OPTIONS\r\n\r\n"
    );
    match SipMessage::try_from(text.as_str()).expect("a message") {
        SipMessage::Response(response) => response,
        SipMessage::Request(_) => panic!("not an answer"),
    }
}

#[test]
fn an_answer_tells_the_address_only_when_the_server_wrote_it() {
    let seen = seen_in(&answer(";rport=1024;received=203.0.113.9"));
    assert_eq!(seen, Some(at("203.0.113.9:1024")));
    let seen = seen_in(&answer(";received=2001:db8::1;rport=1024"));
    assert_eq!(seen, Some(at("[2001:db8::1]:1024")));
    assert_eq!(seen_in(&answer(";rport")), None);
    assert_eq!(seen_in(&answer(";received=nonsense")), None);
}

#[test]
fn the_line_has_moved_when_a_later_register_shows_another_address() {
    let mut line = line();
    assert!(!line.learn(at("198.51.100.7:5060")), "the first one");
    assert!(!line.learn(at("198.51.100.7:5060")));
    assert!(line.learn(at("198.51.100.7:5061")), "another port counts");
    line.forget();
    assert!(!line.learn(at("203.0.113.9:5060")), "the first one again");
}

#[test]
fn everybody_looks_the_address_up_in_the_table() {
    let table = table();
    let mut line = SeenAddress::new(LINE_ID, table.clone());
    line.learn(at("198.51.100.7:5060"));
    let known = table.public_address(LINE_ID);
    assert_eq!(known, Some(at("198.51.100.7:5060")));
    line.forget();
    assert_eq!(table.public_address(LINE_ID), None);
}

#[test]
fn an_address_that_register_does_not_confirm_is_news_only_once() {
    let mut line = line();
    let (real, shown) = (at("198.51.100.7:5060"), at("203.0.113.9:5060"));
    assert!(!line.is_news(&shown), "nothing to compare it with");
    line.learn(real.clone());
    assert!(!line.is_news(&real));
    assert!(line.is_news(&shown));
    line.claim(shown.clone());
    line.learn(real);
    assert!(!line.is_news(&shown));
}

#[test]
fn a_wrong_contact_is_corrected_once_and_not_for_ever() {
    let mut line = line();
    let (ours, first, second) = (
        at("10.0.0.2:5060"),
        at("198.51.100.7:1"),
        at("198.51.100.7:2"),
    );
    assert!(
        !line.needs_correction(Some(&ours)),
        "the server tells nothing"
    );
    line.learn(first.clone());
    assert!(line.needs_correction(Some(&ours)));
    // This NAT gives every request another port.
    line.learn(second);
    assert!(!line.needs_correction(Some(&first)));
}
