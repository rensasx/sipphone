//! BLF on the wire: lamps follow the NOTIFYs, and subscriptions live and end as RFC 6665 says.

use std::num::NonZeroU32;
use tokio::sync::mpsc::UnboundedReceiver;

use super::fakes::pbx::{FakePbx, Notify, TARGET, line};
use super::{Commands, LINE_ID, PASSWORD, SipClient, WAIT, client, header};
use crate::{Inbound, Presence, SipCommand, SipEvent, SipLine};

mod dialogs;
mod early_notify;
mod foreign_route;
mod inbound;
mod lists;

async fn next_blf(events: &mut UnboundedReceiver<SipEvent>) -> (Presence, Option<String>) {
    tokio::time::timeout(WAIT, async {
        while let Some(event) = events.recv().await {
            if let SipEvent::Blf {
                target,
                presence,
                note,
                ..
            } = event
            {
                assert_eq!(target, TARGET);
                return (presence, note);
            }
        }
        panic!("event stream ended");
    })
    .await
    .expect("timed out waiting for a BLF event")
}

#[tokio::test]
async fn lamp_follows_the_notifies_and_the_subscription_ends_with_expires_zero() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");

    // Wait for the 200 to be processed, then drive the lamp.
    tokio::time::timeout(WAIT, async {
        while pbx.dialog.lock().expect("dialog").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("subscription accepted");

    pbx.notify(Some("terminated"), None).await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Available);
    pbx.notify(Some("early"), None).await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Ringing);
    pbx.notify(Some("confirmed"), None).await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Busy);
    pbx.notify(None, None).await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Available);
    assert!(
        pbx.wait_answer(4)
            .await
            .iter()
            .all(|a| a.starts_with("SIP/2.0 200"))
    );

    // Auth: one challenge, then an authorized retry. Every SUBSCRIBE names the event package.
    let subscribes = pbx.subscribes();
    assert_eq!(subscribes.len(), 2, "challenge + authorized retry");
    assert!(header(&subscribes[0], "Authorization").is_none());
    assert!(header(&subscribes[1], "Authorization").is_some());
    assert!(subscribes[1].starts_with(&format!("SUBSCRIBE sip:{TARGET}")));

    // Stopping the watch unsubscribes and greys the lamp.
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[])
        .expect("queued");
    until("the unsubscribe", || {
        pbx.subscribes()
            .iter()
            .any(|r| header(r, "Expires") == Some("0"))
    })
    .await;
    // The engine sends nothing for a stopped watch: the shell greys the lamp itself.
    assert!(events.try_recv().is_err());
    let last = pbx.subscribes().pop().expect("unsubscribe sent");
    assert_eq!(header(&last, "Expires"), Some("0"));
    for request in pbx.subscribes() {
        assert_eq!(
            header(&request, "Event"),
            Some("dialog"),
            "RFC 6665: Event on every SUBSCRIBE"
        );
        assert_eq!(
            header(&request, "Accept"),
            Some("application/dialog-info+xml")
        );
        assert!(header(&request, "Expires").is_some());
        assert!(header(&request, "Contact").is_some());
    }
    assert!(last.contains("tag=pbx"), "refresh stays in the same dialog");
}

#[tokio::test]
async fn every_target_is_also_watched_through_the_presence_package() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, _events) = client("");
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");
    until("a presence SUBSCRIBE", || {
        !pbx.presence_subscribes().is_empty()
    })
    .await;
    let request = pbx.presence_subscribes().remove(0);
    assert_eq!(header(&request, "Accept"), Some("application/pidf+xml"));
    assert!(request.starts_with(&format!("SUBSCRIBE sip:{TARGET}")));
}

