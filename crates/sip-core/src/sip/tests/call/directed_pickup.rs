//! Picking up a call that rings at another extension, when the PBX does not say which call it is.

use super::*;

fn pick_up(engine: &mut SipClient, line: SipLine) -> u64 {
    let call_id = engine.next_call_id();
    engine
        .send(SipCommand::PickupBlf {
            call_id,
            line,
            target: String::from("1002"),
            audio: audio(),
        })
        .expect("queued");
    call_id
}

#[tokio::test]
async fn the_pickup_code_is_dialed_before_the_extension() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    pick_up(&mut engine, line_for(&uas));
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert!(invite.starts_with("INVITE sip:**1002@"), "{invite}");
    assert!(header(&invite, "Replaces").is_none());
}

#[tokio::test]
async fn without_a_pickup_code_the_ringing_phone_is_not_called_instead() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    line.pickup_prefix = String::new();
    let id = pick_up(&mut engine, line);
    let (ended, event) = next_call(&mut events).await;
    assert_eq!(ended, id);
    assert!(
        matches!(&event, CallEvent::Ended(CallEnd::Failed(why)) if why.contains("no pickup code")),
        "{event:?}"
    );
    assert!(uas.requests("INVITE").is_empty());
}
