//! Do Not Disturb: when it holds, who rings all the same, and what the PBX is told.

mod in_step;

use super::*;
use crate::effect::Sound;
use crate::models::{BackupSelection, DndAtStart, address_on};
use sip_core::DndSpan;

const ON: &str = "*78";
const OFF: &str = "*79";

fn id(number: u128) -> LineId {
    LineId::from_u128(number)
}

/// Lines 1 and 2 are registered; only the PBX of line 1 has codes.
fn two_lines() -> AppState {
    let mut state = state_with_line();
    state.lines.push(SipLine::new_template(id(2), 2));
    for line in &mut state.lines {
        line.dnd.sync = false;
    }
    state.lines[0].dnd.on_code = String::from(ON);
    state.lines[0].dnd.off_code = String::from(OFF);
    for line in [1, 2] {
        state.apply(registration(id(line), RegistrationState::Registered));
    }
    state
}

/// The codes that are dialed because of an action, and on which line.
fn dialed(state: &mut AppState, action: AppAction) -> Vec<(LineId, String)> {
    let codes = state.apply(action).into_iter();
    codes
        .filter_map(|effect| match effect {
            Effect::Engine(command) => match *command {
                SipCommand::DialFeatureCode { line, code } => Some((line.id, code)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn answer(code: &str, outcome: Result<(), &str>) -> AppAction {
    AppAction::SipEvent(SipEvent::FeatureCode {
        line_id: id(1),
        code: code.to_owned(),
        outcome: outcome.map_err(str::to_owned),
    })
}

fn on_line_1(code: &str) -> Vec<(LineId, String)> {
    vec![(id(1), code.to_owned())]
}

/// Line 1 as the editor hands it back after `edit`.
fn saved(state: &AppState, edit: impl FnOnce(&mut SipLine)) -> AppAction {
    let mut draft = Box::new(state.lines[0].clone());
    edit(&mut draft);
    AppAction::SaveLine {
        index: Some(0),
        draft,
    }
}

/// On, and the PBX of line 1 knows.
fn told() -> AppState {
    let mut state = two_lines();
    assert_eq!(dialed(&mut state, AppAction::ToggleDnd), on_line_1(ON));
    assert!(dialed(&mut state, answer(ON, Ok(()))).is_empty());
    assert!(state.lines[0].dnd.told);
    state
}

#[test]
fn it_starts_as_the_setting_says() {
    for (at_start, left, begins) in [
        (DndAtStart::Off, true, false),
        (DndAtStart::On, false, true),
        (DndAtStart::AsLeft, true, true),
        (DndAtStart::AsLeft, false, false),
    ] {
        let mut before = AppState::new();
        before.apply(AppAction::SetDndAtStart(at_start));
        assert!(!before.dnd, "the setting is for the next start");
        before.dnd = left;
        let mut next = AppState::new();
        next.apply(AppAction::ConfigLoaded(Box::new(before.to_persisted())));
        assert_eq!(next.dnd, begins, "{at_start:?}, left {left}");
        assert_eq!(next.dnd_at_start, at_start);
    }
}

#[test]
fn it_is_saved_how_it_was_left() {
    let effects = AppState::new().apply(AppAction::ToggleDnd);
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Config)]));
}

#[test]
fn a_backup_switches_nothing_on() {
    let mut theirs = AppState::new();
    theirs.apply(AppAction::SetDndAtStart(DndAtStart::On));
    theirs.apply(AppAction::ToggleDnd);
    let selection = BackupSelection::default();
    let bundle = Box::new(theirs.to_export_bundle(selection));
    let mut state = AppState::new();
    state.apply(AppAction::BundleImported { bundle, selection });
    assert!(!state.dnd);
    assert_eq!(state.dnd_at_start, DndAtStart::On);
}

#[test]
fn a_call_that_rings_already_goes_quiet_unless_it_is_an_exception() {
    let quiet = |call_number: &str, change: fn(&mut AppState)| {
        let mut state = two_lines();
        state.contacts = state_with_contact("300@pbx.example", false).contacts;
        state.contacts[0].rings_in_dnd = true;
        state.apply(AppAction::SipEvent(SipEvent::Call {
            call_id: 1,
            event: CallEvent::Incoming {
                line_id: id(1),
                number: call_number.to_owned(),
                name: None,
                diverted_from: None,
            },
        }));
        assert!(state.waiting_call().is_some());
        change(&mut state);
        !state
            .apply(AppAction::Ring)
            .iter()
            .any(|effect| matches!(effect, Effect::Play(Sound::Ringtone)))
    };
    assert!(!quiet("200", |_| ()));
    assert!(quiet("200", |state| state.dnd = true));
    assert!(!quiet("300", |state| state.dnd = true));
    assert!(quiet("200", |state| state.lines[0].dnd.enabled = true));
    assert!(!quiet("200", |state| state.lines[1].dnd.enabled = true));
}

#[test]
fn an_exception_is_the_choice_of_the_user() {
    let mut state = state_with_contact("300", false);
    state.contacts[0].from_pbx = true;
    state.apply(AppAction::ToggleRingsInDnd(7));
    assert_eq!(state.do_not_disturb().exceptions, ["300"]);
    assert_eq!(state.own_contacts().len(), 1, "so it is saved");
    state.apply(AppAction::ToggleRingsInDnd(7));
    assert!(state.do_not_disturb().exceptions.is_empty());
}

#[test]
fn the_pbx_is_told_once_about_every_change() {
    let mut state = told();
    let again = registration(id(1), RegistrationState::Registered);
    assert!(dialed(&mut state, again).is_empty(), "it knows");
    assert_eq!(dialed(&mut state, AppAction::ToggleDnd), on_line_1(OFF));
    let effects = state.apply(answer(OFF, Ok(())));
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Lines)]));
    assert!(!state.lines[0].dnd.told);
}

