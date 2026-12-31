//! The calls of a conference.

use super::*;

/// The calls that are in the conference and not on hold.
fn conferring(phone: &Phone) -> Vec<u64> {
    let calls = phone.state().calls;
    let joined = calls.iter().filter(|call| call.conference && !call.held);
    joined.map(|call| call.call_id).collect()
}

#[test]
fn a_conference_joins_the_calls_on_hold_up_to_the_limit() {
    let phone = Phone::new();
    let _first = phone.talking(1);
    assert!(!phone.state().can_join, "there is nobody to join");
    let _others = [phone.talking(2), phone.talking(3), phone.talking(4)];
    assert!(phone.state().can_join);
    phone.act(4, Action::Conference);
    assert_eq!(conferring(&phone), [2, 3, 4], "those used last");
    assert!(phone.held(1) && !phone.state().can_join, "it is full");
    assert_eq!(phone.state().current, Some(4));
}

#[test]
fn a_conference_is_held_resumed_and_muted_as_one() {
    let phone = Phone::new();
    let _calls = [phone.talking(1), phone.talking(2)];
    phone.act(2, Action::Mute(true));
    phone.act(2, Action::Conference);
    let muted = |id| phone.wanted(id).silent;
    assert!(
        muted(1) && muted(2),
        "nobody hears a microphone that was muted"
    );
    phone.act(1, Action::Mute(false));
    assert!(!muted(1) && !muted(2));

    // A third call holds it; the conference joins that one too, as a whole.
    let _third = phone.talking(3);
    assert!(phone.held(1) && phone.held(2));
    assert!(
        !phone.wanted(1).conference,
        "on hold they do not hear each other"
    );
    phone.act(3, Action::Conference);
    assert_eq!(conferring(&phone), [1, 2, 3]);

    phone.act(3, Action::Hold(true));
    assert!(conferring(&phone).is_empty());
    phone.act(1, Action::Hold(false));
    assert_eq!(conferring(&phone), [1, 2, 3]);
}

#[test]
fn a_full_conference_on_hold_is_not_taken_apart() {
    let phone = Phone::new();
    let _calls = [phone.talking(1), phone.talking(2), phone.talking(3)];
    phone.act(3, Action::Conference);
    let _fourth = phone.talking(4);
    assert!(!phone.state().can_join);
    phone.act(4, Action::Conference);
    assert!(conferring(&phone).is_empty() && !phone.held(4));
}

#[test]
fn the_last_participant_is_an_ordinary_call_again() {
    let phone = Phone::new();
    let _calls = [phone.talking(1), phone.talking(2), phone.talking(3)];
    phone.act(3, Action::Conference);
    phone.act(1, Action::Silence(true));
    assert!(phone.wanted(1).silenced && !phone.wanted(2).silenced);
    phone.act(1, Action::Deafen(true));
    assert!(phone.wanted(1).deafened && !phone.wanted(2).deafened);

    phone.act(3, Action::HangUp);
    assert_eq!(conferring(&phone), [1, 2]);
    assert_eq!(phone.state().current, Some(2));
    phone.act(2, Action::HangUp);
    let state = phone.state();
    let last = state.get(1).expect("call");
    assert!(!last.conference && !last.silenced && !last.deafened && !last.held);
    assert_eq!(state.current, Some(1));

    phone.act(1, Action::Silence(true));
    phone.act(1, Action::Deafen(true));
    let wanted = phone.wanted(1);
    assert!(
        !wanted.silenced && !wanted.deafened,
        "for a conference only"
    );
}

#[test]
fn a_conference_on_hold_stays_on_hold_when_somebody_leaves() {
    let phone = Phone::new();
    let _calls = [phone.talking(1), phone.talking(2), phone.talking(3)];
    phone.act(3, Action::Conference);
    phone.act(3, Action::Hold(true));
    phone.act(3, Action::HangUp);
    assert_eq!(phone.state().current, Some(2));
    assert!(phone.held(1) && phone.held(2));
}

#[test]
fn ending_the_conference_ends_its_calls_and_resumes_the_one_beside_it() {
    let phone = Phone::new();
    let _calls = [1, 2, 3, 4].map(|id| phone.talking(id));
    phone.act(4, Action::Conference);
    phone.act(4, Action::HangUpConference);
    let state = phone.state();
    assert_eq!(state.current, Some(1));
    assert_eq!(state.calls.len(), 1);
    assert!(!phone.held(1));
}

