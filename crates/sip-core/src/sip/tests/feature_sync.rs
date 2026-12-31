//! Do Not Disturb in step with the PBX (`as-feature-event`), on the wire.

use tokio::sync::mpsc::UnboundedReceiver;

use super::fakes::pbx::{FakePbx, Notify, line};
use super::{Commands, LINE_ID, PASSWORD, SipClient, WAIT, client, header};
use crate::{NoPbxDnd, SipCommand, SipEvent, SipLine};

const EVENT: &str = "as-feature-event";
const DOCUMENT: &str = "application/x-as-feature-event+xml";

/// Told apart from the answers to a challenge and from repeated datagrams: with a login, once each.
fn asked(pbx: &FakePbx) -> Vec<String> {
    let mut all = pbx.subscribes();
    all.retain(|r| header(r, "Event") == Some(EVENT) && header(r, "Authorization").is_some());
    all.dedup_by_key(|r| header(r, "CSeq").map(str::to_owned));
    all
}

fn wish_in(request: &str) -> Option<bool> {
    let (_, body) = request.split_once("\r\n\r\n")?;
    if body.is_empty() {
        return None;
    }
    assert_eq!(header(request, "Content-Type"), Some(DOCUMENT));
    assert!(body.contains("<SetDoNotDisturb ") && body.contains("<device>alice</device>"));
    Some(body.contains("<doNotDisturbOn>true</doNotDisturbOn>"))
}

fn document(on: bool) -> String {
    format!(
        "<?xml version=\"1.0\"?><DoNotDisturbEvent \
         xmlns=\"http://www.ecma-international.org/standards/ecma-323/csta/ed3\">\
         <device>1</device><doNotDisturbOn>{on}</doNotDisturbOn></DoNotDisturbEvent>"
    )
}

async fn notify(pbx: &FakePbx, content_type: &str, body: &str) {
    let notify = Notify {
        event: "Event: as-feature-event\r\n",
        content_type,
        body: Some(body),
        ..Notify::default()
    };
    pbx.notify_with(notify).await;
}

async fn until(what: &str, pbx: &FakePbx, ready: impl Fn(&[String]) -> bool) -> Vec<String> {
    let wait = async {
        loop {
            let asked = asked(pbx);
            // The dialog is there as soon as the answer is sent.
            if ready(&asked) && pbx.dialog.lock().expect("dialog").is_some() {
                return asked;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let found = tokio::time::timeout(WAIT, wait).await;
    found.unwrap_or_else(|_| panic!("timed out waiting for {what}: {:#?}", pbx.subscribes()))
}

async fn next_state(events: &mut UnboundedReceiver<SipEvent>) -> Result<bool, NoPbxDnd> {
    let wait = async {
        loop {
            if let SipEvent::PbxDnd { line_id, state } = events.recv().await.expect("an event") {
                assert_eq!(line_id, LINE_ID);
                return state;
            }
        }
    };
    tokio::time::timeout(WAIT, wait).await.expect("a state")
}

fn set(engine: &mut SipClient, on: bool) {
    let line_id = LINE_ID;
    let command = SipCommand::SetPbxDnd { line_id, on };
    engine.send(command).expect("queued");
}

/// A PBX that knows this package alone, and a line that uses it.
async fn in_step() -> (FakePbx, SipLine) {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").only = Some(EVENT);
    let mut line = line(&pbx, PASSWORD);
    line.dnd.sync = true;
    (pbx, line)
}

#[tokio::test]
async fn what_changes_on_one_side_is_told_to_the_other() {
    let (pbx, line) = in_step().await;
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    let first = until("the subscription", &pbx, |asked| !asked.is_empty()).await;
    assert!(first[0].starts_with("SUBSCRIBE sip:alice@"));
    let accept = "application/x-as-feature-event+xml, multipart/mixed";
    assert_eq!(header(&first[0], "Accept"), Some(accept));
    assert_eq!(wish_in(&first[0]), None, "it asks for the whole state");

    let part = |body: &str| format!("--Parts\r\nContent-Type:{DOCUMENT}\r\n\r\n{body}\r\n");
    let forwarding = part("<ForwardingEvent><forwardStatus>true</forwardStatus></ForwardingEvent>");
    let all = format!("{forwarding}{}--Parts--\r\n", part(&document(true)));
    notify(&pbx, "multipart/mixed; boundary=Parts", &all).await;
    assert_eq!(next_state(&mut events).await, Ok(true));

    set(&mut engine, false);
    let asked = until("the wish", &pbx, |asked| asked.len() == 2).await;
    assert_eq!(wish_in(&asked[1]), Some(false));
    assert_eq!(header(&asked[1], "Call-ID"), header(&asked[0], "Call-ID"));
    notify(&pbx, DOCUMENT, &document(false)).await;
    assert_eq!(next_state(&mut events).await, Ok(false));

    // Told once: the next SUBSCRIBE only keeps the subscription.
    engine.send(SipCommand::NetworkChanged).expect("queued");
    let asked = until("a refresh", &pbx, |asked| asked.len() == 3).await;
    assert_eq!(wish_in(&asked[2]), None);
    let answers = pbx.wait_answer(2).await;
    assert!(answers.iter().all(|a| a.starts_with("SIP/2.0 200")));
}

#[tokio::test]
async fn a_wish_from_before_the_registration_goes_out_with_the_subscription() {
    let (pbx, line) = in_step().await;
    let (mut engine, mut events) = client("");
    set(&mut engine, true);
    engine.register(&line).expect("queued");
    let asked = until("the subscription", &pbx, |asked| !asked.is_empty()).await;
    assert_eq!(wish_in(&asked[0]), Some(true));

    // An empty answer: the user has no such feature.
    notify(&pbx, DOCUMENT, "").await;
    let state = next_state(&mut events).await;
    assert!(matches!(state, Err(NoPbxDnd::NotOffered(_))));
}

#[tokio::test]
async fn a_wish_that_is_refused_is_told_and_not_repeated() {
    let (pbx, line) = in_step().await;
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    until("the subscription", &pbx, |asked| !asked.is_empty()).await;
    pbx.knobs.lock().expect("knobs").fail_in_dialog = Some(400);
    set(&mut engine, true);
    let state = next_state(&mut events).await;
    assert!(matches!(state, Err(NoPbxDnd::Refused(why)) if why.contains("400")));
    set(&mut engine, false);
    let last = |asked: &[String]| asked.last().and_then(|last| wish_in(last)) == Some(false);
    until("the next wish", &pbx, last).await;
}

#[tokio::test]
async fn a_pbx_without_it_is_asked_once_and_a_line_that_does_not_want_it_never_asks() {
    let (pbx, mut line) = in_step().await;
    pbx.knobs.lock().expect("knobs").only = Some("nothing");
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    let state = next_state(&mut events).await;
    assert!(matches!(state, Err(NoPbxDnd::NotOffered(why)) if why.contains("489")));

    let of_us = || {
        let all = pbx.subscribes();
        let of_us = all.iter().filter(|r| header(r, "Event") == Some(EVENT));
        of_us.count()
    };
    assert_eq!(of_us(), 1);
    line.dnd.sync = false;
    engine.register(&line).expect("queued");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(of_us(), 1);
}
