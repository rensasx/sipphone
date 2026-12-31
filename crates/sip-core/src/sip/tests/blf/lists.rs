//! Lists of the PBX (RFC 4662): one subscription for all extensions, or for all parking places.

use std::time::Duration;

use super::inbound::impatient_client;
use super::*;
use crate::{ListMember, ListUpdate, PbxList};

const LIST_TYPE: &str = "multipart/related;type=\"application/rlmi+xml\";boundary=\"Bound\"";

/// Long enough for a request that must not come.
const QUIET: Duration = Duration::from_millis(300);

/// A list NOTIFY body; every member has a dialog state.
fn body(version: u32, full: bool, members: &[(&str, &str)]) -> String {
    let (mut index, mut parts) = (String::new(), String::new());
    for (user, state) in members {
        index.push_str(&format!(
            "<resource uri=\"sip:{user}@pbx.example\"><name>{user}</name><instance id=\"i\" state=\"active\" cid=\"{user}@cid\"/></resource>"
        ));
        parts.push_str(&format!(
            "--Bound\r\nContent-ID: <{user}@cid>\r\nContent-Type: application/dialog-info+xml\r\n\r\n<dialog-info version=\"{version}\" state=\"full\"><dialog id=\"{user}\"><state>{state}</state></dialog></dialog-info>\r\n"
        ));
    }
    format!(
        "--Bound\r\nContent-Type: application/rlmi+xml\r\n\r\n<list xmlns=\"urn:ietf:params:xml:ns:rlmi\" uri=\"sip:parking@pbx.example\" version=\"{version}\" fullState=\"{full}\">{index}</list>\r\n{parts}--Bound--\r\n"
    )
}

async fn next_update(events: &mut UnboundedReceiver<SipEvent>) -> (PbxList, ListUpdate) {
    tokio::time::timeout(WAIT, async {
        while let Some(event) = events.recv().await {
            if let SipEvent::List { list, update, .. } = event {
                return (list, update);
            }
        }
        panic!("event stream ended");
    })
    .await
    .expect("timed out waiting for a list")
}

fn follow(engine: &mut SipClient, pbx: &FakePbx, lists: &[PbxList]) {
    engine
        .send(SipCommand::WatchLists {
            line: line(pbx, PASSWORD),
            lists: lists.to_vec(),
        })
        .expect("queued");
}

async fn accepted(pbx: &FakePbx) {
    until("an accepted subscription", || {
        pbx.dialog.lock().expect("dialog").is_some()
    })
    .await;
}

async fn send_list(pbx: &FakePbx, version: u32, full: bool, members: &[(&str, &str)]) {
    pbx.notify_with(Notify {
        content_type: LIST_TYPE,
        body: Some(&body(version, full, members)),
        ..Notify::default()
    })
    .await;
}

fn place(number: &str, presence: Presence) -> ListMember {
    ListMember {
        number: number.to_owned(),
        name: Some(number.to_owned()),
        presence: Some(presence),
        reach: None,
        status: None,
    }
}

#[tokio::test]
async fn one_subscription_tells_every_parking_place_and_then_the_changes() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    accepted(&pbx).await;

    let request = pbx.subscribes().pop().expect("a SUBSCRIBE");
    assert!(request.starts_with("SUBSCRIBE sip:parking@127.0.0.1"));
    assert_eq!(header(&request, "Event"), Some("dialog"));
    assert_eq!(header(&request, "Supported"), Some("eventlist"));
    let accept = header(&request, "Accept").expect("Accept");
    for kind in [
        "application/dialog-info+xml",
        "application/rlmi+xml",
        "multipart/related",
    ] {
        assert!(accept.contains(kind), "{accept}");
    }

    send_list(
        &pbx,
        0,
        true,
        &[("701", "confirmed"), ("702", "terminated")],
    )
    .await;
    let all = ListUpdate::Members {
        full: true,
        members: vec![
            place("701", Presence::Busy),
            place("702", Presence::Available),
        ],
    };
    assert_eq!(next_update(&mut events).await, (PbxList::Parking, all));

    send_list(&pbx, 1, false, &[("701", "terminated")]).await;
    let change = ListUpdate::Members {
        full: false,
        members: vec![place("701", Presence::Available)],
    };
    assert_eq!(next_update(&mut events).await, (PbxList::Parking, change));
    let answers = pbx.wait_answer(2).await;
    assert!(answers.iter().all(|a| a.starts_with("SIP/2.0 200")));

    // Not wanted any more: the PBX is told.
    follow(&mut engine, &pbx, &[]);
    until("the unsubscribe", || {
        pbx.subscribes()
            .iter()
            .any(|r| header(r, "Expires") == Some("0"))
    })
    .await;
}

