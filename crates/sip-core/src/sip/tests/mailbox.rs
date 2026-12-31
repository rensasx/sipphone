//! When a line asks for the state of its mailbox: once for each registration it starts, not for each
//! REGISTER it sends.

use std::collections::BTreeSet;

use super::fakes::uas::{Answer, Uas, line_for, registered_as};
use super::{client, header};

/// The SUBSCRIBEs for the mailbox so far: Call-ID, CSeq and who asks. A repeated datagram counts once.
fn subscriptions(uas: &Uas, ends: bool) -> BTreeSet<[String; 3]> {
    let requests = uas.requests("SUBSCRIBE");
    let of_the_mailbox = requests.iter().filter(|r| {
        header(r, "Event") == Some("message-summary") && (header(r, "Expires") == Some("0")) == ends
    });
    let value = |r: &str, name: &str| header(r, name).expect(name).to_owned();
    of_the_mailbox
        .map(|r| {
            let from = value(r, "From");
            let user = from.split(['@', ':']).nth(1).expect("a user").to_owned();
            [value(r, "Call-ID"), value(r, "CSeq"), user]
        })
        .collect()
}

fn users(uas: &Uas, ends: bool) -> Vec<String> {
    let found = subscriptions(uas, ends);
    found.into_iter().map(|[.., user]| user).collect()
}

#[tokio::test]
async fn the_mailbox_is_asked_for_once_per_registration() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    uas.grants(1);
    registered_as(&line_for(&uas), &mut engine, &mut events).await;
    // Each may be sent twice, because of the challenge.
    uas.until("two refreshes", |u| u.requests("REGISTER").len() >= 6)
        .await;
    assert_eq!(users(&uas, false), ["alice"]);
    assert!(users(&uas, true).is_empty());
}

#[tokio::test]
async fn a_line_with_another_user_leaves_the_old_mailbox_and_asks_for_the_new_one() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    registered_as(&line, &mut engine, &mut events).await;
    uas.until("the mailbox", |u| !subscriptions(u, false).is_empty())
        .await;

    line.username = String::from("bob");
    registered_as(&line, &mut engine, &mut events).await;
    uas.until("the new mailbox", |u| {
        users(u, false).contains(&String::from("bob"))
    })
    .await;
    uas.until("the end of the old one", |u| {
        !subscriptions(u, true).is_empty()
    })
    .await;
    assert_eq!(users(&uas, true), ["alice"]);
    assert_eq!(subscriptions(&uas, false).len(), 2);
}