#[test]
fn the_recording_of_a_conference_goes_on_when_the_recorded_call_leaves() {
    let phone = Phone::new();
    let (sink, _audio) = tokio::sync::mpsc::channel(1);
    let _first = phone.talking(1);
    let record = Action::Record {
        sink: Some(sink),
        beep: true,
    };
    phone.act(1, record);
    let (_place, mut second) = phone.talking(2);
    let _third = phone.talking(3);
    phone.act(3, Action::Conference);
    let recorded = |id| phone.state().get(id).is_some_and(|call| call.recording);
    assert!(recorded(1) && !recorded(2) && !recorded(3));

    phone.act(1, Action::HangUp);
    assert!(recorded(2) && !recorded(3));
    let told = std::iter::from_fn(|| second.try_recv().ok());
    let takes_over = |control: &Control| {
        matches!(
            control,
            Control::Record {
                sink: Some(_),
                beep: false
            }
        )
    };
    assert_eq!(told.filter(takes_over).count(), 1);
}

#[test]
fn a_recorded_call_outside_a_conference_takes_its_recording_with_it() {
    let phone = Phone::new();
    let (sink, mut audio) = tokio::sync::mpsc::channel(1);
    let _calls = [phone.talking(1), phone.talking(2)];
    let record = Action::Record {
        sink: Some(sink),
        beep: false,
    };
    phone.act(1, record);
    phone.act(1, Action::HangUp);
    assert!(phone.state().calls.iter().all(|call| !call.recording));
    drop(_calls);
    assert!(audio.try_recv().is_err());
}

#[test]
fn a_conference_is_offered_as_soon_as_the_second_call_is_answered() {
    let phone = Phone::new();
    let _first = phone.talking(1);
    let (tx, _rx) = unbounded_channel();
    assert!(lock(&phone.roster).claim_outgoing(2, tx));
    let _second = phone.place(2);
    assert!(!phone.state().can_join, "it still rings at the far end");
    lock(&phone.roster).established(2, None);
    assert!(phone.state().can_join);
}

/// Calls 1 and 2 go from line 1001 to somebody outside and to line 1004 of the same phone, where
/// the second one arrives as call 3.
fn calls_with_our_own_line(phone: &Phone) -> Vec<(Place, UnboundedReceiver<Control>)> {
    let calls = [
        (1, "1001", "060000001", true),
        (2, "1001", "1004", true),
        (3, "1004", "1001", false),
    ];
    let talking = calls.map(|(id, own, far, outgoing)| {
        let call = phone.talking(id);
        let ends = Ends {
            line_id: LineId::from_u128(1),
            own: own.to_owned(),
            far: far.to_owned(),
            server: "pbx".to_owned(),
            outgoing,
        };
        lock(&phone.roster).set_ends(id, ends);
        call
    });
    talking.into()
}

#[test]
fn a_call_between_two_lines_of_this_phone_does_not_go_round_in_a_conference() {
    let phone = Phone::new();
    let _calls = calls_with_our_own_line(&phone);
    assert!([1, 2, 3].iter().all(|id| !phone.wanted(*id).silenced));
    phone.act(3, Action::Conference);
    let dropped = [1, 2, 3].map(|id| phone.wanted(id).silenced);
    assert_eq!(dropped, [false, true, true]);
    let shown = [1, 2, 3].map(|id| phone.state().get(id).is_some_and(|c| c.silenced));
    assert_eq!(shown, [false; 3], "the user silenced nobody");
    phone.act(3, Action::HangUp);
    assert!(!phone.wanted(2).silenced, "its other end is gone");
}

#[test]
fn the_organizer_can_only_mute_the_microphone() {
    let phone = Phone::new();
    let _calls = calls_with_our_own_line(&phone);
    phone.act(3, Action::Conference);
    let organizers = [1, 2, 3].map(|id| phone.state().get(id).is_some_and(|c| c.organizer));
    assert_eq!(organizers, [false, false, true]);

    phone.act(3, Action::Deafen(true));
    assert!(!phone.wanted(3).deafened);
    phone.act(3, Action::Silence(true));
    assert!(phone.wanted(1).silent && phone.wanted(2).silent);
    assert!(phone.state().get(3).is_some_and(|c| c.silenced && c.muted));
    phone.act(3, Action::Silence(false));
    assert!(!phone.wanted(1).silent);
}
