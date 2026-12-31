//! RFC 4235 section 4.3.

use super::*;

const HELD: &str = "<local><target uri=\"sip:1@pbx\"><param pname=\"+sip.rendering\" pval=\"no\"/></target></local>";
const NOT_HELD: &str = "<local><target uri=\"sip:1@pbx\"/></local>";

/// A document with dialogs of this id, state and content.
fn info(version: u32, kind: &str, dialogs: &[(&str, &str, &str)]) -> DialogInfo {
    let dialogs: String = dialogs
        .iter()
        .map(|(id, state, more)| {
            format!("<dialog id=\"{id}\" call-id=\"{id}\" local-tag=\"l\" remote-tag=\"r\"><state>{state}</state>{more}</dialog>")
        })
        .collect();
    let body =
        format!("<dialog-info version=\"{version}\" state=\"{kind}\">{dialogs}</dialog-info>");
    DialogInfo::parse(&body).expect("a document")
}

fn known(dialogs: &[(&str, &str, &str)]) -> Dialogs {
    let mut known = Dialogs::default();
    assert!(known.apply(info(0, "full", dialogs)));
    known
}

#[test]
fn a_call_that_a_partial_document_does_not_name_goes_on() {
    let mut calls = known(&[("a", "confirmed", ""), ("b", "early", "")]);
    assert_eq!(calls.presence(), Presence::Busy);
    assert!(calls.apply(info(1, "partial", &[("b", "terminated", "")])));
    assert_eq!(calls.presence(), Presence::Busy);
    assert!(calls.apply(info(2, "partial", &[("c", "early", "")])));
    assert_eq!(calls.presence(), Presence::Busy);
    assert!(calls.apply(info(3, "partial", &[("a", "terminated", "")])));
    assert_eq!(calls.presence(), Presence::Ringing);
    assert_eq!(calls.pickup().as_deref(), Some("c;to-tag=l;from-tag=r"));
    assert!(calls.apply(info(4, "partial", &[("c", "terminated", "")])));
    assert_eq!(calls.presence(), Presence::Available);
    assert_eq!(calls.pickup(), None);
}

#[test]
fn a_full_document_takes_the_place_of_all_that_was_known() {
    let mut calls = known(&[("a", "confirmed", HELD), ("b", "early", "")]);
    assert!(calls.apply(info(1, "full", &[("b", "early", "")])));
    assert_eq!(calls.presence(), Presence::Ringing);
    assert!(calls.apply(info(2, "full", &[])));
    assert_eq!(calls.presence(), Presence::Available);
}

/// Section 4.1.6.2: a target that is not repeated is the same as before.
#[test]
fn a_hold_lasts_until_the_document_says_otherwise() {
    let mut calls = known(&[("a", "confirmed", HELD)]);
    assert_eq!(calls.presence(), Presence::OnHold);
    assert!(calls.apply(info(1, "partial", &[("a", "confirmed", "")])));
    assert_eq!(calls.presence(), Presence::OnHold);
    assert!(calls.apply(info(2, "partial", &[("a", "confirmed", NOT_HELD)])));
    assert_eq!(calls.presence(), Presence::Busy);
    // A full document stands for itself: Asterisk ends a hold by saying nothing of it.
    assert!(calls.apply(info(3, "full", &[("a", "confirmed", HELD)])));
    assert!(calls.apply(info(4, "full", &[("a", "confirmed", "")])));
    assert_eq!(calls.presence(), Presence::Busy);
}

#[test]
fn after_a_gap_only_the_full_state_is_right() {
    let mut calls = known(&[("a", "confirmed", "")]);
    assert!(!calls.apply(info(2, "partial", &[("b", "early", "")])));
    assert_eq!(
        calls.presence(),
        Presence::Busy,
        "it is taken over all the same"
    );
    assert!(calls.apply(info(3, "partial", &[])));
    assert!(
        calls.apply(info(7, "full", &[])),
        "nothing is missing in a full one"
    );
    let mut nothing = Dialogs::default();
    assert!(
        !nothing.apply(info(0, "partial", &[])),
        "the first one has to be full"
    );
    let mut last = known(&[]);
    assert!(last.apply(info(u32::MAX, "full", &[])));
    assert!(!last.apply(info(0, "partial", &[])));
}

#[test]
fn an_older_document_or_the_same_one_is_stale() {
    let mut calls = known(&[]);
    assert!(calls.apply(info(5, "full", &[])));
    assert!(calls.is_stale(&info(4, "full", &[])));
    assert!(calls.is_stale(&info(5, "full", &[])));
    assert!(!calls.is_stale(&info(6, "full", &[])));
    assert!(!Dialogs::default().is_stale(&info(0, "full", &[])));
}

/// Whoever is in a call of their own does not show as somebody whose call can be taken.
#[test]
fn the_busiest_call_counts() {
    let state = |dialogs: &[(&str, &str, &str)]| known(dialogs).presence();
    let (held, rings) = (("a", "confirmed", HELD), ("b", "early", ""));
    let (calls, talks) = (("c", "trying", ""), ("d", "confirmed", ""));
    assert_eq!(state(&[rings, held]), Presence::OnHold);
    assert_eq!(state(&[held, calls, rings]), Presence::Calling);
    assert_eq!(state(&[calls, talks, held]), Presence::Busy);
}