#[tokio::test]
async fn a_lost_change_makes_the_engine_ask_for_the_whole_list_once() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    accepted(&pbx).await;
    send_list(&pbx, 0, true, &[("701", "terminated")]).await;
    next_update(&mut events).await;
    // A refresh in the dialog carries the tag of the PBX in To.
    let refreshes = || {
        pbx.subscribes()
            .iter()
            .filter(|r| header(r, "To").is_some_and(|to| to.contains("tag=pbx")))
            .filter(|r| header(r, "Authorization").is_some())
            .count()
    };
    let before = refreshes();

    // A PBX that counts wrongly every time must not make it ask every time.
    for version in [5, 9, 14] {
        send_list(&pbx, version, false, &[("701", "confirmed")]).await;
        next_update(&mut events).await;
    }
    until("a refresh", || refreshes() > before).await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(refreshes(), before + 1);

    // An old one changes nothing.
    send_list(&pbx, 9, false, &[("701", "terminated")]).await;
    pbx.wait_answer(5).await;
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn a_pbx_without_the_list_is_reported_and_not_asked_in_a_loop() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").refuse_new = Some(404);
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    let update = next_update(&mut events).await;
    assert_eq!(update, (PbxList::Parking, ListUpdate::Unavailable));
    let asked = pbx.subscribes().len();
    tokio::time::sleep(QUIET).await;
    assert_eq!(pbx.subscribes().len(), asked);
}

#[tokio::test]
async fn an_answer_that_is_no_list_counts_as_no_list() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    accepted(&pbx).await;
    // The PBX took "parking" for an extension.
    pbx.notify(Some("terminated"), None).await;
    let update = next_update(&mut events).await;
    assert_eq!(update, (PbxList::Parking, ListUpdate::Unavailable));
}

#[tokio::test]
async fn reachability_is_looked_for_under_both_names() {
    // This fake PBX refuses the presence package.
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Extensions]);
    let update = next_update(&mut events).await;
    assert_eq!(update, (PbxList::Extensions, ListUpdate::WithoutPresence));
    let asked: Vec<String> = pbx
        .presence_subscribes()
        .iter()
        .filter_map(|r| r.split(['@', ' ']).nth(1).map(str::to_owned))
        .collect();
    assert_eq!(asked, ["sip:blf", "sip:blf-presence"]);
}

/// RFC 3261 section 18.1.1: a message may fill a whole UDP datagram.
#[tokio::test]
async fn a_list_longer_than_eight_kib_arrives_over_udp() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = client("");
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    accepted(&pbx).await;

    let asked = pbx.subscribes().len();
    // Not much longer: macOS sends 9216 bytes at most.
    let numbers: Vec<String> = (701..=729).map(|n| n.to_string()).collect();
    let members: Vec<(&str, &str)> = numbers.iter().map(|n| (n.as_str(), "confirmed")).collect();
    let length = body(0, true, &members).len();
    assert!((8192..8700).contains(&length), "{length}");
    send_list(&pbx, 0, true, &members).await;
    let (_, update) = next_update(&mut events).await;
    let ListUpdate::Members { full, members } = update else {
        panic!("the list must come: {update:?}");
    };
    assert!(full);
    assert_eq!(members.len(), numbers.len());

    // A short one after it takes the usual way, and both are answered.
    send_list(&pbx, 1, false, &[("701", "terminated")]).await;
    let change = ListUpdate::Members {
        full: false,
        members: vec![place("701", Presence::Available)],
    };
    assert_eq!(next_update(&mut events).await, (PbxList::Parking, change));
    let answers = pbx.wait_answer(2).await;
    assert!(answers.iter().all(|a| a.starts_with("SIP/2.0 200")));
    assert_eq!(pbx.subscribes().len(), asked, "it is not asked for again");
}

#[tokio::test]
async fn a_list_that_does_not_come_over_udp_is_asked_for_over_tcp() {
    // The network drops what does not fit one packet: no NOTIFY comes over UDP.
    let numbers: Vec<String> = (701..=740).map(|n| n.to_string()).collect();
    let members: Vec<(&str, &str)> = numbers.iter().map(|n| (n.as_str(), "confirmed")).collect();
    let long = body(0, true, &members);
    let pbx = loop {
        let pbx = FakePbx::start(PASSWORD).await;
        let served = pbx.serve_tcp(PASSWORD, LIST_TYPE, long.clone()).await;
        if served.is_ok() {
            break pbx;
        }
    };

    let (mut engine, mut events) = impatient_client();
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    let (list, update) = next_update(&mut events).await;
    assert_eq!(list, PbxList::Parking);
    let ListUpdate::Members { full, members } = update else {
        panic!("the list must come: {update:?}");
    };
    assert!(full);
    assert_eq!(members.len(), numbers.len());
    let last = pbx.subscribes().pop().expect("a SUBSCRIBE");
    assert!(last.contains("SIP/2.0/TCP"), "{last}");
    let contact = header(&last, "Contact").expect("Contact");
    assert!(contact.to_ascii_lowercase().contains("transport=tcp"));
}

#[tokio::test]
async fn a_list_that_comes_neither_way_is_reported_as_missing() {
    // It accepts over UDP and stays silent, and has no TCP.
    let pbx = FakePbx::start(PASSWORD).await;
    let (mut engine, mut events) = impatient_client();
    follow(&mut engine, &pbx, &[PbxList::Parking]);
    let update = next_update(&mut events).await;
    assert_eq!(update, (PbxList::Parking, ListUpdate::Unavailable));
    let asked = pbx.subscribes().len();
    tokio::time::sleep(QUIET).await;
    assert_eq!(pbx.subscribes().len(), asked, "not in a loop");
}