#[test]
fn a_change_of_mind_waits_for_the_code_on_its_way() {
    let mut state = two_lines();
    assert_eq!(dialed(&mut state, AppAction::ToggleDnd), on_line_1(ON));
    assert!(dialed(&mut state, AppAction::ToggleDnd).is_empty());
    assert_eq!(dialed(&mut state, answer(ON, Ok(()))), on_line_1(OFF));
}

#[test]
fn a_refused_code_is_shown_and_tried_again_only_after_a_change() {
    let mut state = two_lines();
    state.apply(AppAction::ToggleDnd);
    state.apply(answer(ON, Err("404 Not Found")));
    assert_eq!(
        state.notice_on_line(),
        Some("DND code *78 failed: 404 Not Found")
    );
    let again = registration(id(1), RegistrationState::Registered);
    assert!(dialed(&mut state, again).is_empty());
    assert!(dialed(&mut state, AppAction::ToggleDnd).is_empty());
    assert_eq!(dialed(&mut state, AppAction::ToggleDnd), on_line_1(ON));

    state.apply(answer(ON, Err("404 Not Found")));
    let corrected = saved(&state, |line| line.dnd.on_code = String::from("*60"));
    assert!(dialed(&mut state, corrected).is_empty(), "not registered");
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(dialed(&mut state, back), on_line_1("*60"));
}

#[test]
fn a_line_that_is_not_registered_is_told_when_it_is_back() {
    let mut state = two_lines();
    state.apply(registration(id(1), RegistrationState::Unregistered));
    assert!(dialed(&mut state, AppAction::ToggleDnd).is_empty());
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(dialed(&mut state, back), on_line_1(ON));
}

#[test]
fn nobody_waits_for_a_code_of_an_engine_that_died() {
    let mut state = two_lines();
    state.apply(AppAction::ToggleDnd);
    state.apply(AppAction::SipEvent(SipEvent::Stopped {
        reason: String::from("gone"),
    }));
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(dialed(&mut state, back), on_line_1(ON));
}

#[test]
fn the_dnd_of_one_line_is_told_like_the_one_of_the_phone() {
    let mut state = two_lines();
    let switched = saved(&state, |line| line.dnd.enabled = true);
    state.apply(switched);
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(dialed(&mut state, back), on_line_1(ON));
    state.apply(answer(ON, Ok(())));
    let quiet = |state: &AppState| state.lines_in_dnd().map(|l| l.id).collect::<Vec<_>>();
    assert_eq!(quiet(&state), [id(1)]);
    assert!(dialed(&mut state, AppAction::ToggleDnd).is_empty());
    state.lines[0].enabled = false;
    assert!(quiet(&state).is_empty(), "nobody calls it");
}

/// Otherwise the PBX would refuse the calls of this account for ever.
#[test]
fn a_pbx_that_is_left_is_told_that_it_is_over() {
    let mut state = told();
    let deleted = state.apply(AppAction::DeleteLine(0));
    let at = |wanted: fn(&Effect) -> bool| deleted.iter().position(wanted);
    let code =
        at(|e| matches!(e, Effect::Engine(c) if matches!(**c, SipCommand::DialFeatureCode { .. })));
    assert!(code.is_some() && code < at(|e| matches!(e, Effect::Unregister(_))));

    let mut state = told();
    let no_codes = saved(&state, |line| line.dnd.on_code.clear());
    assert_eq!(dialed(&mut state, no_codes), on_line_1(OFF));
    assert!(!state.lines[0].dnd.told);

    let mut state = told();
    let moved = saved(&state, |line| line.sip_server = String::from("new.example"));
    assert_eq!(dialed(&mut state, moved), on_line_1(OFF));
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(dialed(&mut state, back), on_line_1(ON), "the new one");
}

