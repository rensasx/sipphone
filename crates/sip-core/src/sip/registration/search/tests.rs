use std::sync::Arc;

use hickory_resolver::proto::rr::RData;
use hickory_resolver::proto::rr::rdata::{NAPTR, SRV};

use super::*;
use crate::config::simulated_network::{Kind, SimulatedNetwork};
use crate::{LineId, SipLine};

const DOMAIN: &str = "example.com";

fn server(host: &str, port: Option<u16>) -> ServerName {
    ServerName {
        host: host.to_owned(),
        port,
    }
}

fn srv(priority: u16, port: u16, host: &str) -> RData {
    RData::SRV(SRV::new(priority, 1, port, host.parse().expect("name")))
}

fn naptr(order: u16, service: &str, name: &str) -> RData {
    let bytes = |text: &str| text.as_bytes().into();
    let name = name.parse().expect("name");
    RData::NAPTR(NAPTR::new(
        order,
        50,
        bytes("s"),
        bytes(service),
        bytes(""),
        name,
    ))
}

/// The places as `TLS host:port`.
async fn found(
    records: &[(&str, RData)],
    server: &ServerName,
    chosen: Transport,
) -> (Vec<String>, bool) {
    let network = SimulatedNetwork::new(Kind::Ipv4);
    for (name, data) in records {
        network.announce(name, data.clone());
    }
    let network = NetworkBackend::Simulated(network);
    let places = Places::find(&network, server, chosen).await;
    assert!(places.all.iter().all(|place| place.name == server.host));
    let shown = |place: &Place| format!("{} {}", place.transport.label(), place.address());
    (places.all.iter().map(shown).collect(), places.are_told)
}

async fn places(records: &[(&str, RData)], chosen: Transport) -> Vec<String> {
    found(records, &server(DOMAIN, None), chosen).await.0
}

#[tokio::test]
async fn naptr_records_say_which_transport_the_server_prefers() {
    let records = [
        (DOMAIN, naptr(100, "SIP+D2U", "_sip._udp.example.com.")),
        (DOMAIN, naptr(50, "sips+d2t", "_sips._tcp.example.net.")),
        (DOMAIN, naptr(40, "SIP+D2S", "_sip._sctp.example.com.")),
        (DOMAIN, naptr(30, "SIPS+D2W", "_sips._ws.example.com.")),
        (
            "_sips._tcp.example.net",
            srv(20, 5061, "second.example.net."),
        ),
        (
            "_sips._tcp.example.net",
            srv(10, 5071, "first.example.net."),
        ),
        ("_sip._udp.example.com", srv(1, 5060, "udp.example.com.")),
        ("_sip._tcp.example.com", srv(1, 5060, "tcp.example.com.")),
    ];
    let wanted = [
        "TLS first.example.net:5071",
        "TLS second.example.net:5061",
        "UDP udp.example.com:5060",
    ];
    assert_eq!(places(&records, Transport::Auto).await, wanted);
    // Who has chosen a transport gets that one (section 4.2).
    let tcp = places(&records, Transport::Tcp).await;
    assert_eq!(tcp, ["TCP tcp.example.com:5060"]);
}

#[tokio::test]
async fn without_naptr_records_every_transport_is_asked_for() {
    let mut records = vec![
        ("_sip._udp.example.com", srv(1, 5060, "a.example.com.")),
        ("_sip._tcp.example.com", srv(1, 5062, "a.example.com.")),
        ("_sips._tcp.example.com", srv(1, 5061, "b.example.com.")),
    ];
    let wanted = [
        "TLS b.example.com:5061",
        "TCP a.example.com:5062",
        "UDP a.example.com:5060",
    ];
    assert_eq!(places(&records, Transport::Auto).await, wanted);
    // NAPTR records that lead nowhere count as none.
    records.push((DOMAIN, naptr(1, "SIP+D2T", "_sip._tcp.gone.example.")));
    assert_eq!(places(&records, Transport::Auto).await, wanted);
    let udp = places(&records, Transport::Udp).await;
    assert_eq!(udp, ["UDP a.example.com:5060"]);
}

#[tokio::test]
async fn without_a_word_from_the_dns_the_usual_ports_are_tried() {
    let usual = [
        "TLS example.com:5061",
        "UDP example.com:5060",
        "TCP example.com:5060",
    ];
    assert_eq!(places(&[], Transport::Auto).await, usual);
    assert_eq!(places(&[], Transport::Tls).await, usual[..1]);
    let wss = places(&[], Transport::Wss).await;
    assert_eq!(wss, ["WSS example.com:443"]);
    // A single root as the host: this one is decidedly not there.
    let no_tls = [("_sips._tcp.example.com", srv(0, 0, "."))];
    assert_eq!(places(&no_tls, Transport::Auto).await, usual[1..]);
}

