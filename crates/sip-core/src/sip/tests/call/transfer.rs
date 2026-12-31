//! Transfers and parking.

use super::super::fakes::uas::{FAILING_TARGET, SILENT_TARGET};
use super::state::reinvites;
use super::*;
use crate::TransferTarget;

#[tokio::test]
async fn a_blind_transfer_sends_refer_with_the_target_and_leaves_the_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events, id) = answered_call(line_for(&uas), &uas).await;

    engine.transfer(id, "305").expect("queued");
    uas.until("REFER", |u| !u.requests("REFER").is_empty())
        .await;
    let refer = uas.requests("REFER").remove(0);
    let refer_to = header(&refer, "Refer-To").expect("Refer-To");
    assert!(
        refer_to.contains(&format!("sip:305@{}", uas.addr.ip())),
        "{refer_to}"
    );
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    assert_eq!(
        next_call(&mut events).await,
        (
            id,
            CallEvent::TransferProgress {
                target: TransferTarget::Number(String::from("305")),
                status: None,
            }
        )
    );
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn a_refused_transfer_keeps_the_call_and_tells_why() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transfer = TransferMethod::Refer;
    let (mut engine, mut events, id) = answered_call(line, &uas).await;

    engine.transfer(id, "bad target").expect("queued");
    let (_, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Notice(_)), "{event:?}");
    assert!(uas.requests("REFER").is_empty());
    assert!(uas.requests("BYE").is_empty(), "the call goes on");
}

#[tokio::test]
async fn a_dtmf_transfer_types_the_template_and_keeps_the_call() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transfer = TransferMethod::Dtmf;
    line.transfer_dtmf = String::from("*2{number}#");
    let (mut engine, _events, id) = answered_call(line, &uas).await;

    // An address-book entry carries its host; the code gets the extension only.
    engine.transfer(id, "42@pbx.example").expect("queued");
    let mut digits = Vec::new();
    while digits.len() < 5 {
        let p = uas.media_packet().await;
        // Each digit is sent as several packets with one timestamp; count them once.
        if p.payload_type == 101 && p.marker {
            digits.push(p.payload[0]);
        }
    }
    assert_eq!(digits, vec![10, 2, 4, 2, 11], "*, 2, 4, 2, #");
    assert!(uas.requests("REFER").is_empty());
}

#[tokio::test]
async fn park_transfers_to_the_lines_parking_extension() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.park_target = String::from("701");
    let (mut engine, _events, id) = answered_call(line, &uas).await;

    engine.park(id).expect("queued");
    uas.until("REFER", |u| !u.requests("REFER").is_empty())
        .await;
    assert!(
        header(&uas.requests("REFER")[0], "Refer-To")
            .expect("Refer-To")
            .contains("sip:701@")
    );
}

#[tokio::test]
async fn a_transfer_the_pbx_fails_keeps_the_call_and_tells_why() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events, id) = answered_call(line_for(&uas), &uas).await;

    engine.transfer(id, FAILING_TARGET).expect("queued");
    let (_, progress) = next_call(&mut events).await;
    assert_eq!(
        progress,
        CallEvent::TransferProgress {
            target: TransferTarget::Number(String::from(FAILING_TARGET)),
            status: None,
        }
    );
    let (_, event) = next_call(&mut events).await;
    assert_eq!(
        event,
        CallEvent::Notice(String::from("transfer failed: 503"))
    );
    assert!(uas.requests("BYE").is_empty(), "the call goes on");

    // The PBX may drop the call after the failed transfer; that must end it here too.
    let invite = uas.requests("INVITE").pop().expect("invite");
    let ok = respond(
        &invite,
        200,
        "OK",
        Some("uas1"),
        &format!("Contact: <sip:200@{}>\r\n", uas.addr),
        "",
    );
    uas.send_in_dialog("BYE", &ok, true).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::RemoteHangup))
    );
}

#[tokio::test]
async fn the_far_end_hanging_up_while_a_transfer_waits_for_its_answer_ends_the_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events, id) = answered_call(line_for(&uas), &uas).await;

    engine.transfer(id, SILENT_TARGET).expect("queued");
    uas.until("REFER", |u| !u.requests("REFER").is_empty())
        .await;
    let invite = uas.requests("INVITE").pop().expect("invite");
    let ok = respond(
        &invite,
        200,
        "OK",
        Some("uas1"),
        &format!("Contact: <sip:200@{}>\r\n", uas.addr),
        "",
    );
    uas.send_in_dialog("BYE", &ok, true).await;
    // Well before the unanswered REFER gives up.
    let ended = tokio::time::timeout(
        std::time::Duration::from_millis(900),
        next_call(&mut events),
    )
    .await
    .expect("the call ends at once");
    assert_eq!(ended, (id, CallEvent::Ended(CallEnd::RemoteHangup)));
}

/// A call to `number` with a second, answered one to 200 beside it: `(first, second)`.
async fn two_calls(
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
    lines: [&SipLine; 2],
    number: &str,
) -> (u64, u64) {
    let mut ids = [0; 2];
    for (id, (line, number)) in ids.iter_mut().zip(lines.into_iter().zip([number, "200"])) {
        *id = engine.dial(line, number, audio()).expect("queued");
        while next_call(events).await != (*id, CallEvent::Answered) {}
    }
    (ids[0], ids[1])
}

