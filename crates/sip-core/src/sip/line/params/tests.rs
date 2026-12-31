use super::*;
use crate::sip::line::place::Place;
use std::num::NonZeroU16;

fn line() -> SipLine {
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.transport = Transport::Tls;
    line.username = String::from("alice");
    line.domain = String::from("pbx.example.com");
    line.sip_server = String::from("pbx.example.com");
    line.has_password = false;
    line
}

fn error_of(line: &SipLine) -> String {
    match LineParams::from_line(line) {
        Ok(_) => panic!("line should be rejected"),
        Err(err) => err.to_string(),
    }
}

/// Where a line without a word from the DNS sends its requests.
fn server_of(params: &LineParams) -> String {
    Place::usual(&params.hop, params.transport).address()
}

/// It would add a header to every request; `rsipstack` writes it as it is.
#[test]
fn a_line_break_in_a_name_is_refused() {
    let fields: [fn(&mut SipLine) -> &mut String; 3] = [
        |line| &mut line.username,
        |line| &mut line.extension,
        |line| &mut line.auth_id,
    ];
    for field in fields {
        let mut line = line();
        line.username.clear();
        line.extension = String::from("1001");
        *field(&mut line) = String::from("al\r\nX: 1");
        assert!(error_of(&line).contains("the user name contains invalid characters"));
    }
}

#[test]
fn defaults_follow_the_transport() {
    let mut tls = line();
    tls.port = None;
    tls.register_expires = None;
    let params = LineParams::from_line(&tls).expect("valid");
    assert_eq!(
        params.server.to_string(),
        "sip:pbx.example.com:5061;transport=TLS"
    );
    assert_eq!(params.expires_secs, DEFAULT_REGISTER_EXPIRES_SECS);
    // The name that the certificate has to be for.
    assert_eq!(server_of(&params), "pbx.example.com:5061");

    let mut udp = line();
    udp.transport = Transport::Udp;
    udp.port = None;
    let params = LineParams::from_line(&udp).expect("valid");
    assert_eq!(
        params.server.to_string(),
        "sip:pbx.example.com:5060;transport=UDP"
    );
}

#[test]
fn user_and_auth_id_fall_back_sensibly() {
    let mut l = line();
    l.username.clear();
    l.extension = String::from("201");
    l.auth_id = String::from("201");
    let params = LineParams::from_line(&l).expect("valid");
    assert_eq!(params.username, "201");
    assert_eq!(params.auth_username, None, "same as the user name");

    l.auth_id = String::from("trunk-201");
    let params = LineParams::from_line(&l).expect("valid");
    assert_eq!(params.auth_username.as_deref(), Some("trunk-201"));

    l.extension.clear();
    l.username.clear();
    assert!(error_of(&l).contains("user name"));
}

#[test]
fn destination_comes_from_the_proxy_or_a_different_registrar() {
    let mut proxy = line();
    proxy.outbound_proxy = String::from("sbc.example.com");
    proxy.port = NonZeroU16::new(5070);
    let params = LineParams::from_line(&proxy).expect("valid");
    assert_eq!(server_of(&params), "sbc.example.com:5070");

    proxy.outbound_proxy = String::from("10.0.0.9:5099");
    let params = LineParams::from_line(&proxy).expect("valid");
    assert_eq!(server_of(&params), "10.0.0.9:5099");

    proxy.outbound_proxy = String::from("[2001:db8::1]");
    let params = LineParams::from_line(&proxy).expect("valid");
    assert_eq!(server_of(&params), "[2001:db8::1]:5070");

    let mut registrar = line();
    registrar.sip_server = String::from("reg.example.com");
    let params = LineParams::from_line(&registrar).expect("valid");
    assert_eq!(
        params.server.to_string(),
        "sip:pbx.example.com:5061;transport=TLS"
    );
    assert_eq!(server_of(&params), "reg.example.com:5061");
}

#[test]
fn invalid_input_is_rejected_before_the_network() {
    type Mutation = fn(&mut SipLine);
    let cases: [(Mutation, &str); 6] = [
        (
            |l| {
                l.domain.clear();
                l.sip_server.clear();
            },
            "server address",
        ),
        (
            |l| l.domain = String::from("pbx.example.com:5060"),
            "Port field",
        ),
        (
            |l| l.domain = String::from("evil.example;maddr=192.0.2.9"),
            "invalid characters",
        ),
        (
            |l| l.domain = String::from("a@b.example.com"),
            "invalid characters",
        ),
        (|l| l.domain = String::from("2001:db8::1"), "brackets"),
        (
            |l| l.outbound_proxy = String::from("2001:db8::1"),
            "brackets",
        ),
    ];
    for (mutate, expected) in cases {
        let mut l = line();
        mutate(&mut l);
        let message = error_of(&l);
        assert!(
            message.contains(expected),
            "{message:?} should mention {expected:?}"
        );
    }
}

#[test]
fn a_saved_password_that_cannot_be_read_is_reported() {
    let mut l = line();
    l.has_password = true;
    l.password.clear();
    assert!(error_of(&l).contains("keychain"));
}

