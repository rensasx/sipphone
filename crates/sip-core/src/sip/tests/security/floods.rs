//! More of everything than anybody needs: the engine keeps its limits, and works for the others.

use std::collections::HashSet;

use tokio::net::UdpSocket;

use super::super::fakes::uas::{Answer, Uas, audio, next_call, registered};
use super::super::*;
use crate::CallEvent;

const MANY: usize = 200;
const REPEAT_INVITE: Duration = Duration::from_millis(500);

#[tokio::test]
async fn a_flood_of_calls_fills_no_more_than_the_places_there_are() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    engine.set_call_waiting(true).expect("queued");
    // A burst loses datagrams on any system, so a call that got no answer is repeated, as a PBX
    // does over UDP (RFC 3261 section 17.1.1.2).
    let calls_with = |u: &Uas, start: &str| -> HashSet<String> {
        let heard = u.responses().into_iter().filter(|r| r.starts_with(start));
        heard
            .filter_map(|r| header(&r, "Call-ID").map(str::to_owned))
            .collect()
    };
    let places = test_config("", Duration::ZERO, 0).max_calls;
    let flooded = async {
        loop {
            let answered = calls_with(&uas, "SIP/2.0 ");
            for call in (0..MANY).map(|at| format!("flood-{at}")) {
                if !answered.contains(&call) {
                    uas.invite_engine(&call).await;
                }
            }
            let refusals = uas.until("the refusals", |u| {
                calls_with(u, "SIP/2.0 486").len() == MANY - places
            });
            if tokio::time::timeout(REPEAT_INVITE, refusals).await.is_ok() {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, flooded)
        .await
        .expect("all but the places are refused");
    // Those that ring still can be answered.
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    engine.answer(id, audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    engine.shutdown().await;
}

/// Neither what is no SIP message nor what comes from somebody unknown costs the line anything.
#[tokio::test]
async fn garbage_on_the_port_of_a_line_stops_nobody() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let target = uas.engine.lock().expect("engine").expect("address");
    let noise = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let endless = vec![b'\n'; 60_000];
    let headers = format!(
        "OPTIONS sip:x SIP/2.0\r\n{}\r\n",
        "Via: SIP/2.0/UDP x;branch=z9hG4bK\r\n".repeat(1500)
    );
    for garbage in [
        &b"\0"[..],
        b"SIP/2.0 200 OK\r\n\r\n",
        b"INVITE sip:x SIP/2.0\r\nContent-Length: 99999999999999999999\r\n\r\n",
        b"INVITE sip:x SIP/2.0\r\nCall-ID: \xff\xfe\r\n\r\n",
        &endless,
        headers.as_bytes(),
    ] {
        for _ in 0..50 {
            // A full buffer of the system is no fault of the engine.
            if noise.send_to(garbage, target).await.is_err() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
    }
    // The system may have dropped it behind the garbage: it is repeated, as over any UDP
    // (RFC 3261 section 17.1.1.2).
    let heard = async {
        loop {
            uas.invite_engine("real").await;
            if let Ok((_, event)) =
                tokio::time::timeout(REPEAT_INVITE, next_call(&mut events)).await
            {
                return event;
            }
        }
    };
    let event = tokio::time::timeout(WAIT, heard)
        .await
        .expect("the call is heard");
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    engine.shutdown().await;
}