#[test]
fn a_renamed_line_keeps_what_its_pbx_knows() {
    let mut state = told();
    let renamed = saved(&state, |line| {
        line.label = String::from("Office");
        line.dnd.told = false;
    });
    assert!(dialed(&mut state, renamed).is_empty());
    assert!(state.lines[0].dnd.told);
}

#[test]
fn a_backup_does_not_know_what_the_pbx_was_told() {
    let selection = BackupSelection::default();
    let theirs = told();
    let bundle = || Box::new(theirs.to_export_bundle(selection));
    let mut fresh = AppState::new();
    let import = |bundle| AppAction::BundleImported { bundle, selection };
    fresh.apply(import(bundle()));
    assert!(!fresh.lines[0].dnd.told);

    let mut state = told();
    let mut without_line_1 = bundle();
    without_line_1.lines.as_mut().expect("lines").remove(0);
    assert_eq!(dialed(&mut state, import(without_line_1)), on_line_1(OFF));
}

#[test]
fn one_line_is_switched_by_itself() {
    let mut state = two_lines();
    let effects = state.apply(AppAction::ToggleLineDnd(1));
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Lines)]));
    assert_eq!(state.do_not_disturb().lines, [(id(2), DndSpan::default())]);
    assert_eq!(
        dialed(&mut state, AppAction::ToggleLineDnd(0)),
        on_line_1(ON)
    );
    assert!(!state.dnd, "not the whole phone");
    assert!(state.apply(AppAction::ToggleLineDnd(9)).is_empty());
}

/// The best way is tried by itself, and its absence is nobody's fault.
#[test]
fn it_ends_by_itself_after_the_time_of_the_setting() {
    let mut state = two_lines();
    let effects = state.apply(AppAction::SetDndMinutes(30));
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Config)]));
    assert_eq!(state.next_end(), None);
    let before = now_epoch_secs();
    state.apply(AppAction::ToggleDnd);
    let end = state.do_not_disturb().until(id(2)).expect("an end");
    assert!((before + 1800..=now_epoch_secs() + 1800).contains(&end));
    assert_eq!(state.next_end(), Some(end));
    assert!(state.apply(AppAction::EndWhatIsDue).is_empty(), "too early");

    state.dnd_until = Some(before);
    state.lines[1].dnd.enabled = true;
    state.lines[1].dnd.until = Some(end);
    state.apply(answer(ON, Ok(())));
    assert_eq!(
        dialed(&mut state, AppAction::EndWhatIsDue),
        on_line_1(OFF),
        "the PBX hears it too"
    );
    assert!(!state.dnd && state.lines[1].dnd.enabled);
    state.lines[1].dnd.until = Some(before);
    let effects = state.apply(AppAction::EndWhatIsDue);
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Lines)]));
    assert!(!state.lines[1].dnd.enabled);
    assert_eq!(state.next_end(), None);
    // As a file may have it: an end of something that is off would be due again and again.
    state.lines[1].dnd.until = Some(before);
    assert_eq!(state.next_end(), None);
}

#[test]
fn one_with_an_end_goes_on_after_a_restart_until_then() {
    let now = now_epoch_secs();
    for (at_start, until, begins) in [
        (DndAtStart::Off, now + 100, Some(Some(now + 100))),
        (DndAtStart::Off, now - 1, None),
        (DndAtStart::AsLeft, now + 100, Some(Some(now + 100))),
        (DndAtStart::AsLeft, now - 1, None),
        (DndAtStart::On, now - 1, Some(None)),
    ] {
        let mut before = AppState::new();
        before.dnd_at_start = at_start;
        (before.dnd, before.dnd_until) = (true, Some(until));
        let mut next = AppState::new();
        next.apply(AppAction::ConfigLoaded(Box::new(before.to_persisted())));
        let found = next.dnd.then_some(next.dnd_until);
        assert_eq!(found, begins, "{at_start:?}");
    }
}

/// No PBX has to say it: this phone knows it best.
#[test]
fn the_lamps_of_our_own_lines_show_it() {
    let mut state = two_lines();
    state.lines[1].extension = String::from("102");
    state.lines[1].sip_server = String::from("pbx.example");
    let own = address_on(&state.lines[1], "102");
    state.contacts = state_with_contact(&own, true).contacts;
    state.contacts[0].presence = Presence::Available;
    state.apply(AppAction::ToggleLineDnd(0));
    assert!(state.contacts[0].is_free(), "another line");
    state.apply(AppAction::ToggleLineDnd(1));
    assert!(state.contacts[0].is_in_dnd() && !state.contacts[0].is_free());
    state.contacts[0].presence = Presence::Busy;
    assert!(!state.contacts[0].is_in_dnd(), "the call says more");
    state.contacts[0].presence = Presence::Available;
    state.apply(AppAction::ToggleLineDnd(1));
    assert!(state.contacts[0].is_free());
    state.apply(AppAction::ToggleDnd);
    assert!(state.contacts[0].is_in_dnd(), "the whole phone");
}