#[tokio::test]
async fn a_network_change_refreshes_the_lamps_in_the_same_dialog() {
    let pbx = FakePbx::start(PASSWORD).await;
    let line = line(&pbx, PASSWORD);
    // The line also subscribes to its mailbox; only the lamp counts here.
    let lamp = || {
        let mut requests = pbx.subscribes();
        requests.retain(|r| header(r, "Event") == Some("dialog"));
        requests
    };
    let (mut engine, _events) = client("");
    engine.register(&line).expect("queued");
    engine
        .watch_blf(&line, &[TARGET.to_owned()])
        .expect("queued");
    until("the subscription", || lamp().len() == 2).await;
    engine.send(SipCommand::NetworkChanged).expect("queued");
    until("the refresh", || lamp().len() > 2).await;
    let sent = lamp();
    assert_eq!(call_id_of(&sent[2]), call_id_of(&sent[1]));
    assert_ne!(header(&sent[2], "Expires"), Some("0"));
}

#[tokio::test]
async fn a_notify_for_an_unknown_subscription_is_refused_and_ignored() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");
    tokio::time::timeout(WAIT, async {
        while pbx.dialog.lock().expect("dialog").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("subscription accepted");

    pbx.notify(Some("confirmed"), Some("someone-elses-call-id"))
        .await;
    assert!(pbx.wait_answer(1).await[0].starts_with("SIP/2.0 481"));
    pbx.notify(Some("early"), None).await;
    assert_eq!(
        next_blf(&mut events).await.0,
        Presence::Ringing,
        "the foreign NOTIFY changed nothing"
    );
}

#[tokio::test]
async fn a_refused_subscription_reports_why_the_lamp_is_unknown() {
    let pbx = FakePbx::start("another-password").await;
    let (mut engine, mut events) = client("");
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");
    let (presence, note) = next_blf(&mut events).await;
    assert_eq!(presence, Presence::Unknown);
    assert!(note.expect("a reason").contains("403"));
}

#[tokio::test]
async fn a_notify_for_another_event_package_is_refused_with_489() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    engine
        .watch_blf(&line(&pbx, PASSWORD), &[TARGET.to_owned()])
        .expect("queued");
    tokio::time::timeout(WAIT, async {
        while pbx.dialog.lock().expect("dialog").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("subscription accepted");

    pbx.notify_event(Some("confirmed"), None, "Event: conference\r\n")
        .await;
    assert!(pbx.wait_answer(1).await[0].starts_with("SIP/2.0 489"));
    pbx.notify(Some("early"), None).await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Ringing);
}

const SHORT: std::time::Duration = std::time::Duration::from_millis(1500);

async fn started(pbx: &FakePbx, line: SipLine) -> (SipClient, UnboundedReceiver<SipEvent>) {
    let (mut engine, events) = client("");
    engine
        .watch_blf(&line, &[TARGET.to_owned()])
        .expect("queued");
    tokio::time::timeout(WAIT, async {
        while pbx.dialog.lock().expect("dialog").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("subscription accepted");
    (engine, events)
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(WAIT, async {
        while !ready() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

fn call_id_of(request: &str) -> String {
    header(request, "Call-ID").unwrap_or_default().to_owned()
}

#[tokio::test]
async fn later_requests_follow_the_remote_target_and_the_route_set() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").record_route = Some(format!("<sip:{};lr>", pbx.addr));
    let (mut engine, _events) = started(&pbx, line(&pbx, PASSWORD)).await;

    engine
        .watch_blf(&line(&pbx, PASSWORD), &[])
        .expect("queued");
    until("the unsubscribe", || {
        pbx.subscribes()
            .iter()
            .any(|r| header(r, "Expires") == Some("0"))
    })
    .await;
    let last = pbx.subscribes().pop().expect("unsubscribe");
    assert!(
        last.starts_with(&format!("SUBSCRIBE sip:pbx@{} SIP/2.0", pbx.addr)),
        "Request-URI is the Contact of the 2xx, got {}",
        last.lines().next().unwrap_or_default()
    );
    assert_eq!(
        header(&last, "Route"),
        Some(format!("<sip:{};lr>", pbx.addr).as_str())
    );
}

#[tokio::test]
async fn a_481_on_refresh_starts_a_new_dialog_at_once() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").grant_expires = Some(2);
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    pbx.knobs.lock().expect("knobs").fail_in_dialog = Some(481);

    // The refresh (after 3/4 of 2 s) is refused with 481, so a second dialog must open.
    let first = call_id_of(&pbx.subscribes()[0]);
    let authorized_in_a_new_dialog = || {
        pbx.subscribes()
            .into_iter()
            .find(|r| call_id_of(r) != first && header(r, "Authorization").is_some())
    };
    until("a second dialog", || authorized_in_a_new_dialog().is_some()).await;
    let fresh = authorized_in_a_new_dialog().expect("just seen");
    assert!(
        !header(&fresh, "To").unwrap_or_default().contains("tag="),
        "no To tag: it is a new dialog"
    );
    // The lamp is not greyed for a dialog that is replaced at once.
    assert!(events.try_recv().is_err());
}

/// RFC 6665 section 4.1.2.2: only 481 ends a subscription before its time.
#[tokio::test]
async fn a_refresh_without_an_answer_keeps_the_subscription() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    // What the library makes of a PBX that does not answer.
    pbx.knobs.lock().expect("knobs").fail_in_dialog = Some(408);
    pbx.notify_with(Notify {
        state: Some("early"),
        sub_state: "Subscription-State: active;expires=8\r\n",
        ..Notify::default()
    })
    .await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Ringing);
    until("the refresh", || {
        pbx.knobs.lock().expect("knobs").fail_in_dialog.is_none()
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    pbx.notify(Some("confirmed"), None).await;
    assert_eq!(next_blf(&mut events).await, (Presence::Busy, None));
}

#[tokio::test]
async fn a_423_is_answered_with_the_min_expires() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").min_expires = Some(120);
    let mut short = line(&pbx, PASSWORD);
    short.register_expires = NonZeroU32::new(30);
    let (_engine, _events) = started(&pbx, short).await;

    let accepted = pbx
        .subscribes()
        .into_iter()
        .rev()
        .find(|r| header(r, "Authorization").is_some() && header(r, "Expires") == Some("120"));
    assert!(accepted.is_some(), "the retry asks for the Min-Expires");
}

#[tokio::test]
async fn a_terminated_notify_follows_its_reason() {
    // rejected: the PBX refuses, so the engine must not subscribe again.
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    pbx.notify_with(Notify {
        sub_state: "Subscription-State: terminated;reason=rejected\r\n",
        ..Notify::default()
    })
    .await;
    let (presence, note) = next_blf(&mut events).await;
    assert_eq!(presence, Presence::Unknown);
    assert!(note.expect("a reason").contains("rejected"));
    tokio::time::sleep(SHORT).await;
    assert_eq!(
        pbx.subscribes().len(),
        2,
        "no new SUBSCRIBE after `rejected`"
    );

    // deactivated: subscribe again at once, in a new dialog.
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    let first = call_id_of(&pbx.subscribes()[0]);
    pbx.notify_with(Notify {
        sub_state: "Subscription-State: terminated;reason=deactivated\r\n",
        ..Notify::default()
    })
    .await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Unknown);
    until("a new SUBSCRIBE", || {
        pbx.subscribes().iter().any(|r| call_id_of(r) != first)
    })
    .await;
}

#[tokio::test]
async fn invalid_notifies_get_the_status_the_rfc_names() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;

    pbx.notify_with(Notify {
        sub_state: "",
        ..Notify::default()
    })
    .await;
    assert!(
        pbx.wait_answer(1).await[0].starts_with("SIP/2.0 400"),
        "no Subscription-State"
    );

    pbx.notify_with(Notify {
        state: Some("confirmed"),
        content_type: "application/pidf+xml",
        ..Notify::default()
    })
    .await;
    assert!(
        pbx.wait_answer(2).await[1].starts_with("SIP/2.0 415"),
        "unsupported body type"
    );

    // Versions: 5 is applied, a repeated 5 and an older 4 are answered but ignored.
    pbx.notify_with(Notify {
        state: Some("early"),
        version: Some(5),
        ..Notify::default()
    })
    .await;
    assert_eq!(next_blf(&mut events).await.0, Presence::Ringing);
    for stale in [5, 4] {
        pbx.notify_with(Notify {
            state: Some("confirmed"),
            version: Some(stale),
            ..Notify::default()
        })
        .await;
    }
    pbx.notify_with(Notify {
        state: Some("terminated"),
        version: Some(6),
        ..Notify::default()
    })
    .await;
    assert_eq!(
        next_blf(&mut events).await.0,
        Presence::Available,
        "stale versions changed nothing"
    );

    // A CSeq that does not grow is answered and ignored (RFC 6665 §4.1.2.3).
    pbx.notify_with(Notify {
        state: Some("confirmed"),
        version: Some(7),
        cseq: Some(1),
        ..Notify::default()
    })
    .await;
    tokio::time::sleep(SHORT).await;
    assert!(events.try_recv().is_err(), "an old CSeq changed nothing");
}

#[tokio::test]
async fn options_and_unknown_methods_advertise_what_is_allowed() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, _events) = started(&pbx, line(&pbx, PASSWORD)).await;
    let engine_addr = pbx
        .dialog
        .lock()
        .expect("dialog")
        .clone()
        .expect("dialog")
        .from;
    for (n, method) in ["OPTIONS", "MESSAGE"].into_iter().enumerate() {
        let message = format!(
            "{method} sip:alice@{engine_addr} SIP/2.0\r\nVia: SIP/2.0/UDP {pbx};branch=z9hG4bKopt{n}\r\nFrom: <sip:pbx@{pbx}>;tag=o{n}\r\nTo: <sip:alice@{engine_addr}>\r\nCall-ID: opt{n}\r\nCSeq: 1 {method}\r\nMax-Forwards: 70\r\nContent-Length: 0\r\n\r\n",
            pbx = pbx.addr
        );
        pbx.socket
            .send_to(message.as_bytes(), engine_addr)
            .await
            .expect("send");
    }
    let answers = pbx.wait_answer(2).await;
    assert!(answers[0].starts_with("SIP/2.0 200"));
    assert!(answers[0].contains("Allow-Events: dialog, presence, message-summary"));
    // RFC 3261 section 11.2.
    assert_eq!(header(&answers[0], "Accept"), Some("application/sdp"));
    let supported = header(&answers[0], "Supported").expect("Supported");
    assert!(supported.contains("100rel"), "{supported}");
    assert!(!supported.contains("timer"), "these tests switch it off");
    assert!(answers[1].starts_with("SIP/2.0 405"));
    assert!(
        answers[1]
            .contains("Allow: INVITE, ACK, CANCEL, BYE, UPDATE, PRACK, INFO, NOTIFY, OPTIONS"),
        "a 405 must carry Allow"
    );
}

#[tokio::test]
async fn a_pbx_given_by_host_name_is_reached_over_udp() {
    // A UDP socket can only be sent to an IP address, so the host name must be resolved first.
    // Every real PBX is configured by name; the other tests use the IP address directly.
    let pbx = FakePbx::start(PASSWORD).await;
    let mut named = line(&pbx, PASSWORD);
    named.domain = String::from("localhost");
    named.sip_server = named.domain.clone();
    let target = "1001@localhost";
    let (mut engine, mut events) = client("");
    engine
        .watch_blf(&named, &[target.to_owned()])
        .expect("queued");
    until("the subscription", || {
        pbx.dialog.lock().expect("dialog").is_some()
    })
    .await;

    pbx.notify(Some("confirmed"), None).await;
    let (presence, _) = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(SipEvent::Blf { presence, note, .. }) = events.recv().await {
                break (presence, note);
            }
        }
    })
    .await
    .expect("a BLF event");
    assert_eq!(presence, Presence::Busy);
}
