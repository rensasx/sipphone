//! A caller that wants to be sure that the phone rings (RFC 3262), and what it may ask meanwhile.

use std::time::Duration;

use super::super::fakes::uas::answer_sdp;
use super::*;

fn ringing(uas: &Uas) -> Vec<String> {
    let mut answers = uas.responses();
    answers.retain(|r| r.starts_with("SIP/2.0 180"));
    answers
}

#[tokio::test]
async fn a_reliable_180_is_repeated_until_its_prack() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas
        .invite_engine_with("sure", "Require: 100rel\r\nSupported: 100rel\r\n")
        .await;
    let (id, _) = next_call(&mut events).await;
    uas.until("the second 180", |u| ringing(u).len() >= 2).await;
    let first = ringing(&uas).remove(0);
    assert!(header(&first, "Require").is_some_and(|tags| tags.contains("100rel")));
    let number = header(&first, "RSeq").expect("RSeq").to_owned();
    for again in ringing(&uas) {
        assert_eq!(header(&again, "RSeq"), Some(number.as_str()));
    }

    let stray = "RAck: 0 1 INVITE\r\n";
    uas.request_with_body(("PRACK", 2), (&invite, &first), stray, "")
        .await;
    let answer = uas.answer_to("PRACK", 2).await;
    assert!(answer.starts_with("SIP/2.0 481"), "{answer}");
    let rack = format!("RAck: {number} 1 INVITE\r\n");
    uas.request_with_body(("PRACK", 3), (&invite, &first), &rack, "")
        .await;
    let answer = uas.answer_to("PRACK", 3).await;
    assert!(answer.starts_with("SIP/2.0 200"), "{answer}");

    let sent = ringing(&uas).len();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(ringing(&uas).len(), sent, "confirmed: no more of them");
    engine.answer(id, audio()).expect("queued");
    uas.accepted(1).await;
}

/// RFC 3311 section 5.2.
#[tokio::test]
async fn an_update_while_it_rings_is_answered() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("ringing").await;
    let (id, _) = next_call(&mut events).await;
    uas.until("the 180", |u| !ringing(u).is_empty()).await;
    let rings = ringing(&uas).remove(0);

    uas.request_with_body(("UPDATE", 2), (&invite, &rings), "", "")
        .await;
    let answer = uas.answer_to("UPDATE", 2).await;
    assert!(answer.starts_with("SIP/2.0 200"), "{answer}");

    let sdp = answer_sdp(uas.rtp_port());
    let typed = "Content-Type: application/sdp\r\n";
    uas.request_with_body(("UPDATE", 3), (&invite, &rings), typed, &sdp)
        .await;
    let answer = uas.answer_to("UPDATE", 3).await;
    assert!(answer.starts_with("SIP/2.0 500"), "{answer}");
    let later = header(&answer, "Retry-After").and_then(|secs| secs.parse::<u32>().ok());
    assert!(later.is_some_and(|secs| secs <= 10), "{answer}");

    engine.answer(id, audio()).expect("queued");
    uas.accepted(1).await;
}
