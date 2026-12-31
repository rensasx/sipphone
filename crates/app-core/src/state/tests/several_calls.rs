//! Several calls at once: waiting, held and current ones.

use super::*;

fn waiting_from(state: &mut AppState, call_id: u64, number: &str) {
    let event = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: number.to_owned(),
        name: None,
        diverted_from: None,
    };
    call_event(state, call_id, event);
}

fn active_number(state: &AppState) -> Option<&str> {
    match &state.call_state {
        CallState::Active { number, .. } => Some(number),
        _ => None,
    }
}

#[test]
fn a_second_call_waits_beside_the_running_one_when_call_waiting_is_on() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    assert_eq!(state.waiting_call().map(|w| w.call_id), Some(2));
    assert_eq!(active_number(&state), Some("102"), "the running call stays");

    // A third one queues behind it; whether it rings at all was for the engine to decide.
    waiting_from(&mut state, 3, "301");
    assert_eq!(state.waiting_call().map(|w| w.call_id), Some(2));
    assert_eq!(state.other_calls.len(), 2);
}

#[test]
fn answering_the_waiting_call_holds_the_first_and_resumes_it_afterwards() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");

    state.apply(AppAction::AnswerWaiting);
    assert_eq!(state.call_id, Some(1), "the engine has not answered yet");
    calls(&mut state, Some(2), &[1, 2]);
    call_event(&mut state, 2, CallEvent::Answered);
    assert_eq!(active_number(&state), Some("300"));
    assert_eq!(state.call_id, Some(2));
    assert_eq!(state.held_calls().next().map(|h| h.call_id), Some(1));
    assert!(state.waiting_call().is_none());

    state.apply(AppAction::HangupCall);
    assert!(state.is_between_calls());
    calls(&mut state, Some(1), &[1]);
    assert_eq!(active_number(&state), Some("102"), "the held call resumes");
    assert_eq!(state.call_id, Some(1));
    assert!(state.other_calls.is_empty());
}

#[test]
fn declining_the_waiting_call_keeps_the_running_one_and_files_a_missed_call() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    let before = state.history.len();
    waiting_from(&mut state, 2, "300");

    state.apply(AppAction::RejectWaiting);
    assert!(state.waiting_call().is_none());
    assert_eq!(active_number(&state), Some("102"));
    assert_eq!(state.history.len(), before + 1);
    assert_eq!(state.history[0].number, "300");
    assert_eq!(state.history[0].direction, CallDirection::Missed);
}

#[test]
fn the_waiting_call_rings_on_when_the_running_call_ends() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");

    state.apply(AppAction::HangupCall);
    calls(&mut state, Some(2), &[2]);
    assert!(matches!(
        &state.call_state,
        CallState::Incoming { number, .. } if number == "300"
    ));
    assert_eq!(state.call_id, Some(2));
}

#[test]
fn a_waiting_call_that_gives_up_is_filed_as_missed() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    call_event(&mut state, 2, CallEvent::Ended(CallEnd::Missed));
    assert!(state.waiting_call().is_none());
    assert_eq!(state.history[0].number, "300");
    assert_eq!(active_number(&state), Some("102"));
}

#[test]
fn a_held_call_the_far_end_hangs_up_is_filed_and_cleared() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    state.apply(AppAction::AnswerWaiting);
    calls(&mut state, Some(2), &[1, 2]);
    call_event(&mut state, 2, CallEvent::Answered);
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::RemoteHangup));
    assert!(state.other_calls.is_empty());
    assert_eq!(state.history[0].number, "102");
    assert_eq!(active_number(&state), Some("300"));
}

#[test]
fn the_display_chip_turns_call_waiting_off_for_now_without_touching_the_saved_preference() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    state.apply(AppAction::ToggleCallWaitingNow);
    assert!(!state.call_waiting_now);
    assert!(state.call_waiting, "the saved preference stays on");

    // The preference in Settings sets both.
    state.apply(AppAction::ToggleCallWaiting);
    assert!(!state.call_waiting && !state.call_waiting_now);
    state.apply(AppAction::ToggleCallWaiting);
    assert!(state.call_waiting && state.call_waiting_now);
}

#[test]
fn second_incoming_call_does_not_replace_the_current_one() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    assert!(matches!(state.call_state, CallState::Active { .. }));
    assert_eq!(state.call_id, Some(1));
}

fn flags(state: &AppState) -> (bool, bool) {
    match &state.call_state {
        CallState::Active { muted, on_hold, .. } => (*muted, *on_hold),
        other => panic!("not in a call: {other:?}"),
    }
}