#[test]
fn a_stun_server_is_asked_only_when_it_is_switched_on_and_named() {
    let server = |enabled, server: &str| {
        let mut l = line();
        l.stun_enabled = enabled;
        l.stun_server = server.to_owned();
        LineParams::from_line(&l).unwrap().stun_server
    };
    let named = |host: &str, port| {
        let host = host.to_owned();
        Some(ServerName { host, port })
    };
    // Without a port the DNS is asked for it.
    assert_eq!(server(true, " stun.example "), named("stun.example", None));
    for (typed, host) in [
        ("stun.example:19302", "stun.example"),
        ("192.0.2.1:19302", "192.0.2.1"),
        ("[2001:db8::1]:19302", "[2001:db8::1]"),
    ] {
        assert_eq!(server(true, typed), named(host, Some(19302)));
    }
    assert_eq!(
        (server(false, "stun.example"), server(true, " ")),
        (None, None)
    );
}

#[test]
fn a_turn_server_counts_only_with_ice_and_needs_a_user() {
    let mut l = line();
    l.turn.enabled = true;
    l.turn.server = String::from(" turn.example ");
    l.turn.username = String::from(" alice ");
    l.turn.password = String::from(" pass word ");
    let turn = |l: &SipLine| LineParams::from_line(l).unwrap().turn;
    assert!(turn(&l).is_none(), "without ICE nobody hears of it");
    l.ice_enabled = true;
    let found = turn(&l).expect("a TURN server");
    assert_eq!(
        (found.server.host.as_str(), found.server.port),
        ("turn.example", None)
    );
    assert_eq!(found.transport, TurnTransport::Auto);
    let account = Account::new("alice", " pass word ").unwrap();
    assert_eq!(found.account, account, "spaces may be part of a password");
    l.turn.server = String::from("turn.example:5349");
    let port = turn(&l).expect("a TURN server").server.port;
    assert_eq!(port, Some(5349));

    l.turn.username.clear();
    assert!(error_of(&l).contains("user name"));
    for off in [
        |l: &mut SipLine| l.turn.enabled = false,
        |l: &mut SipLine| l.turn.server.clear(),
        |l: &mut SipLine| l.ice_enabled = false,
    ] {
        let mut l = l.clone();
        off(&mut l);
        assert!(turn(&l).is_none(), "an unfinished setting costs nothing");
    }
}

#[test]
fn a_websocket_line_connects_to_the_name_its_certificate_is_for() {
    let mut wss = line();
    wss.transport = Transport::Wss;
    let params = LineParams::from_line(&wss).expect("valid");
    assert_eq!(
        params.server.to_string(),
        "sip:pbx.example.com:443;transport=WSS"
    );
    assert_eq!(server_of(&params), "pbx.example.com:443");
    assert_eq!(params.ws_path, "/ws");

    wss.sip_server = String::from("edge.example.com");
    wss.port = NonZeroU16::new(8089);
    for (typed, path) in [("asterisk/ws", "/asterisk/ws"), (" / ", "/"), ("", "/")] {
        wss.ws_path = String::from(typed);
        let params = LineParams::from_line(&wss).expect("valid");
        assert_eq!(server_of(&params), "edge.example.com:8089");
        assert_eq!(params.ws_path, path);
    }
    for odd in ["/a b", "/ws#x", "/ws\r\nX: 1"] {
        wss.ws_path = String::from(odd);
        assert!(error_of(&wss).contains("WebSocket path"));
    }
}

/// What the settings show as disabled has no effect behind them either.
#[test]
fn a_setting_that_another_one_switches_off_has_no_effect() {
    let mut line = line();
    line.dtls_certificate = DtlsCertificate::Rsa;
    line.ws_path = String::from("not a path");
    line.stun_server = String::from("not a server");
    line.backup_port = NonZeroU16::new(5070);
    for srtp in SrtpMode::ALL {
        line.srtp = srtp;
        let params = LineParams::from_line(&line).unwrap();
        let counts = params.dtls_certificate == DtlsCertificate::Rsa;
        assert_eq!(counts, srtp == SrtpMode::Dtls, "{srtp:?}");
        assert_eq!(params.backup, None);
        assert_eq!(params.stun_server, None);
    }
    line.transport = Transport::Wss;
    assert!(LineParams::from_line(&line).is_err(), "now it counts");
}

#[test]
fn a_line_at_another_place_differs_only_in_the_way_there() {
    let mut auto = line();
    auto.transport = Transport::Auto;
    let settings = LineParams::from_line(&auto).expect("valid");
    assert_eq!(settings.server.to_string(), "sip:pbx.example.com:5060");
    let place = Place {
        transport: Transport::Tls,
        name: String::from("pbx.example.com"),
        host: String::from("edge7.example.net"),
        port: 5071,
    };
    let found = settings.at(&place);
    let uri = "sip:pbx.example.com:5061;transport=TLS";
    assert_eq!(found.server.to_string(), uri);
    assert_eq!(server_of(&found), "edge7.example.net:5071");
    assert!(!found.follows_routes());
    // The next place starts from the same settings, whatever was found before.
    let udp = Place::usual(&settings.hop, Transport::Udp);
    assert!(found.at(&udp).same_as(&settings.at(&udp)));
    assert!(found.at(&udp).follows_routes());

    auto.port = NonZeroU16::new(5099);
    let settings = LineParams::from_line(&auto).expect("valid");
    let found = settings.at(&place).server.to_string();
    assert_eq!(found, "sip:pbx.example.com:5099;transport=TLS");
}
