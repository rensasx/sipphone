//! One call: its events, what the screen shows of it, and how it is filed.

use super::*;

#[test]
fn outgoing_call_follows_engine_events_and_records_history() {
    let mut state = AppState::new();
    let initial_history = state.history.len();

    dial(&mut state, "101");
    assert!(matches!(state.call_state, CallState::Dialing { .. }));
    state.apply(AppAction::CallStarted(7));

    // Time alone never answers a call.
    state.apply(AppAction::TickCall);
    state.apply(AppAction::TickCall);
    assert!(matches!(state.call_state, CallState::Dialing { .. }));

    call_event(&mut state, 7, CallEvent::Ringing);
    assert!(matches!(
        state.call_state,
        CallState::Dialing { ringing: true, .. }
    ));
    call_event(&mut state, 7, CallEvent::Answered);
    assert!(matches!(state.call_state, CallState::Active { .. }));

    state.apply(AppAction::HangupCall);
    assert_eq!(state.call_state, CallState::Idle);
    assert_eq!(state.history.len(), initial_history + 1);
}

#[test]
fn events_of_another_call_are_ignored() {
    let mut state = AppState::new();
    dialing(&mut state, 7);
    call_event(&mut state, 6, CallEvent::Answered);
    call_event(&mut state, 6, CallEvent::Ended(CallEnd::Busy));
    assert!(matches!(state.call_state, CallState::Dialing { .. }));

    state.apply(AppAction::HangupCall);
    call_event(&mut state, 7, CallEvent::Ended(CallEnd::LocalHangup));
    assert_eq!(state.history.iter().filter(|e| e.number == "1").count(), 1);
}

#[test]
fn busy_and_failed_calls_are_filed_with_their_reason() {
    let mut state = AppState::new();
    dialing(&mut state, 3);
    call_event(&mut state, 3, CallEvent::Ended(CallEnd::Busy));
    assert_eq!(state.call_state, CallState::Idle);
    assert_eq!(state.history[0].sip_status_code, 486);
    assert_eq!(state.notice_on_line(), Some("Busy"));

    dialing(&mut state, 4);
    call_event(
        &mut state,
        4,
        CallEvent::Ended(CallEnd::Failed(String::from("no route"))),
    );
    assert_eq!(state.history[0].sip_status_code, 500);
    assert!(state.history[0].hangup_reason.contains("no route"));
    assert_eq!(state.notice_on_line(), Some("Call failed: no route"));

    dial(&mut state, "2");
    assert_eq!(state.call_notice, None, "a new call clears the old notice");
}

#[test]
fn call_that_cannot_reach_the_engine_ends_at_once() {
    let mut state = AppState::new();
    dial(&mut state, "1");
    state.apply(AppAction::CallStartFailed(String::from(
        "no line is selected",
    )));
    assert_eq!(state.call_state, CallState::Idle);
    assert_eq!(state.history[0].direction, CallDirection::Outgoing);
}

#[test]
fn unanswered_incoming_call_is_missed_and_declined_one_is_filed() {
    let mut state = AppState::new();
    incoming(&mut state, 1);
    assert!(matches!(state.call_state, CallState::Incoming { .. }));
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::Missed));
    assert_eq!(state.history[0].direction, CallDirection::Missed);
    assert_eq!(state.history[0].number, "102");

    incoming(&mut state, 2);
    state.apply(AppAction::HangupCall);
    assert_eq!(state.history[0].direction, CallDirection::Missed);
    assert_eq!(state.history[0].hangup_reason, "Declined");
}

#[test]
fn a_call_answered_on_another_phone_is_filed_but_not_as_missed() {
    let mut state = AppState::new();
    incoming(&mut state, 1);
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::AnsweredElsewhere));
    assert_eq!(state.call_state, CallState::Idle);
    assert_eq!(state.call_notice, None);
    let entry = &state.history[0];
    assert_eq!(
        (entry.direction, entry.sip_status_code, entry.duration_secs),
        (CallDirection::Incoming, 487, 0)
    );
    assert!(state.history_matching(HistoryFilter::Missed).is_empty());
}

#[test]
fn answered_calls_keep_their_direction() {
    let endings: [fn(&mut AppState, u64); 2] = [
        |state, _| drop(state.apply(AppAction::HangupCall)),
        |state, id| call_event(state, id, CallEvent::Ended(CallEnd::RemoteHangup)),
    ];
    for ending in endings {
        let mut state = AppState::new();
        answered_incoming(&mut state);
        ending(&mut state, 1);
        assert_eq!(state.history[0].direction, CallDirection::Incoming);
        assert_eq!(state.history[0].sip_status_code, 200);

        dialing(&mut state, 2);
        call_event(&mut state, 2, CallEvent::Answered);
        ending(&mut state, 2);
        assert_eq!(state.history[0].direction, CallDirection::Outgoing);
    }
}