#[tokio::test]
async fn a_port_or_an_address_leaves_nothing_to_ask_the_dns() {
    let records = [("_sip._udp.example.com", srv(1, 5080, "a.example.com."))];
    let find = async |host: &str, port| {
        let (places, are_told) = found(&records, &server(host, port), Transport::Auto).await;
        assert!(!are_told);
        places
    };
    let at_5080 = [
        "UDP example.com:5080",
        "TCP example.com:5080",
        "TLS example.com:5080",
    ];
    assert_eq!(find(DOMAIN, Some(5080)).await, at_5080);
    assert_eq!(find(DOMAIN, Some(5061)).await[0], "TLS example.com:5061");
    assert_eq!(find("192.0.2.5", None).await[1], "UDP 192.0.2.5:5060");
    assert_eq!(
        find("[2001:db8::5]", None).await[1],
        "UDP [2001:db8::5]:5060"
    );
}

#[tokio::test]
async fn a_domain_cannot_name_servers_without_end() {
    let name = "_sip._udp.example.com";
    let many: Vec<_> = (0..100)
        .map(|n| (name, srv(n, 5060, "a.example.com.")))
        .collect();
    assert_eq!(places(&many, Transport::Auto).await.len(), MAX_PLACES);
}

#[test]
fn what_has_worked_goes_first_but_not_before_what_encrypts_or_the_dns_prefers() {
    let without_port = server(DOMAIN, None);
    let udp = Place::usual(&without_port, Transport::Udp);
    let order = |places: &Places| -> Vec<Transport> {
        places.all.iter().map(|place| place.transport).collect()
    };
    let after = |port: Option<u16>, worked: Transport| {
        let server = server(DOMAIN, port);
        let mut places = Places::usual(&server, Transport::Auto);
        places.prefer(Some(&Place::usual(&server, worked)));
        order(&places)
    };
    let (tls, tcp) = (Transport::Tls, Transport::Tcp);
    assert_eq!(after(None, Transport::Udp), [tls, Transport::Udp, tcp]);
    assert_eq!(after(None, tcp), [tls, tcp, Transport::Udp]);
    assert_eq!(after(Some(5060), tcp), [tcp, Transport::Udp, tls]);
    assert_eq!(after(Some(5060), tls), [tls, Transport::Udp, tcp]);
    let mut told = Places::usual(&without_port, Transport::Auto);
    told.are_told = true;
    told.prefer(Some(&udp));
    assert_eq!(order(&told)[0], Transport::Tls);
}

#[test]
fn a_better_way_is_not_waited_for_long_when_another_one_is_known() {
    let server = server(DOMAIN, None);
    let [tls, udp] = [Transport::Tls, Transport::Udp].map(|t| Place::usual(&server, t));
    let mut search = Search {
        places: Places::usual(&server, Transport::Auto),
        ..Search::default()
    };
    let usual = Duration::from_secs(5);
    assert_eq!(search.patience(&tls, usual), usual, "nothing is known yet");
    search.found(&udp);
    assert_eq!(search.patience(&tls, usual), PROBE_WAIT);
    assert_eq!(search.patience(&udp, usual), usual);
}

#[tokio::test]
async fn every_address_of_every_place_is_tried_before_the_search_gives_up() {
    let network = SimulatedNetwork::new(Kind::Ipv4);
    network.announce("_sip._udp.example.com", srv(2, 5062, "192.0.2.2."));
    network.announce("_sip._udp.example.com", srv(1, 5061, "192.0.2.1."));
    let network = NetworkBackend::Simulated(Arc::clone(&network));
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.username = String::from("alice");
    line.sip_server = DOMAIN.to_owned();
    line.transport = Transport::Auto;
    let settings = LineParams::from_line(&line).expect("valid");
    let mut search = Search::default();
    for wanted in ["192.0.2.1:5061", "192.0.2.2:5062"] {
        let next = search.next(&network, &settings, &settings.hop).await;
        let (place, address) = next.expect("a place");
        assert_eq!(address.to_string(), wanted);
        assert_eq!(search.has_more(), wanted.starts_with("192.0.2.1:"));
        search.failed(place.transport, format!("{wanted} is silent"));
    }
    let next = search.next(&network, &settings, &settings.hop).await;
    assert_eq!(next, None);
    assert_eq!(search.failure(), "192.0.2.1:5061 is silent");
    search.failed(Transport::Tls, "refused".into());
    let both = "UDP: 192.0.2.1:5061 is silent; TLS: refused";
    assert_eq!(search.failure(), both);

    search.start_over();
    let next = search.next(&network, &settings, &settings.hop).await;
    assert!(next.is_some());
}
