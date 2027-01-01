//! Calls that come in: ringing, answering, declining, and who is calling.

use super::*;
use crate::sip::tests::WAIT;
use crate::sip::tests::fakes::uas::{applied, registered_as};
use crate::{DndAnswer, DndSpan, DoNotDisturb, Refusal, RegistrationState};

#[tokio::test]
async fn an_incoming_call_rings_is_answered_and_hung_up() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;

    uas.invite_engine("in1").await;
    let (id, event) = next_call(&mut events).await;
    assert_eq!(
        event,
        CallEvent::Incoming {
            line_id: LINE_ID,
            number: String::from("300"),
            name: Some(String::from("Bob")),
            diverted_from: None,
        }
    );
    uas.until("180 Ringing", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 180"))
    })
    .await;

    engine.answer(id, audio()).expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    let has_sdp = |r: &String| r.starts_with("SIP/2.0 200") && r.contains("application/sdp");
    uas.until("200 with SDP", |u| u.responses().iter().any(has_sdp))
        .await;
    let ok = uas
        .responses()
        .into_iter()
        .find(has_sdp)
        .expect("200 with SDP");
    assert!(
        ok.contains("RTP/AVP 8"),
        "answers with the first codec the caller offered"
    );
    assert_eq!(uas.media_packet().await.payload_type, 8);

    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn a_declined_incoming_call_gets_486() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine("in2").await;
    let (id, _) = next_call(&mut events).await;

    engine.reject(id).expect("queued");
    uas.until("486", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 486"))
    })
    .await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

/// How a call ends that rings and is then cancelled with these headers.
async fn end_after_cancel(call_id: &str, extra: &str) -> CallEnd {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine(call_id).await;
    let (id, _) = next_call(&mut events).await;
    uas.until("180", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 180"))
    })
    .await;
    uas.cancel(&invite, extra).await;
    match next_call(&mut events).await {
        (ended, CallEvent::Ended(end)) if ended == id => end,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_caller_giving_up_is_a_missed_call() {
    assert_eq!(end_after_cancel("in3", "").await, CallEnd::Missed);
    let gave_up = "Reason: Q.850;cause=16;text=\"Normal call clearing\"\r\n";
    assert_eq!(end_after_cancel("in3b", gave_up).await, CallEnd::Missed);
}

#[tokio::test]
async fn a_call_answered_on_another_phone_is_not_a_missed_one() {
    let taken =
        "Reason: Q.850;cause=26\r\nReason: SIP;cause=200;text=\"Call completed elsewhere\"\r\n";
    assert_eq!(
        end_after_cancel("in3c", taken).await,
        CallEnd::AnsweredElsewhere
    );
}

#[tokio::test]
async fn a_second_incoming_call_is_told_busy() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine("in4").await;
    next_call(&mut events).await;

    uas.invite_engine("in5").await;
    uas.until("486", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 486"))
    })
    .await;
    assert_eq!(next_refusal(&mut events).await.1, Refusal::Busy);
}

/// Who was refused, and why.
async fn next_refusal(events: &mut UnboundedReceiver<SipEvent>) -> (String, Refusal) {
    let refusal = async {
        loop {
            match events.recv().await.expect("events open") {
                SipEvent::Refused { number, why, .. } => return (number, why),
                SipEvent::Call { event, .. } => panic!("{event:?} of a call that is not there"),
                _ => {}
            }
        }
    };
    tokio::time::timeout(WAIT, refusal)
        .await
        .expect("a refusal")
}

/// RFC 3261 section 21.4.18: the reason says more than the code, and the user chooses the answer.
#[tokio::test]
async fn the_answer_of_do_not_disturb_is_the_choice_of_the_line() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let everybody = DoNotDisturb {
        everywhere: Some(DndSpan::default()),
        ..DoNotDisturb::default()
    };
    engine
        .send(SipCommand::SetDoNotDisturb(everybody))
        .expect("queued");
    for (answer, code) in DndAnswer::ALL.into_iter().zip([480, 486, 603]) {
        let mut line = line_for(&uas);
        line.dnd.answer = answer;
        registered_as(&line, &mut engine, &mut events).await;
        uas.invite_engine(&format!("dnd{code}")).await;
        next_refusal(&mut events).await;
        let status = format!("SIP/2.0 {code} Do Not Disturb\r\n");
        let told = |u: &Uas| u.responses().iter().any(|r| r.starts_with(&status));
        uas.until(&status, told).await;
    }
}

