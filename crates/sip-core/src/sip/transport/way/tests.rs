use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;

use super::*;
use crate::config::TlsTrust;
use crate::config::simulated_network::{Kind, SimulatedNetwork};
use crate::sip::transport;

/// Whatever asks for a WebSocket that the line has not opened gets an error, not a connection whose
/// certificate nobody checked, and nothing goes out in the clear.
#[tokio::test]
async fn nobody_but_the_line_opens_a_websocket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let trust = TlsTrust::Pem(Vec::new());
    let peers = transport::Peers::default();
    let transports = transport::start(
        trust,
        None,
        &[],
        Duration::from_secs(1),
        Arc::default(),
        peers.view(),
        NetworkBackend::System,
    )
    .await;
    let transports = transports.expect("transports");
    for kind in [
        rsipstack::sip::Transport::Wss,
        rsipstack::sip::Transport::Ws,
    ] {
        let mut target = SipAddr::from(address);
        target.r#type = Some(kind);
        let layer = &transports.endpoint.transport_layer;
        assert!(layer.lookup(&target, None).await.is_err());
    }
    let knock = tokio::time::timeout(Duration::from_millis(200), listener.accept());
    assert!(knock.await.is_err(), "nobody connected");
    transports.shutdown();
}

#[test]
fn an_address_without_a_way_to_it_comes_last() {
    let [four, other_four, six]: [SocketAddr; 3] =
        ["192.0.2.1:5060", "192.0.2.2:5060", "[2001:db8::1]:5060"]
            .map(|address| address.parse().expect("an address"));
    let all = || vec![six, four, other_four];
    assert_eq!(ranked(all(), |_| true), [four, other_four, six]);
    assert_eq!(
        ranked(all(), |address| address.is_ipv6()),
        [six, four, other_four]
    );
    assert_eq!(ranked(all(), |_| false), [four, other_four, six], "offline");
}

#[test]
fn an_ipv4_server_is_looked_for_behind_the_nat64_of_the_network() {
    let answer = "64:ff9b::192.0.0.170".parse().expect("an address");
    let prefix = Prefix::found_in(answer);
    let four: SocketAddr = "192.0.2.33:5060".parse().expect("an address");
    let translated: SocketAddr = "[64:ff9b::192.0.2.33]:5060".parse().expect("an address");
    assert_eq!(through_nat64(vec![four], prefix), [translated]);
    assert_eq!(through_nat64(vec![four], None), [four]);
}

#[tokio::test]
async fn a_request_inside_a_call_finds_a_server_that_this_network_does_not_lead_to() {
    let translating = Kind::Nat64("64:ff9b::192.0.0.170".parse().expect("an address"));
    let network = SimulatedNetwork::new(Kind::Both);
    let peers = transport::Peers::default();
    let line = crate::LineId::from_u128(1);
    peers.use_server(line, "192.0.2.1:5060".parse().expect("an address"));
    let next = NextHop {
        network: NetworkBackend::Simulated(network.clone()),
        peers: peers.view(),
    };
    let hop = async |uri: &str| {
        let uri = Uri::try_from(uri).expect("a URI");
        let found = next.locate(&uri).await.expect("a hop");
        (found.addr.to_string(), found.r#type)
    };
    let contact = "sip:200@192.0.2.1:5060";
    assert_eq!(hop(contact).await.0, "192.0.2.1:5060", "there is a way");
    let websocket = hop("sip:200@192.0.2.1:443;transport=ws").await;
    assert_eq!(websocket.1, Some(Wire::Wss));

    network.become_a(Kind::Ipv6);
    assert_eq!(
        hop(contact).await.0,
        "192.0.2.1:5060",
        "nothing leads there"
    );
    network.become_a(translating);
    assert_eq!(hop(contact).await.0, "[64:ff9b::c000:201]:5060");
    let secure = hop("sip:200@192.0.2.1;transport=tls").await;
    let without_a_port = ("[64:ff9b::c000:201]".to_owned(), Some(Wire::Tls));
    assert_eq!(secure, without_a_port, "TLS has a port of its own");

    // The line has found the server under its other address.
    peers.use_server(line, "[2001:db8::1]:5060".parse().expect("an address"));
    assert_eq!(hop(contact).await.0, "[2001:db8::1]:5060");
    let other = hop("sip:200@192.0.2.7:5060").await.0;
    assert_eq!(other, "[64:ff9b::c000:207]:5060", "not a server of ours");
}
