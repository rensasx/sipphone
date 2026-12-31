use super::super::tests::{contact, line};
use super::*;
use crate::models::{CallDirection, CallState, CurrentStatus};
use crate::state::AppAction;
use sip_core::DndSpan;

fn id(number: u128) -> LineId {
    LineId::from_u128(number)
}

/// Line 1 is selected and registered, line 2 is registered at another PBX.
fn registered() -> AppState {
    let mut state = AppState::new();
    state.lines = vec![
        line(id(1), "dev.example", LineStatus::Registered),
        line(id(2), "other.example", LineStatus::Registered),
    ];
    for line in &mut state.lines {
        line.extension_list = String::new();
    }
    state.contacts = vec![contact("1001@dev.example", true)];
    state
}

/// What a change of the state makes the engine hear, once it knows everything before it.
fn after(change: impl FnOnce(&mut AppState)) -> Vec<SipCommand> {
    let mut state = registered();
    let told = Wanted::of(&state, None);
    change(&mut state);
    Wanted::of(&state, told.watched_line()).since(Some(&told), &state.lines)
}

#[test]
fn a_new_engine_is_told_everything() {
    let state = registered();
    let told = Wanted::of(&state, None).since(None, &state.lines);
    assert!(
        matches!(
            &told[..],
            [
                SipCommand::SetCallWaiting { enabled: true },
                SipCommand::SetDoNotDisturb(dnd),
                SipCommand::SetUserStatus(None),
                SipCommand::SetAutoAnswer { audio: None },
                SipCommand::SetCallTimers { .. },
                SipCommand::SetStatistics { every: None },
                SipCommand::SetAudioTuning(_),
                SipCommand::WatchLists { .. },
                SipCommand::WatchBlf { targets, .. },
            ] if targets == &["1001@dev.example"] && *dnd == DoNotDisturb::default()
        ),
        "{told:?}"
    );
}

#[test]
fn nothing_is_said_twice() {
    assert!(after(|_| ()).is_empty());
    let unrelated = after(|state| drop(state.apply(AppAction::ToggleCompactKeypad)));
    assert!(unrelated.is_empty(), "{unrelated:?}");
}

type Change = (fn(&mut AppState), fn(&SipCommand) -> bool);

/// Each change is one command, and no other setting is repeated with it.
#[test]
fn only_what_changed_is_said() {
    let changes: [Change; 16] = [
        (
            |state| state.status = Some(CurrentStatus::default()),
            |c| matches!(c, SipCommand::SetUserStatus(Some(_))),
        ),
        (
            |state| state.call_waiting_now = false,
            |c| matches!(c, SipCommand::SetCallWaiting { enabled: false }),
        ),
        (
            |state| state.dnd = true,
            |c| matches!(c, SipCommand::SetDoNotDisturb(dnd) if dnd.everywhere.is_some()),
        ),
        (
            |state| state.lines[1].dnd.enabled = true,
            |c| matches!(c, SipCommand::SetDoNotDisturb(dnd) if dnd.lines == [(id(2), DndSpan::default())]),
        ),
        (
            |state| state.contacts[0].rings_in_dnd = true,
            |c| matches!(c, SipCommand::SetDoNotDisturb(dnd) if dnd.exceptions.len() == 1),
        ),
        (
            |state| state.audio_codecs.auto_answer = true,
            |c| matches!(c, SipCommand::SetAutoAnswer { audio: Some(_) }),
        ),
        (
            |state| state.media_timeout_secs = 77,
            |c| {
                matches!(
                    c,
                    SipCommand::SetCallTimers {
                        media_timeout_secs: 77,
                        ..
                    }
                )
            },
        ),
        (
            |state| state.session_timer_secs = 99,
            |c| {
                matches!(
                    c,
                    SipCommand::SetCallTimers {
                        session_timer_secs: 99,
                        ..
                    }
                )
            },
        ),
        (
            |state| {
                state.expert_mode = true;
                state.call_id = Some(1);
                state.call_state = CallState::Active {
                    number: String::from("101"),
                    contact_name: None,
                    direction: CallDirection::Outgoing,
                    elapsed_secs: 0,
                    muted: false,
                    on_hold: false,
                };
                drop(state.apply(AppAction::ToggleStatistics));
            },
            |c| matches!(c, SipCommand::SetStatistics { every: Some(_) }),
        ),
        (
            |state| state.audio_codecs.microphone_volume = 33,
            |c| matches!(c, SipCommand::SetAudioTuning(t) if t.microphone_percent == 33),
        ),
        (
            |state| state.audio_codecs.speaker_volume = 44,
            |c| matches!(c, SipCommand::SetAudioTuning(t) if t.speaker_percent == 44),
        ),
        (
            |state| state.audio_codecs.noise_suppression = true,
            |c| matches!(c, SipCommand::SetAudioTuning(t) if t.noise_suppression),
        ),
        (
            |state| state.audio_codecs.echo_cancellation = true,
            |c| matches!(c, SipCommand::SetAudioTuning(t) if t.echo_cancellation),
        ),
        (
            |state| state.audio_codecs.automatic_gain = true,
            |c| matches!(c, SipCommand::SetAudioTuning(t) if t.automatic_gain),
        ),
        (
            |state| state.lines[0].parking_list = String::from("lot"),
            |c| matches!(c, SipCommand::WatchLists { lists, .. } if lists == &[PbxList::Parking]),
        ),
        (
            |state| state.contacts.push(contact("1002@dev.example", true)),
            |c| matches!(c, SipCommand::WatchBlf { targets, .. } if targets.len() == 2),
        ),
    ];
    for (at, (change, expected)) in changes.into_iter().enumerate() {
        let said = after(change);
        assert!(said.len() == 1 && expected(&said[0]), "{at}: {said:?}");
    }
}