#[test]
fn finished_call_stores_real_time_and_no_invented_media_data() {
    let before = now_epoch_secs();
    let mut state = AppState::new();
    answered_incoming(&mut state);
    state.apply(AppAction::TickCall);
    state.apply(AppAction::HangupCall);

    let entry = &state.history[0];
    assert_eq!(entry.duration_secs, 1);
    assert!((before..=now_epoch_secs()).contains(&entry.created_epoch));
    assert_eq!((entry.jitter_ms, entry.rtt_ms), (0.0, 0.0));
    assert!(entry.codec.is_empty());
    assert!(!entry.recorded);
}

#[test]
fn a_call_notice_is_shown_and_a_new_transfer_clears_it() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    call_event(
        &mut state,
        1,
        CallEvent::Notice(String::from("transfer refused: 403")),
    );
    assert_eq!(state.notice_on_line(), Some("transfer refused: 403"));

    state.apply(AppAction::ExecuteTransfer(String::from("305")));
    assert_eq!(state.call_notice, None);
    assert!(
        matches!(state.call_state, CallState::Active { .. }),
        "the engine ends the call, not the UI"
    );
}

#[test]
fn history_records_whether_the_audio_was_really_encrypted() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    assert_eq!(state.call_encryption(), None);
    state.apply(AppAction::HangupCall);
    assert_eq!(state.history[0].srtp_used, "Off");

    for (keys, label) in [
        (KeyExchange::Sdes, "SRTP"),
        (KeyExchange::Dtls, "DTLS-SRTP"),
    ] {
        let mut state = AppState::new();
        answered_incoming(&mut state);
        call_event(&mut state, 1, CallEvent::Encrypted(keys));
        assert_eq!(state.call_encryption(), Some(keys));
        state.apply(AppAction::HangupCall);
        assert_eq!(state.history[0].srtp_used, label);
        assert!(
            state.encrypted_calls.is_empty(),
            "nothing is kept after the call"
        );
    }
}

#[test]
fn the_calls_quality_report_is_shown_and_filed_in_the_history() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    assert_eq!(state.rtp_summary(), None);
    call_event(
        &mut state,
        1,
        CallEvent::Quality(MediaQuality {
            received: 90,
            lost: 10,
            sent: 100,
            jitter_us: 2500,
            round_trip_us: Some(24_000),
            far_loss_permille: Some(5),
            far_lost: Some(1),
        }),
    );
    assert_eq!(state.rtp_summary(), Some((10.0, 2.5)));
    // A report that belongs to another call never shows on this one.
    call_event(
        &mut state,
        2,
        CallEvent::Quality(MediaQuality {
            received: 1,
            lost: 0,
            sent: 1,
            jitter_us: 0,
            round_trip_us: None,
            far_loss_permille: None,
            far_lost: None,
        }),
    );
    assert_eq!(state.rtp_summary(), Some((10.0, 2.5)));
    state.apply(AppAction::HangupCall);
    let entry = &state.history[0];
    assert_eq!((entry.packet_loss_pct, entry.jitter_ms), (10.0, 2.5));
    assert_eq!(
        entry.rtt_ms, 24.0,
        "the round trip from the far end's reports"
    );
    assert!(state.rtp_quality.is_empty());
}

#[test]
fn a_forwarded_call_remembers_who_it_was_first_meant_for() {
    let mut state = AppState::new();
    call_event(
        &mut state,
        1,
        CallEvent::Incoming {
            line_id: LineId::from_u128(1),
            number: String::from("102"),
            name: None,
            diverted_from: Some(String::from("100")),
        },
    );
    calls(&mut state, Some(1), &[1]);
    assert!(matches!(
        &state.call_state,
        CallState::Incoming { diverted_from: Some(from), .. } if from == "100"
    ));
}

#[test]
fn the_calls_codec_is_shown_and_filed_in_the_history() {
    let mut state = AppState::new();
    answered_incoming(&mut state);
    assert_eq!(state.call_codec(), None);
    call_event(&mut state, 1, CallEvent::Codec(Codec::Opus));
    assert_eq!(state.call_codec(), Some(Codec::Opus));
    state.apply(AppAction::HangupCall);
    assert_eq!(state.history[0].codec, "Opus");
    assert!(
        state.call_codecs.is_empty(),
        "nothing is kept after the call"
    );
}