#[tokio::test]
async fn do_not_disturb_answers_480_without_ringing_and_tells_who_it_was() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    engine
        .send(SipCommand::SetDoNotDisturb(DoNotDisturb {
            lines: vec![(LINE_ID, DndSpan::default())],
            ..DoNotDisturb::default()
        }))
        .expect("queued");
    engine
        .send(SipCommand::SetAutoAnswer {
            audio: Some(audio()),
        })
        .expect("queued");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine("dnd1").await;
    let (number, why) = next_refusal(&mut events).await;
    assert_eq!((number.as_str(), why), ("300", Refusal::DoNotDisturb));
    uas.until("480", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 480"))
    })
    .await;
    let rang = |r: &String| r.starts_with("SIP/2.0 18");
    assert!(!uas.responses().iter().any(rang));

    engine
        .send(SipCommand::SetAutoAnswer { audio: None })
        .expect("queued");
    engine
        .send(SipCommand::SetDoNotDisturb(DoNotDisturb {
            everywhere: Some(DndSpan::default()),
            exceptions: vec![String::from("300@home")],
            ..DoNotDisturb::default()
        }))
        .expect("queued");
    applied(&uas, &mut engine, &mut events).await;
    uas.invite_engine("dnd2").await;
    let (_, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
}

#[tokio::test]
async fn a_waiting_call_rings_beside_the_first_and_answering_it_holds_the_first() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    engine.set_call_waiting(true).expect("queued");
    registered(&uas, &mut engine, &mut events).await;
    let first = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;

    uas.invite_engine("wait1").await;
    let (second, event) = next_call(&mut events).await;
    assert_ne!(second, first, "the waiting call has its own id");
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    uas.until("180 for the waiting call", |u| {
        u.responses()
            .iter()
            .any(|r| r.starts_with("SIP/2.0 180") && r.contains("Call-ID: wait1"))
    })
    .await;

    engine.answer(second, audio()).expect("queued");
    let held = |u: &Uas| {
        u.requests("INVITE")
            .iter()
            .any(|r| r.contains("a=sendonly"))
    };
    uas.until("the first call is put on hold", held).await;
    assert_eq!(next_call(&mut events).await, (second, CallEvent::Answered));

    // Ending the second call hands the conversation back to the first.
    engine.hangup(second).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (second, CallEvent::Ended(CallEnd::LocalHangup))
    );
    let first_call_id = header(&uas.requests("INVITE")[0], "Call-ID")
        .expect("call-id")
        .to_owned();
    uas.until("the first call resumes", |u| {
        u.requests("INVITE")
            .iter()
            .filter(|r| r.contains(&first_call_id) && r.contains("a=sendrecv"))
            .count()
            >= 3
    })
    .await;
}

#[tokio::test]
async fn an_incoming_invite_requiring_100rel_gets_reliable_180_and_answers_prack() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_with("rel1", "Require: 100rel\r\n").await;
    let (id, _) = next_call(&mut events).await;

    uas.until("180 Ringing with Require: 100rel and RSeq", |u| {
        u.responses().iter().any(|r| {
            r.starts_with("SIP/2.0 180")
                && header(r, "Require").is_some_and(|v| v.contains("100rel"))
                && header(r, "RSeq").is_some()
        })
    })
    .await;

    engine.reject(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn the_identity_the_pbx_asserts_is_shown_instead_of_the_from_header() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_with(
        "pai1",
        "P-Asserted-Identity: \"Dora\" <sip:555@pbx.example.com>\r\n",
    )
    .await;
    let (_, event) = next_call(&mut events).await;
    assert_eq!(
        event,
        CallEvent::Incoming {
            line_id: LINE_ID,
            number: String::from("555"),
            name: Some(String::from("Dora")),
            diverted_from: None,
        }
    );
}

#[tokio::test]
async fn a_diversion_header_tells_who_the_call_was_first_meant_for() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_with(
        "div1",
        "Diversion: <sip:100@pbx.example.com>;reason=unconditional;counter=1\r\n",
    )
    .await;
    let (_, event) = next_call(&mut events).await;
    assert!(
        matches!(&event, CallEvent::Incoming { diverted_from: Some(n), .. } if n == "100"),
        "{event:?}"
    );
}

#[tokio::test]
async fn an_invite_from_an_untrusted_ip_is_silently_dropped() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    // Unregister the line so its PBX IP is no longer trusted.
    engine.unregister(LINE_ID).expect("queued");
    while !matches!(
        events.recv().await,
        Some(SipEvent::Registration {
            state: RegistrationState::Unregistered,
            ..
        })
    ) {}

    let before = uas.responses().len();
    uas.invite_engine("ghost1").await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(
        uas.responses().len(),
        before,
        "untrusted INVITE must be silently dropped without replying"
    );
    assert!(
        events.try_recv().is_err(),
        "untrusted INVITE must not emit CallEvent::Incoming"
    );
}
