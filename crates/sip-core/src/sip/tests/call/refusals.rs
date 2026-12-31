//! What the engine turns down, and how: extensions and bodies it does not know, calls that are over,
//! and a hold that has to wait for the ACK.

use std::time::Duration;

use super::super::{TEST_MEDIA_TIMEOUT, test_config};
use super::*;
use crate::EngineConfig;

/// Longer than five collisions in a row would take.
const LATE_ACK: Duration = Duration::from_millis(1500);
const TEXT: &str = "Content-Type: text/plain\r\n";

/// Enough of an INVITE and its answer for a request that belongs to no call of ours.
fn elsewhere(uas: &Uas, call_id: &str, tag: &str) -> (String, String) {
    let from = format!(
        "From: <sip:300@{}>;tag=far\r\nCall-ID: {call_id}\r\n",
        uas.addr
    );
    (from, format!("To: <sip:alice@{}>{tag}\r\n", uas.addr))
}

/// RFC 3261 sections 8.2.2.3 and 8.2.3.
#[tokio::test]
async fn a_call_that_asks_for_the_unknown_is_told_what_we_know() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;

    uas.invite_engine_with("needs", "Require: 100rel, precondition\r\n")
        .await;
    let refused = uas.answer_to("INVITE", 1).await;
    assert!(refused.starts_with("SIP/2.0 420"), "{refused}");
    assert_eq!(header(&refused, "Unsupported"), Some("precondition"));

    let (invite, ok) = elsewhere(&uas, "text", "");
    uas.request_with_body(("INVITE", 5), (&invite, &ok), TEXT, "hello")
        .await;
    let refused = uas.answer_to("INVITE", 5).await;
    assert!(refused.starts_with("SIP/2.0 415"), "{refused}");
    assert_eq!(header(&refused, "Accept"), Some("application/sdp"));
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, SipEvent::Call { .. }), "nothing rang");
    }
}

/// RFC 3261 section 12.2.2.
#[tokio::test]
async fn whatever_names_a_call_that_is_over_gets_481() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let (invite, ok) = elsewhere(&uas, "gone", ";tag=ours");
    let methods = [
        "INVITE", "BYE", "INFO", "UPDATE", "PRACK", "OPTIONS", "REFER", "MESSAGE",
    ];
    for (cseq, method) in (10..).zip(methods) {
        uas.request_with_body((method, cseq), (&invite, &ok), "", "")
            .await;
        let answer = uas.answer_to(method, cseq).await;
        assert!(answer.starts_with("SIP/2.0 481"), "{method}: {answer}");
    }
}

#[tokio::test]
async fn an_info_in_a_call_is_taken_only_when_it_is_a_digit() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("info").await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    uas.acknowledge(&invite, &ok, 1, "").await;

    uas.request_with_body(("INFO", 2), (&invite, &ok), TEXT, "hello")
        .await;
    let refused = uas.answer_to("INFO", 2).await;
    assert!(refused.starts_with("SIP/2.0 415"), "{refused}");
    let accepted = header(&refused, "Accept").expect("Accept");
    assert!(accepted.contains("application/dtmf-relay"), "{accepted}");

    let relay = "Content-Type: application/dtmf-relay\r\n";
    uas.request_with_body(("INFO", 3), (&invite, &ok), relay, "Signal=5\r\n")
        .await;
    let answer = uas.answer_to("INFO", 3).await;
    assert!(answer.starts_with("SIP/2.0 200"), "{answer}");

    let needs = "Require: precondition\r\n";
    uas.request_with_body(("UPDATE", 4), (&invite, &ok), needs, "")
        .await;
    let answer = uas.answer_to("UPDATE", 4).await;
    assert!(answer.starts_with("SIP/2.0 420"), "{answer}");
}

/// Between our 200 and its ACK no other INVITE may go out; the hold follows as soon as it may.
#[tokio::test]
async fn a_hold_before_the_ack_reaches_the_far_end_after_it() {
    let uas = Uas::start(Answer::Accept).await;
    let config = EngineConfig {
        request_timeout: Duration::from_secs(20),
        ..test_config("", TEST_MEDIA_TIMEOUT, 0)
    };
    let (mut engine, mut events) = SipClient::start(config).expect("engine starts");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("early-hold").await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    tokio::time::sleep(LATE_ACK).await;
    assert!(
        uas.requests("INVITE").is_empty(),
        "the ACK is still missing"
    );

    uas.acknowledge(&invite, &ok, 1, "").await;
    uas.until("the hold", |u| !u.requests("INVITE").is_empty())
        .await;
    let offer = uas.requests("INVITE").pop().expect("the hold");
    assert!(offer.contains("a=sendonly"), "{offer}");
}