#[test]
fn the_display_tells_about_the_calls_of_the_chosen_line_only() {
    let mut state = AppState::new();
    let ids = [LineId::from_u128(1), LineId::from_u128(2)];
    state.lines = ids
        .iter()
        .zip(1..)
        .map(|(id, n)| SipLine::new_template(*id, n))
        .collect();
    state.apply(AppAction::SelectLine(0));
    dial(&mut state, "1");
    state.apply(AppAction::CallStarted(1));
    call_event(&mut state, 1, CallEvent::Ended(CallEnd::Busy));
    assert_eq!(state.notice_on_line(), Some("Busy"));
    assert_eq!(
        state.last_call_on_line().map(|c| c.number.as_str()),
        Some("1")
    );

    state.apply(AppAction::SelectLine(1));
    assert_eq!(state.notice_on_line(), None);
    assert!(state.last_call_on_line().is_none());

    state.apply(AppAction::SelectLine(0));
    assert_eq!(state.notice_on_line(), Some("Busy"));
}

/// The user sees who called and may call back; nothing on screen changes.
#[test]
fn a_refused_call_is_a_missed_one_in_the_history() {
    let mut state = AppState::new();
    let line_id = LineId::from_u128(1);
    let mut refused = |why| {
        let effects = state.apply(AppAction::SipEvent(SipEvent::Refused {
            line_id,
            number: String::from("300"),
            name: Some(String::from("Bob")),
            diverted_from: None,
            why,
        }));
        assert!(
            matches!(&effects[..], [Effect::Run(JobKind::StoreCalls(calls))] if calls.len() == 1),
            "{effects:?}"
        );
        assert_eq!(state.call_state, CallState::Idle);
        assert!(state.call_notice.is_none());
        let entry = state.history[0].clone();
        assert_eq!(entry.direction, CallDirection::Missed);
        assert_eq!(
            (entry.number.as_str(), entry.name_or_number.as_str()),
            ("300", "Bob")
        );
        entry.sip_status_code
    };
    assert_eq!(refused(Refusal::DoNotDisturb), 480);
    assert_eq!(refused(Refusal::Busy), 486);
}

#[test]
fn toggle_speakerphone_sends_command_only_when_available_and_engine_owns_state() {
    let mut state = AppState::new();
    state.call_id = Some(1);
    state.call_state = CallState::Active {
        number: String::from("100"),
        contact_name: None,
        direction: CallDirection::Outgoing,
        elapsed_secs: 5,
        on_hold: false,
        muted: false,
    };

    // Unavailable: sends nothing.
    let effects = state.apply(AppAction::ToggleSpeakerphone);
    assert!(effects.is_empty(), "{effects:?}");

    // Available and off: sends SetSpeakerphone { on: true } without mutating state locally.
    state.apply(AppAction::SipEvent(SipEvent::Speakerphone(
        sip_core::SpeakerphoneState {
            active: false,
            available: true,
        },
    )));
    let effects = state.apply(AppAction::ToggleSpeakerphone);
    assert!(
        matches!(
            &effects[..],
            [Effect::Engine(cmd)] if matches!(cmd.as_ref(), SipCommand::SetSpeakerphone { on: true })
        ),
        "{effects:?}"
    );
    assert!(!state.speakerphone.active);

    // Engine confirms active: next toggle sends SetSpeakerphone { on: false }.
    state.apply(AppAction::SipEvent(SipEvent::Speakerphone(
        sip_core::SpeakerphoneState {
            active: true,
            available: true,
        },
    )));
    let effects = state.apply(AppAction::ToggleSpeakerphone);
    assert!(
        matches!(
            &effects[..],
            [Effect::Engine(cmd)] if matches!(cmd.as_ref(), SipCommand::SetSpeakerphone { on: false })
        ),
        "{effects:?}"
    );

    // Stopped engine resets speakerphone state.
    state.apply(AppAction::SipEvent(SipEvent::Stopped {
        reason: String::from("ended"),
    }));
    assert_eq!(state.speakerphone, sip_core::SpeakerphoneState::default());
}

#[test]
fn a_loudspeaker_that_does_not_open_is_told_until_the_user_tries_again() {
    let mut state = AppState::new();
    state.call_id = Some(1);
    state.call_state = CallState::Active {
        number: String::from("100"),
        contact_name: None,
        direction: CallDirection::Outgoing,
        elapsed_secs: 5,
        on_hold: false,
        muted: false,
    };
    let headset = sip_core::SpeakerphoneState {
        active: false,
        available: true,
    };
    state.apply(AppAction::SipEvent(SipEvent::Speakerphone(headset)));
    state.apply(AppAction::SipEvent(SipEvent::SpeakerphoneFailed {
        reason: String::from("the device is busy"),
    }));
    let told = state.call_notice.clone().expect("a notice").text;
    assert!(told.contains("the device is busy"), "{told}");
    assert_eq!(state.speakerphone, headset);
    state.apply(AppAction::ToggleSpeakerphone);
    assert_eq!(state.call_notice, None);
}
