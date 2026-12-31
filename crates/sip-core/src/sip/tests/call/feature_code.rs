//! Codes that change a setting of the PBX.

use super::*;
use crate::SrtpMode;
use crate::sip::tests::WAIT;

/// How the next code went. Nothing else may show up: it is no call of the user.
async fn next_outcome(events: &mut UnboundedReceiver<SipEvent>) -> (String, Result<(), String>) {
    let outcome = async {
        loop {
            match events.recv().await.expect("events open") {
                SipEvent::FeatureCode { code, outcome, .. } => return (code, outcome),
                event @ (SipEvent::Call { .. } | SipEvent::Calls(_)) => panic!("{event:?}"),
                _ => {}
            }
        }
    };
    tokio::time::timeout(WAIT, outcome).await.expect("an end")
}

fn dial(engine: &SipClient, line: SipLine, code: &str) {
    let code = String::from(code);
    let command = SipCommand::DialFeatureCode { line, code };
    engine.send(command).expect("queued");
}

#[tokio::test]
async fn a_code_is_dialed_without_a_call_and_the_pbx_hangs_up() {
    let uas = Uas::start(Answer::Accept).await;
    let (engine, mut events) = client("");
    let mut line = line_for(&uas);
    line.ice_enabled = true;
    dial(&engine, line, "*78");
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert!(invite.starts_with("INVITE sip:*78@"), "{invite}");
    assert!(!invite.contains("candidate"), "{invite}");

    let tagged = |line: &str| match line.strip_prefix("To: ") {
        Some(to) => format!("To: {to};tag=uas1"),
        None => line.to_owned(),
    };
    let ok: Vec<String> = invite.lines().map(tagged).collect();
    uas.send_in_dialog("BYE", &ok.join("\r\n"), true).await;
    let done = (String::from("*78"), Ok(()));
    assert_eq!(next_outcome(&mut events).await, done);
    assert!(uas.requests("BYE").is_empty(), "it was not us");
}

#[tokio::test]
async fn a_code_that_the_pbx_does_not_take_is_reported() {
    let uas = Uas::start(Answer::Busy).await;
    let (engine, mut events) = client("");
    dial(&engine, line_for(&uas), "*79");
    let (code, outcome) = next_outcome(&mut events).await;
    assert_eq!(code, "*79");
    assert!(outcome.expect_err("refused").contains("486"));

    let mut unusable = line_for(&uas);
    unusable.sip_server = String::from("not a server");
    dial(&engine, unusable, "*79");
    assert!(next_outcome(&mut events).await.1.is_err());
}

/// The code says nothing worth hiding, but the PBX may want every call encrypted.
#[tokio::test]
async fn an_encrypted_line_offers_its_keys_for_a_code_too() {
    let uas = Uas::start(Answer::AcceptEncrypted).await;
    let (engine, _events) = client("");
    let mut line = line_for(&uas);
    line.srtp = SrtpMode::Mandatory;
    dial(&engine, line, "*78");
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert!(invite.contains("a=crypto:"), "{invite}");
}