/// The devices are the chosen ones.
#[test]
fn auto_answer_follows_the_devices() {
    let mut state = registered();
    state.audio_codecs.auto_answer = true;
    let told = Wanted::of(&state, None);
    state.audio_codecs.speaker_device = String::from("Headset");
    let said = Wanted::of(&state, None).since(Some(&told), &state.lines);
    assert!(matches!(
        &said[..],
        [SipCommand::SetAutoAnswer { audio: Some(audio) }] if audio.speaker == "Headset"
    ));
}

/// Subscriptions at the PBX that is left end before those at the next one begin.
#[test]
fn another_line_is_watched_in_place_of_the_one_before() {
    let said = after(|state| {
        state.active_line = 1;
        state.contacts.push(contact("9@other.example", true));
    });
    let watched: Vec<_> = said
        .iter()
        .map(|command| match command {
            SipCommand::WatchLists { line, .. } => (line.id, Vec::new()),
            SipCommand::WatchBlf { line, targets } => (line.id, targets.clone()),
            other => panic!("{other:?}"),
        })
        .collect();
    let next = vec![String::from("9@other.example")];
    let expected = [
        (id(1), Vec::new()),
        (id(1), Vec::new()),
        (id(2), Vec::new()),
        (id(2), next),
    ];
    assert_eq!(watched, expected);
}

#[test]
fn a_removed_line_is_asked_nothing_more() {
    let said = after(|state| {
        state.lines.clear();
    });
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn only_contacts_on_the_watched_lines_pbx_get_a_lamp() {
    let contacts = [
        contact("1001@dev.example", true),
        contact("1001@DEV.example", true),
        contact("1002@dev.example:5060", true),
        contact("9@other.example", true),
        contact("5@dev.example", false),
        contact("plain", true),
    ];
    let dev = line(id(2), "Dev.Example", LineStatus::Registered);
    let lamps = lamps_of(&dev, &contacts, true);
    assert_eq!(lamps, ["1001@dev.example", "1002@dev.example:5060"]);
    assert!(lamps_of(&dev, &contacts, false).is_empty());
    let other = line(id(1), "other.example", LineStatus::Registered);
    assert_eq!(lamps_of(&other, &contacts, true), ["9@other.example"]);
}

#[test]
fn a_line_is_watched_from_its_registration_until_it_is_left() {
    let with = |status| line(id(1), "dev.example", status);
    let is_watched = |line: &SipLine, watching| line_to_watch(Some(line), watching).is_some();
    assert!(is_watched(&with(LineStatus::Registered), None));
    for status in [LineStatus::Connecting, LineStatus::Offline] {
        assert!(!is_watched(&with(status), None), "not registered yet");
        assert!(!is_watched(&with(status), Some(id(2))));
        assert!(is_watched(&with(status), Some(id(1))), "it registers again");
    }
    let mut disabled = with(LineStatus::Registered);
    disabled.enabled = false;
    assert!(!is_watched(&disabled, Some(id(1))));
    assert!(line_to_watch(None, Some(id(1))).is_none());
}

#[test]
fn the_lists_of_the_watched_line_are_followed() {
    let mut dev = line(id(2), "dev.example", LineStatus::Registered);
    let kinds = |line: &SipLine, show_blf| -> Vec<PbxList> {
        let lists = lists_of(line, show_blf).into_iter();
        lists.map(|(list, _)| list).collect()
    };
    assert_eq!(kinds(&dev, true), [PbxList::Extensions, PbxList::Parking]);
    assert_eq!(
        kinds(&dev, false),
        [PbxList::Parking],
        "parked calls are shown without the lamps"
    );
    dev.extension_list = String::from(" ");
    dev.parking_list = String::new();
    assert!(kinds(&dev, true).is_empty(), "an empty name is not asked");
}
