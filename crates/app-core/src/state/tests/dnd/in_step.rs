//! A PBX that keeps Do Not Disturb in step with the line, and the codes for one that cannot.

use super::*;
use sip_core::NoPbxDnd;

/// Line 1 as [`told`], but with a PBX that keeps in step instead of codes.
fn in_step() -> AppState {
    let mut state = two_lines();
    state.lines[0].dnd.sync = true;
    state
}

/// What a PBX that keeps in step is asked for because of an action.
fn asked(state: &mut AppState, action: AppAction) -> Vec<(LineId, bool)> {
    let effects = state.apply(action).into_iter();
    let asked = effects.filter_map(|effect| match effect {
        Effect::Engine(command) => match *command {
            SipCommand::SetPbxDnd { line_id, on } => Some((line_id, on)),
            SipCommand::DialFeatureCode { .. } => panic!("no code is dialed on such a line"),
            _ => None,
        },
        _ => None,
    });
    asked.collect()
}

fn pbx_says(on: bool) -> AppAction {
    pbx_answers(Ok(on))
}

fn pbx_answers(state: Result<bool, NoPbxDnd>) -> AppAction {
    AppAction::SipEvent(SipEvent::PbxDnd {
        line_id: id(1),
        state,
    })
}

fn not_offered() -> AppAction {
    pbx_answers(Err(NoPbxDnd::NotOffered(String::from("489 Bad Event"))))
}

fn refused() -> AppAction {
    pbx_answers(Err(NoPbxDnd::Refused(String::from("500 Failure"))))
}

#[test]
fn a_pbx_in_step_is_asked_and_says_what_holds() {
    let mut state = in_step();
    assert_eq!(asked(&mut state, AppAction::ToggleDnd), [(id(1), true)]);
    assert!(asked(&mut state, pbx_says(true)).is_empty());
    assert!(
        !state.lines[0].dnd.enabled,
        "the phone has it, not the line"
    );
    assert_eq!(asked(&mut state, AppAction::ToggleDnd), [(id(1), false)]);
    // A change of mind does not wait for the answer.
    assert_eq!(asked(&mut state, AppAction::ToggleDnd), [(id(1), true)]);
    assert!(asked(&mut state, pbx_says(true)).is_empty());
    assert!(state.dnd && state.lines[0].dnd.told);
}

#[test]
fn a_change_from_another_phone_is_taken_over() {
    let mut state = in_step();
    for on in [true, false] {
        assert!(asked(&mut state, pbx_says(on)).is_empty());
        assert_eq!(state.lines[0].dnd.enabled, on);
        assert!(asked(&mut state, pbx_says(on)).is_empty(), "again");
    }
    // The phone stays quiet, and the two phones do not quarrel about the PBX.
    state.apply(AppAction::ToggleDnd);
    state.apply(pbx_says(true));
    assert!(asked(&mut state, pbx_says(false)).is_empty());
    let again = registration(id(1), RegistrationState::Registered);
    assert!(asked(&mut state, again).is_empty());
    assert!(state.dnd && !state.lines[0].dnd.enabled);
    assert!(asked(&mut state, AppAction::ToggleDnd).is_empty());
    assert_eq!(asked(&mut state, AppAction::ToggleDnd), [(id(1), true)]);
}

#[test]
fn what_the_pbx_does_not_take_does_not_hold() {
    let mut state = in_step();
    assert_eq!(
        asked(&mut state, AppAction::ToggleLineDnd(0)),
        [(id(1), true)]
    );
    assert!(asked(&mut state, pbx_says(false)).is_empty());
    assert!(!state.lines[0].dnd.enabled);
}

#[test]
fn a_state_that_the_pbx_refuses_is_shown_once_and_the_next_one_is_tried() {
    let mut state = in_step();
    let toggle = || AppAction::ToggleLineDnd(0);
    assert_eq!(asked(&mut state, toggle()), [(id(1), true)]);
    assert!(asked(&mut state, refused()).is_empty());
    let notice = "DND is not in step with the PBX: 500 Failure";
    assert_eq!(state.notice_on_line(), Some(notice));
    assert!(state.lines[0].dnd.enabled, "it still holds here");
    state.call_notice = None;
    state.apply(refused());
    let again = registration(id(1), RegistrationState::Registered);
    assert!(asked(&mut state, again).is_empty());
    assert_eq!(state.notice_on_line(), None);
    assert_eq!(asked(&mut state, toggle()), [(id(1), false)]);
}

#[test]
fn the_codes_take_the_place_of_a_pbx_that_cannot_keep_in_step() {
    let mut state = in_step();
    assert_eq!(asked(&mut state, AppAction::ToggleDnd), [(id(1), true)]);
    assert_eq!(dialed(&mut state, not_offered()), on_line_1(ON));
    assert_eq!(state.notice_on_line(), None);
    assert!(dialed(&mut state, not_offered()).is_empty(), "on its way");
    state.apply(answer(ON, Ok(())));
    assert!(state.lines[0].dnd.told);
    assert_eq!(dialed(&mut state, AppAction::ToggleDnd), on_line_1(OFF));
    state.apply(answer(OFF, Ok(())));

    // Without codes nobody is told, and nobody is bothered with that.
    state.lines[0].dnd.off_code.clear();
    assert!(asked(&mut state, AppAction::ToggleDnd).is_empty());
    assert_eq!(state.notice_on_line(), None);

    // The PBX has learnt it since then: what it says first is not somebody's wish.
    assert_eq!(asked(&mut state, pbx_says(false)), [(id(1), true)]);
    assert!(asked(&mut state, pbx_says(true)).is_empty());
    assert!(state.dnd && state.lines[0].dnd.told);
}

#[test]
fn a_pbx_told_by_code_hears_the_end_from_a_line_that_goes() {
    let mut state = in_step();
    state.apply(AppAction::ToggleDnd);
    state.apply(not_offered());
    state.apply(answer(ON, Ok(())));
    let renamed = saved(&state, |line| line.label = String::from("Office"));
    assert!(dialed(&mut state, renamed).is_empty());
    assert!(state.lines[0].dnd.told);
    assert_eq!(dialed(&mut state, AppAction::DeleteLine(0)), on_line_1(OFF));
}

#[test]
fn a_line_that_is_to_keep_in_step_begins_anew() {
    let mut state = told();
    let switched = saved(&state, |line| line.dnd.sync = true);
    assert_eq!(dialed(&mut state, switched), on_line_1(OFF));
    assert!(!state.lines[0].dnd.told);
    let back = registration(id(1), RegistrationState::Registered);
    assert_eq!(asked(&mut state, back), [(id(1), true)]);
    state.apply(pbx_says(true));
    let renamed = saved(&state, |line| line.label = String::from("Office"));
    state.apply(renamed);
    assert!(state.lines[0].dnd.told);
}
