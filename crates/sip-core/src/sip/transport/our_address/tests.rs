use rsipstack::platform::CancellationToken;
use rsipstack::sip::SipMessage;

use super::*;

const MOVED: &str = "sip:alice@203.0.113.9:5060";

fn request(method: &str, branch: &str) -> Request {
    let text = format!(
        "{method} sip:200@127.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.7:5070;branch={branch}\r\n\
         From: <sip:alice@pbx.test>;tag=ours\r\nTo: <sip:200@pbx.test>;tag=theirs\r\n\
         Call-ID: call-1\r\nCSeq: 1 {method}\r\nContact: <sip:alice@192.0.2.7:5070>\r\n\
         Content-Length: 0\r\n\r\n"
    );
    match SipMessage::try_from(text.as_str()).expect("a message") {
        SipMessage::Request(request) => request,
        SipMessage::Response(_) => panic!("a request"),
    }
}

fn ours() -> OurAddress {
    OurAddress::new(
        &TransportLayer::new(CancellationToken::new()),
        NetworkBackend::System,
    )
}

fn udp(address: &str) -> SipAddr {
    let address: SocketAddr = address.parse().expect("an address");
    SipAddr::new(Wire::Udp, address.into())
}

fn via(request: &Request) -> String {
    request.top_via_header().expect("Via").value().to_owned()
}

fn contact(request: &Request) -> String {
    let value = request.contact_header().expect("Contact").value();
    value.to_owned()
}

fn dialog(local_tag: &str) -> DialogId {
    DialogId {
        call_id: String::from("call-1"),
        local_tag: local_tag.to_owned(),
        remote_tag: String::from("theirs"),
    }
}

#[test]
fn a_udp_request_names_our_address_facing_the_server() {
    let sent = ours().correct(request("BYE", "b1"), Some(&udp("127.0.0.1:5060")));
    let via = via(&sent);
    assert!(via.starts_with("SIP/2.0/UDP 127.0.0.1:5070;"), "{via}");
    assert!(via.contains("branch=b1") && via.contains(";rport"), "{via}");
}

/// RFC 3261 sections 9.1 and 17.1.1.3: the server knows the INVITE by its `Via`.
#[test]
fn what_belongs_to_an_invite_repeats_its_via_after_a_move() {
    let ours = ours();
    lock(&ours.senders).insert(
        "b1",
        SentBy {
            transport: Wire::Udp,
            host: HostWithPort::try_from("198.51.100.7:5070").expect("a host"),
        },
    );
    let server = udp("127.0.0.1:5060");
    for method in ["INVITE", "CANCEL", "ACK"] {
        let sent = ours.correct(request(method, "b1"), Some(&server));
        assert!(via(&sent).starts_with("SIP/2.0/UDP 198.51.100.7:5070;"));
    }
    let next = ours.correct(request("BYE", "b2"), Some(&server));
    assert!(via(&next).starts_with("SIP/2.0/UDP 127.0.0.1:5070;"));
}

/// A call whose far end names another TCP address gets there without our help.
#[tokio::test]
async fn a_connection_that_the_library_opened_is_named_too() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("bind");
    let far_end = listener.local_addr().expect("address");
    let layer = TransportLayer::new(CancellationToken::new());
    let to = SipAddr::new(Wire::Tcp, far_end.into());
    let (connection, _) = layer.lookup(&to, None).await.expect("a connection");
    let sent =
        OurAddress::new(&layer, NetworkBackend::System).correct(request("BYE", "b1"), Some(&to));
    let sender = format!("SIP/2.0/TCP {};", connection.get_addr().addr);
    assert!(via(&sent).starts_with(&sender), "{}", via(&sent));
    assert!(via(&sent).contains(";alias"));
}

#[test]
fn a_request_corrected_twice_is_the_same() {
    let (ours, server) = (ours(), udp("127.0.0.1:5060"));
    let once = ours.correct(request("ACK", "b1"), Some(&server));
    let twice = ours.correct(once.clone(), Some(&server));
    assert_eq!(once.to_string(), twice.to_string());
}

#[tokio::test]
async fn without_a_known_way_a_request_stays_as_it_is() {
    let ours = ours();
    let mut over_tls = udp("127.0.0.1:5061");
    over_tls.r#type = Some(Wire::Tls);
    for to in [None, Some(&over_tls)] {
        let sent = ours.correct(request("BYE", "b1"), to);
        assert_eq!(via(&sent), via(&request("BYE", "b1")));
    }
    // It is corrected as soon as there is one.
    let sent = ours.correct(request("BYE", "b1"), Some(&udp("127.0.0.1:5060")));
    assert!(via(&sent).starts_with("SIP/2.0/UDP 127.0.0.1:5070;"));
}

#[test]
fn a_call_that_moved_names_its_new_contact_until_it_is_over() {
    let ours = Arc::new(ours());
    let new = || Uri::try_from(MOVED).expect("a uri");
    let another = ours.move_call(dialog("another"), new());
    let sent = |ours: &OurAddress| contact(&ours.correct(request("BYE", "b1"), None));
    assert!(sent(&ours).contains("192.0.2.7"), "another call has moved");
    let moved = ours.move_call(dialog("ours"), new());
    assert!(sent(&ours).contains(MOVED));
    drop(another);
    assert!(sent(&ours).contains(MOVED));
    drop(moved);
    assert!(sent(&ours).contains("192.0.2.7"));
    assert!(lock(&ours.moved).is_empty());
}

#[test]
fn a_request_in_use_is_remembered_while_the_memory_stays_bounded() {
    let mut senders = Senders::default();
    let sender = SentBy {
        transport: Wire::Udp,
        host: HostWithPort::try_from("198.51.100.7").expect("a host"),
    };
    senders.insert("call", sender.clone());
    senders.insert("quiet", sender.clone());
    for n in 0..GENERATION * 3 {
        senders.insert(&n.to_string(), sender.clone());
        assert!(senders.get("call").is_some(), "after {n}");
        assert!(senders.recent.len() + senders.older.len() <= GENERATION * 2);
    }
    assert!(senders.get("quiet").is_none());
}