#[test]
fn mute_hold_and_recording_show_only_what_the_engine_reports() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    state.apply(AppAction::ToggleMute);
    state.apply(AppAction::ToggleHold);
    state.apply(AppAction::ToggleRecording);
    assert_eq!(flags(&state), (false, false));
    assert!(!state.is_recording());

    let mut status = CallStatus {
        call_id: 1,
        held: true,
        muted: true,
        recording: true,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    report(&mut state, Some(1), vec![status]);
    assert_eq!(flags(&state), (true, true));
    assert!(state.is_recording());
    // Resumed, but the user is still muted.
    status.held = false;
    report(&mut state, Some(1), vec![status]);
    assert_eq!(flags(&state), (true, false));
}

#[test]
fn with_several_calls_the_screen_follows_the_engines_choice() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    for (id, number) in [(2, "300"), (3, "301")] {
        waiting_from(&mut state, id, number);
        calls(&mut state, Some(id), &[1, 2, 3]);
        call_event(&mut state, id, CallEvent::Answered);
    }
    assert_eq!(state.call_id, Some(3));
    call_event(&mut state, 3, CallEvent::Ended(CallEnd::RemoteHangup));
    calls(&mut state, Some(1), &[1, 2]);
    assert_eq!(state.call_id, Some(1));
    assert_eq!(flags(&state), (false, false));
    assert_eq!(state.held_calls().next().map(|c| c.call_id), Some(2));
}

#[test]
fn a_second_call_that_cannot_start_shows_the_first_one_still_on_hold() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    state.apply(AppAction::StartAddCall);
    let held = CallStatus {
        call_id: 1,
        held: true,
        muted: false,
        recording: false,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    report(&mut state, Some(1), vec![held]);
    state.apply(AppAction::DialTarget {
        number: "300".into(),
        contact_name: None,
    });
    state.apply(AppAction::CallStartFailed("no line".into()));
    assert_eq!(state.call_id, Some(1));
    assert_eq!(flags(&state), (false, true));
    assert_eq!(state.notice_on_line(), Some("Call failed: no line"));
}

#[test]
fn a_call_that_arrives_while_another_is_dialed_is_shown_and_filed() {
    let mut state = AppState::new();
    dialing(&mut state, 1);
    waiting_from(&mut state, 2, "300");
    assert!(matches!(state.call_state, CallState::Dialing { .. }));
    assert_eq!(state.waiting_call().map(|w| w.call_id), Some(2));
    call_event(&mut state, 2, CallEvent::Ended(CallEnd::Missed));
    assert_eq!(state.history[0].number, "300");
    assert_eq!(state.history[0].direction, CallDirection::Missed);
}

#[test]
fn add_call_switch_transfer_progress_and_recording_state_transitions() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    assert_eq!(state.call_id, Some(1));

    // TransferProgress shows target + optional sipfrag code and clears on transfer failure.
    call_event(
        &mut state,
        1,
        CallEvent::TransferProgress {
            target: TransferTarget::Number(String::from("305")),
            status: None,
        },
    );
    assert_eq!(state.transferring_to, Some((String::from("305"), None)));
    call_event(
        &mut state,
        1,
        CallEvent::TransferProgress {
            target: TransferTarget::Number(String::from("305")),
            status: Some(180),
        },
    );
    assert_eq!(
        state.transferring_to,
        Some((String::from("305"), Some(180)))
    );
    call_event(
        &mut state,
        1,
        CallEvent::Notice(String::from("transfer failed: 503")),
    );
    assert_eq!(state.transferring_to, None);

    // Add Call puts call 1 on hold and opens the dialer; switching restores call 1.
    state.apply(AppAction::StartAddCall);
    assert!(matches!(state.call_state, CallState::Idle));
    assert_eq!(state.held_calls().next().map(|c| c.call_id), Some(1));

    calls(&mut state, Some(1), &[1]);
    assert!(
        matches!(state.call_state, CallState::Idle),
        "the dialer stays open"
    );

    state.apply(AppAction::SwitchCall(1));
    assert_eq!(state.call_id, Some(1));
    assert_eq!(active_number(&state), Some("102"));
    assert!(state.other_calls.is_empty());
}

#[test]
fn a_dead_engine_ends_every_call_and_takes_the_lines_offline() {
    let mut state = AppState::new();
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.enabled = true;
    line.status = LineStatus::Registered;
    state.lines = vec![line];
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    state.apply(AppAction::SipEvent(SipEvent::Stopped {
        reason: "internal error".into(),
    }));
    assert!(matches!(state.call_state, CallState::Idle));
    assert!(state.other_calls.is_empty());
    assert_eq!(state.history.len(), 2);
    assert_eq!(state.lines[0].status, LineStatus::Offline);
}

