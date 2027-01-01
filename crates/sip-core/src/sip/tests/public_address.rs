//! The router gets another public address while ours stays the same. Only the server can tell, with
//! `received` and `rport` in its answers.

use crate::media::rtp::socket::hear;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedReceiver;

use super::call::state::{dial_answered, reinvites};
use super::fakes::uas::{Answer, Uas, line_for, method_of, registered, registered_as, respond};
use super::{SipClient, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS, WAIT, header, test_config};
use crate::{EngineConfig, SipEvent};

const OLD: &str = "198.51.100.7";
const NEW: &str = "203.0.113.9";
const CHECK: Duration = Duration::from_millis(200);

fn client(server_check_interval: Duration) -> (SipClient, UnboundedReceiver<SipEvent>) {
    SipClient::start(EngineConfig {
        server_check_interval,
        ..test_config("", TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS)
    })
    .expect("engine starts")
}

fn contact(message: &str) -> &str {
    header(message, "Contact").expect("contact")
}

#[tokio::test]
async fn a_line_its_call_and_its_mailbox_follow_a_new_public_address() {
    let uas = Uas::start(Answer::Accept).await;
    uas.sees_engine_at(OLD);
    let (mut engine, mut events) = client(CHECK);
    registered(&uas, &mut engine, &mut events).await;
    dial_answered(&uas, &mut engine, &mut events).await;
    let names = |u: &Uas, method: &str, address: &str| {
        let sent = u.requests(method);
        sent.last().is_some_and(|m| contact(m).contains(address))
    };
    uas.until("the mailbox", |u| names(u, "SUBSCRIBE", OLD))
        .await;
    while events.try_recv().is_ok() {}

    uas.sees_engine_at(NEW);
    uas.until("the move", |u| {
        names(u, "REGISTER", NEW) && names(u, "SUBSCRIBE", NEW) && !reinvites(u).is_empty()
    })
    .await;
    assert!(contact(&reinvites(&uas)[0]).contains(NEW));

    // One change is one move, and the line never looked lost.
    let registers = uas.requests("REGISTER").len();
    tokio::time::sleep(CHECK * 4).await;
    assert_eq!(uas.requests("REGISTER").len(), registers);
    assert_eq!(reinvites(&uas).len(), 1);
    while let Ok(event) = events.try_recv() {
        if let SipEvent::Registration { state, .. } = event {
            assert_eq!(state, crate::RegistrationState::Registered);
        }
    }
}

type Requests = Arc<Mutex<Vec<String>>>;

/// A registrar that asks for no password. `shows` says at which port of `NEW` it saw the request:
/// its method and how many came before.
async fn open_registrar(shows: fn(&str, usize) -> u16) -> (SocketAddr, Requests) {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind");
    let addr = socket.local_addr().expect("addr");
    let seen = Requests::default();
    let requests = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut buffer = [0u8; 4096];
        while let Ok((n, from)) = hear(&socket, &mut buffer).await {
            let message = String::from_utf8_lossy(&buffer[..n]).into_owned();
            let method = method_of(&message).to_owned();
            let before = {
                let mut requests = requests.lock().expect("requests");
                requests.push(message.clone());
                let same = requests.iter().filter(|m| method_of(m) == method);
                same.count() - 1
            };
            if !matches!(method.as_str(), "REGISTER" | "OPTIONS") {
                continue;
            }
            let bound = match header(&message, "Contact") {
                Some(contact) => format!("Contact: {contact};expires=120\r\n"),
                None => String::new(),
            };
            let seen_at = format!(";rport={};received={NEW}", shows(&method, before));
            let ok = respond(&message, 200, "OK", Some("pbx"), &bound, "");
            let ok = ok.replacen(";rport", &seen_at, 1);
            socket.send_to(ok.as_bytes(), from).await.expect("sent");
        }
    });
    (addr, seen)
}

/// The REGISTERs that arrive while the line is watched for a few of its checks.
async fn registers_at(shows: fn(&str, usize) -> u16, check: Duration) -> Vec<String> {
    let (pbx, seen) = open_registrar(shows).await;
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.port = NonZeroU16::new(pbx.port());
    let (mut engine, mut events) = client(check);
    let ready = registered_as(&line, &mut engine, &mut events);
    tokio::time::timeout(WAIT, ready).await.expect("registered");
    // Longer than the pause before a correction, twice.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let seen = seen.lock().expect("requests");
    let registers = seen.iter().filter(|m| method_of(m) == "REGISTER");
    registers.cloned().collect()
}

#[tokio::test]
async fn a_register_that_named_another_address_is_sent_again() {
    let registers = registers_at(|_, _| 4000, Duration::ZERO).await;
    assert_eq!(registers.len(), 2, "{registers:#?}");
    assert!(contact(&registers[1]).contains(&format!("{NEW}:4000")));
}

#[tokio::test]
async fn a_nat_with_a_new_port_for_every_request_makes_no_flood() {
    let registers = registers_at(|_, before| 4000 + before as u16, Duration::ZERO).await;
    assert_eq!(registers.len(), 2, "{registers:#?}");
}

#[tokio::test]
async fn an_address_only_options_shows_is_asked_about_once() {
    let shows = |method: &str, _: usize| if method == "OPTIONS" { 5000 } else { 4000 };
    let registers = registers_at(shows, CHECK).await;
    // The first OPTIONS comes before the correction is due, and one REGISTER does for both.
    assert_eq!(registers.len(), 2, "{registers:#?}");
}
