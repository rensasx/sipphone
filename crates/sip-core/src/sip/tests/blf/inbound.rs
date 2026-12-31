//! Whether the PBX gets through to the line, as its NOTIFYs and other requests show.

use super::*;

/// An engine that soon gives up waiting for the first NOTIFY.
pub(super) fn impatient_client() -> (SipClient, UnboundedReceiver<SipEvent>) {
    SipClient::start(crate::EngineConfig {
        notify_wait: std::time::Duration::from_millis(200),
        audio: crate::AudioBackend::Silent,
        ..crate::EngineConfig::default()
    })
    .expect("engine starts")
}

async fn next_inbound(events: &mut UnboundedReceiver<SipEvent>) -> Inbound {
    tokio::time::timeout(WAIT, async {
        loop {
            if let SipEvent::Inbound { line_id, inbound } =
                events.recv().await.expect("events open")
            {
                assert_eq!(line_id, LINE_ID);
                return inbound;
            }
        }
    })
    .await
    .expect("a report on the line")
}

#[tokio::test]
async fn a_pbx_that_accepts_but_never_notifies_makes_the_line_silent_until_it_does() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = impatient_client();
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");
    assert_eq!(next_inbound(&mut events).await, Inbound::Silent);

    pbx.notify(Some("confirmed"), None).await;
    assert_eq!(next_inbound(&mut events).await, Inbound::Confirmed);
    assert_eq!(next_blf(&mut events).await.0, Presence::Busy);
}

fn register(engine: &SipClient, pbx: &FakePbx) {
    engine
        .send(SipCommand::Register {
            line: line(pbx, PASSWORD),
        })
        .expect("queued");
}

#[tokio::test]
async fn a_line_without_a_mailbox_is_checked_with_its_own_extension() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").no_mailbox = true;
    let (engine, mut events) = impatient_client();
    register(&engine, &pbx);
    assert_eq!(next_inbound(&mut events).await, Inbound::Silent);
    let asked = pbx.subscribes().pop().expect("a SUBSCRIBE");
    assert_eq!(header(&asked, "Event"), Some("dialog"));
    assert!(asked.starts_with("SUBSCRIBE sip:alice@"), "{asked}");

    // The line connects anew, so what was known before is asked again.
    register(&engine, &pbx);
    assert_eq!(next_inbound(&mut events).await, Inbound::Checking);
    assert_eq!(next_inbound(&mut events).await, Inbound::Silent);
}

/// Nobody asked for a lamp of the line's own extension: whatever the PBX says about it proves only
/// that the way back is open.
#[tokio::test]
async fn the_check_with_the_own_extension_is_no_lamp() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").no_mailbox = true;
    let (engine, mut events) = impatient_client();
    register(&engine, &pbx);
    assert_eq!(next_inbound(&mut events).await, Inbound::Silent);
    pbx.notify(Some("confirmed"), None).await;
    pbx.notify_with(Notify {
        sub_state: "Subscription-State: terminated;reason=rejected\r\n",
        ..Notify::default()
    })
    .await;
    let answers = pbx.wait_answer(2).await;
    assert!(answers.iter().all(|a| a.starts_with("SIP/2.0 200")));
    // The task that hears of the end is another one than the one that answers.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let mut told = Vec::new();
    while let Ok(event) = events.try_recv() {
        told.push(event);
    }
    assert!(
        matches!(
            told.as_slice(),
            [SipEvent::Inbound {
                inbound: Inbound::Confirmed,
                ..
            }]
        ),
        "{told:?}"
    );
}

#[tokio::test]
async fn a_request_to_the_registered_contact_proves_that_the_pbx_gets_through() {
    only_requests_to_the_line_count(|pbx| {
        let requests = pbx.requests.lock().expect("requests");
        let mut registers = requests.iter().filter(|r| r.starts_with("REGISTER "));
        let contact = header(registers.next_back().expect("a REGISTER"), "Contact");
        let user = contact.and_then(|c| c.trim_start_matches("<sip:").split('@').next());
        user.expect("user").to_owned()
    })
    .await;
}

#[tokio::test]
async fn a_request_to_the_user_name_proves_that_the_pbx_gets_through() {
    only_requests_to_the_line_count(|_| String::from("alice")).await;
}

async fn only_requests_to_the_line_count(line_user: impl Fn(&FakePbx) -> String) {
    let pbx = FakePbx::start(PASSWORD).await;
    let (engine, mut events) = impatient_client();
    register(&engine, &pbx);
    assert_eq!(next_inbound(&mut events).await, Inbound::Silent);

    let dialog = pbx.dialog.lock().expect("dialog").clone();
    let engine_addr = dialog.expect("subscription accepted").from;
    let options = |user: &str, n: u32| {
        format!(
            "OPTIONS sip:{user}@{engine_addr} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bKopt{n}\r\nFrom: <sip:pbx@127.0.0.1>;tag=q\r\nTo: <sip:{user}@{engine_addr}>\r\nCall-ID: qualify{n}\r\nCSeq: 1 OPTIONS\r\nMax-Forwards: 70\r\nContent-Length: 0\r\n\r\n",
            pbx.addr
        )
    };
    let ours = line_user(&pbx);
    for (user, n) in [("somebody", 1), (ours.as_str(), 2)] {
        pbx.socket
            .send_to(options(user, n).as_bytes(), engine_addr)
            .await
            .expect("send OPTIONS");
        pbx.wait_answer(n as usize).await;
        let heard = events.try_recv();
        let confirmed = matches!(
            heard,
            Ok(SipEvent::Inbound {
                inbound: Inbound::Confirmed,
                ..
            })
        );
        assert_eq!(confirmed, user == ours, "{heard:?}");
    }
}
