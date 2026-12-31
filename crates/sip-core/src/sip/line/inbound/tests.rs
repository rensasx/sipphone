//! What is known of the way back from the PBX, and which news of it goes out.

use tokio::sync::mpsc::UnboundedReceiver;

use super::super::tests::{LINE, OTHER, ip, params, table};
use super::*;

fn begun() -> (LineTable, UnboundedReceiver<SipEvent>) {
    let (table, _, news) = table();
    table.check_way_back(LINE);
    (table, news)
}

/// Everything told so far.
fn told(news: &mut UnboundedReceiver<SipEvent>) -> Vec<(LineId, Inbound)> {
    std::iter::from_fn(|| news.try_recv().ok())
        .map(|event| match event {
            SipEvent::Inbound { line_id, inbound } => (line_id, inbound),
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

#[test]
fn a_line_that_begins_is_being_checked_and_that_is_no_news() {
    let (table, mut news) = begun();
    assert!(told(&mut news).is_empty());
    assert!(!table.is_silent(LINE));
}

#[test]
fn each_change_is_told_once() {
    let (table, mut news) = begun();
    table.heard(LINE);
    table.heard(LINE);
    assert_eq!(told(&mut news), [(LINE, Inbound::Confirmed)]);
    table.missed(LINE);
    table.missed(LINE);
    assert_eq!(told(&mut news), [(LINE, Inbound::Silent)]);
    assert!(table.is_silent(LINE) && !table.is_silent(OTHER));
    table.heard(LINE);
    assert_eq!(told(&mut news), [(LINE, Inbound::Confirmed)]);
}

#[test]
fn a_new_way_to_the_server_is_checked_anew() {
    let (table, mut news) = begun();
    let before = Instant::now();
    table.heard(LINE);
    assert!(table.was_heard_since(LINE, before));
    told(&mut news);
    table.check_way_back(LINE);
    assert_eq!(told(&mut news), [(LINE, Inbound::Checking)]);
    assert!(!table.was_heard_since(LINE, before), "that was the old way");
}

#[test]
fn only_what_came_after_the_question_answers_it() {
    let (table, _news) = begun();
    let before = Instant::now();
    table.heard(LINE);
    let after = Instant::now() + std::time::Duration::from_millis(1);
    assert!(table.was_heard_since(LINE, before));
    assert!(!table.was_heard_since(LINE, after));
    assert!(!table.was_heard_since(OTHER, before));
}

#[test]
fn a_pbx_without_anything_to_check_with_does_not_undo_what_is_known() {
    let (table, mut news) = begun();
    table.cannot_check(LINE);
    assert_eq!(told(&mut news), [(LINE, Inbound::Unverified)]);
    for known in [LineTable::heard, LineTable::missed] {
        known(&table, LINE);
        told(&mut news);
        table.cannot_check(LINE);
        assert!(told(&mut news).is_empty());
    }
}

#[test]
fn a_line_that_is_forgotten_is_not_silent_any_more() {
    let (table, mut news) = begun();
    table.missed(LINE);
    told(&mut news);
    table.stopped(LINE);
    assert!(!table.is_silent(LINE));
    assert!(told(&mut news).is_empty());
}

#[test]
fn a_request_counts_when_it_names_the_line_and_comes_from_its_pbx() {
    let (table, _, mut news) = table();
    table.starts(params(LINE, "alice"));
    table.starts(params(OTHER, "bob"));
    table.trust(LINE, ip(1));
    table.trust(OTHER, ip(2));

    table.heard_from(ip(1), "carol");
    table.heard_from(ip(2), "alice");
    table.heard_from(ip(3), &table.contact_user(LINE));
    assert!(told(&mut news).is_empty(), "nobody it can count for");

    table.heard_from(ip(1), "alice");
    assert_eq!(told(&mut news), [(LINE, Inbound::Confirmed)]);
    table.heard_from(ip(2), &table.contact_user(OTHER));
    assert_eq!(told(&mut news), [(OTHER, Inbound::Confirmed)]);
}

#[test]
fn a_late_request_does_not_bring_a_stopped_line_back() {
    let (table, _, mut news) = table();
    table.starts(params(LINE, "alice"));
    table.trust(LINE, ip(1));
    table.stopped(LINE);
    table.heard_from(ip(1), "alice");
    assert!(told(&mut news).is_empty());
}