#[test]
fn a_saved_recording_belongs_to_its_own_call() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    state.apply(AppAction::HangupCall);
    call_event(&mut state, 2, CallEvent::Ended(CallEnd::Missed));
    state.apply(AppAction::RecordingSaved {
        call_id: 1,
        path: "/tmp/one.wav".into(),
    });
    assert!(
        !state.history[0].recorded,
        "the newest entry is another call"
    );
    assert_eq!(
        state.history[1].recording_path.as_deref(),
        Some("/tmp/one.wav")
    );
}

#[test]
fn an_attended_transfer_shows_whom_the_held_call_is_with() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    let number = active_number(&state).expect("a running call").to_owned();
    waiting_from(&mut state, 2, "300");
    call_event(&mut state, 2, CallEvent::Answered);
    calls(&mut state, Some(2), &[1]);
    assert_eq!(state.call_id, Some(2));

    let progress = |status| CallEvent::TransferProgress {
        target: TransferTarget::Call(1),
        status,
    };
    call_event(&mut state, 2, progress(None));
    assert_eq!(state.transferring_to, Some((number.clone(), None)));

    // The PBX may end the held call before its last report.
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::RemoteHangup));
    call_event(&mut state, 2, progress(Some(180)));
    assert_eq!(state.transferring_to, Some((number, Some(180))));
}

#[test]
fn a_transferred_call_is_shown_and_filed_with_whom_it_is_now() {
    let mut state = state_with_contact("37060000000", false);
    answered_incoming(&mut state);
    let identity = |number: &str| CallEvent::Identity {
        number: number.to_owned(),
        name: Some(String::from("From the PBX")),
    };
    call_event(&mut state, 1, identity("555"));
    assert_eq!(active_number(&state), Some("555"));
    assert_eq!(state.call_state.title(), "From the PBX");

    // The address book knows better than the PBX.
    call_event(&mut state, 1, identity("37060000000"));
    assert_eq!(state.call_state.title(), "Dev");
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::RemoteHangup));
    assert_eq!(state.history[0].number, "37060000000");
    assert_eq!(state.history[0].name_or_number, "Dev");
}

#[test]
fn a_call_keeps_its_line_when_another_one_is_selected() {
    let mut state = state_with_line();
    let second = LineId::from_u128(2);
    state.lines.push(SipLine::new_template(second, 2));
    assert!(!state.has_calls());
    answered_incoming(&mut state);
    state.apply(AppAction::SelectLine(1));

    let first = Some(LineId::from_u128(1));
    assert_eq!(state.current_line().map(|l| l.id), Some(second));
    assert_eq!(state.line_of_call().map(|l| l.id), first);
    assert!(state.has_calls());

    state.apply(AppAction::StartAddCall);
    let held = state.held_calls().next().expect("a held call");
    assert_eq!(state.line_of_entry(held).map(|l| l.id), first);
}

#[test]
fn a_conference_shows_everybody_in_it_and_not_as_calls_on_hold() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    for (id, number) in [(2, "300"), (3, "301")] {
        waiting_from(&mut state, id, number);
        calls(&mut state, Some(id), &[1, 2, 3]);
        call_event(&mut state, id, CallEvent::Answered);
    }
    assert!(!state.in_conference() && state.participants().next().is_none());
    assert_eq!(state.held_alone().count(), 2);

    let status = |call_id| CallStatus {
        call_id,
        held: false,
        muted: false,
        recording: false,
        conference: call_id != 1,
        silenced: call_id == 2,
        deafened: false,
        organizer: false,
    };
    report(&mut state, Some(3), [1, 2, 3].map(status).to_vec());
    assert!(state.in_conference());
    let shown: Vec<_> = state
        .participants()
        .map(|who| (who.call_id, who.state.title().to_owned(), who.silenced))
        .collect();
    let expected = [(2, "300".to_owned(), true), (3, "301".to_owned(), false)];
    assert_eq!(shown, expected);
    assert_eq!(
        state.held_alone().map(|c| c.call_id).collect::<Vec<_>>(),
        [1]
    );
}

#[test]
fn the_dialer_opened_for_another_call_leads_back_to_the_one_it_was_opened_from() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    waiting_from(&mut state, 2, "300");
    calls(&mut state, Some(2), &[1, 2]);
    call_event(&mut state, 2, CallEvent::Answered);
    assert_eq!(state.call_to_return_to(), None, "it is on screen");
    state.apply(AppAction::StartAddCall);
    assert_eq!(state.call_to_return_to(), Some(2));
    state.apply(AppAction::SwitchCall(2));
    assert_eq!((state.call_id, state.call_to_return_to()), (Some(2), None));
}