const REPORT: &str = "Event: refer\r\nSubscription-State: active;expires=60\r\n";

/// What the engine says to requests that change nothing in a call, whatever its state.
async fn answers_aside(uas: &Uas, (invite, ok): (&str, &str), first_cseq: u32) {
    let whole = |event: &str| format!("Event: {event}\r\nSubscription-State: active\r\n");
    let requests = [
        ("REFER", "Refer-To: <sip:9@x>\r\n".to_owned(), 405, "Allow"),
        ("MESSAGE", String::new(), 405, "Allow"),
        ("SUBSCRIBE", "Event: dialog\r\n".to_owned(), 405, "Allow"),
        ("NOTIFY", String::new(), 489, "Allow-Events"),
        ("NOTIFY", whole("talk"), 489, "Allow-Events"),
        ("NOTIFY", "Event: refer\r\n".to_owned(), 400, "CSeq"),
        ("NOTIFY", REPORT.to_owned(), 481, "CSeq"),
        ("INFO", String::new(), 200, "CSeq"),
        ("OPTIONS", String::new(), 200, "Allow"),
    ];
    for (cseq, (method, extra, status, named)) in (first_cseq..).zip(requests) {
        uas.request_with_body((method, cseq), (invite, ok), &extra, "")
            .await;
        let answer = uas.answer_to(method, cseq).await;
        let expected = format!("SIP/2.0 {status} ");
        assert!(answer.starts_with(&expected), "{method} {extra}: {answer}");
        assert!(header(&answer, named).is_some(), "{named}: {answer}");
    }
}

#[tokio::test]
async fn requests_that_change_nothing_get_their_answer_at_any_time() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    // Without SDP: the call waits for the ACK before it starts.
    let invite = uas.invite_engine_sdp("aside", "", "").await;
    let (id, _) = next_call(&mut events).await;
    let ringing = |r: &String| r.starts_with("SIP/2.0 180");
    uas.until("180", |u| u.responses().iter().any(ringing))
        .await;
    let ringing = uas.responses().into_iter().find(ringing).expect("180");
    answers_aside(&uas, (&invite, &ringing), 10).await;

    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    answers_aside(&uas, (&invite, &ok), 30).await;

    let answer = super::super::fakes::uas::answer_sdp(uas.rtp_port());
    uas.acknowledge(&invite, &ok, 1, &answer).await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    answers_aside(&uas, (&invite, &ok), 50).await;
}

/// RFC 3311 section 5.2 and RFC 4028 section 9.
#[tokio::test]
async fn an_early_update_is_told_when_its_session_is_too_short() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_options("", TEST_MEDIA_TIMEOUT, 1800);
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("early-update").await;
    next_call(&mut events).await;
    let ringing = |r: &String| r.starts_with("SIP/2.0 180");
    uas.until("180", |u| u.responses().iter().any(ringing))
        .await;
    let ringing = uas.responses().into_iter().find(ringing).expect("180");
    for (cseq, secs, status) in [(2, 30, 422), (3, 600, 200)] {
        let timer = format!("Supported: timer\r\nSession-Expires: {secs}\r\n");
        uas.request_with_body(("UPDATE", cseq), (&invite, &ringing), &timer, "")
            .await;
        let answer = uas.answer_to("UPDATE", cseq).await;
        let expected = format!("SIP/2.0 {status} ");
        assert!(answer.starts_with(&expected), "{answer}");
    }
    let offer = "Content-Type: application/sdp\r\n";
    let sdp = super::super::fakes::uas::answer_sdp(uas.rtp_port());
    uas.request_with_body(("UPDATE", 4), (&invite, &ringing), offer, &sdp)
        .await;
    let answer = uas.answer_to("UPDATE", 4).await;
    assert!(answer.starts_with("SIP/2.0 500 "), "{answer}");
    let wait: u32 = header(&answer, "Retry-After")
        .expect("Retry-After")
        .parse()
        .expect("seconds");
    assert!(wait <= 10);
}