fn join(engine: &SipClient, call_id: u64, target_call_id: u64) {
    engine
        .send(SipCommand::AttendedTransfer {
            call_id,
            target_call_id,
        })
        .expect("queued");
}

#[tokio::test]
async fn an_attended_transfer_joins_the_two_far_ends_and_leaves_both_calls() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line_for(&uas);
    let (first, second) = two_calls(&mut engine, &mut events, [&line, &line], "300").await;
    uas.until("the first call is held", |u| reinvites(u).len() == 1)
        .await;

    join(&engine, second, first);
    let progress = CallEvent::TransferProgress {
        target: TransferTarget::Call(first),
        status: None,
    };
    let mut ended = Vec::new();
    while ended.len() < 2 {
        match next_call(&mut events).await {
            (id, CallEvent::Ended(end)) => ended.push((id, end)),
            (id, event) => assert_eq!((id, event), (second, progress.clone())),
        }
    }
    ended.sort_by_key(|(id, _)| *id);
    assert_eq!(
        ended,
        [
            (first, CallEnd::LocalHangup),
            (second, CallEnd::LocalHangup)
        ]
    );
    uas.until("both calls get a BYE", |u| u.requests("BYE").len() == 2)
        .await;

    // The REFER goes to the second far end and names the dialog with the first one.
    let refer = uas.requests("REFER").remove(0);
    let call_id_of = |number: &str| {
        let called = format!("sip:{number}@");
        let invites = uas.requests("INVITE");
        let invite = invites
            .iter()
            .find(|r| header(r, "To").is_some_and(|to| to.contains(&called)));
        header(invite.expect("invite"), "Call-ID")
            .expect("Call-ID")
            .to_owned()
    };
    assert_eq!(header(&refer, "Call-ID"), Some(call_id_of("200").as_str()));
    let refer_to = header(&refer, "Refer-To").expect("Refer-To");
    assert!(refer_to.starts_with("<sip:300@"), "{refer_to}");
    let replaces = format!(
        "Replaces={}%3Bto-tag%3Duas1%3B",
        call_id_of("300").replace('@', "%40")
    );
    assert!(refer_to.contains(&replaces), "{refer_to}");
    assert_eq!(reinvites(&uas).len(), 1, "the first call never resumes");
}

#[tokio::test]
async fn a_failed_attended_transfer_keeps_both_calls() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line_for(&uas);
    let lines = [&line, &line];
    let (first, second) = two_calls(&mut engine, &mut events, lines, FAILING_TARGET).await;

    join(&engine, second, first);
    let failed = CallEvent::Notice(String::from("transfer failed: 503"));
    while next_call(&mut events).await != (second, failed.clone()) {}
    assert!(uas.requests("BYE").is_empty(), "both calls go on");
}

#[tokio::test]
async fn a_failed_transfer_between_servers_says_that_they_differ() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line_for(&uas);
    let mut elsewhere = line_for(&uas);
    elsewhere.outbound_proxy = uas.addr.ip().to_string();
    elsewhere.domain = String::from("other.example");
    let lines = [&elsewhere, &line];
    let (first, second) = two_calls(&mut engine, &mut events, lines, FAILING_TARGET).await;

    join(&engine, second, first);
    let failed = CallEvent::Notice(String::from(
        "transfer failed: 503 (the two calls are on different servers)",
    ));
    while next_call(&mut events).await != (second, failed.clone()) {}
}

#[tokio::test]
async fn a_call_the_pbx_connects_to_someone_else_reports_who_that_is_once() {
    let uas = Uas::start(Answer::Accept).await;
    let (_engine, mut events, id) = answered_call(line_for(&uas), &uas).await;
    let invite = uas.requests("INVITE").pop().expect("invite");
    let contact = format!("Contact: <sip:200@{}>\r\n", uas.addr);
    let ok = respond(&invite, 200, "OK", Some("uas1"), &contact, "");

    // Who we dialed is no news, neither is the same number again; the standard header wins.
    let same = "P-Asserted-Identity: <sip:200@pbx.example>\r\n";
    let other = "Remote-Party-ID: <sip:777@pbx.example>\r\nP-Asserted-Identity: \"Dora\" <sip:+37060000000@pbx.example>\r\n";
    for (cseq, asserted) in (30..).zip([same, other, other]) {
        uas.send_in_dialog_with("UPDATE", &ok, true, cseq, asserted)
            .await;
        let answer = format!("{cseq} UPDATE");
        uas.until("the UPDATE is answered", |u| {
            u.responses()
                .iter()
                .any(|r| r.starts_with("SIP/2.0 200") && header(r, "CSeq") == Some(&answer))
        })
        .await;
    }
    uas.send_in_dialog_with("BYE", &ok, true, 40, "").await;

    let identity = CallEvent::Identity {
        number: String::from("+37060000000"),
        name: Some(String::from("Dora")),
    };
    assert_eq!(next_call(&mut events).await, (id, identity));
    let ended = CallEvent::Ended(CallEnd::RemoteHangup);
    assert_eq!(next_call(&mut events).await, (id, ended));
}
