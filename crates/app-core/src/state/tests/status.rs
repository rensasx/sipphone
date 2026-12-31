//! The statuses of the user.

use super::*;
use crate::models::{BackupSelection, DndAtStart};
use sip_core::{UserActivity, UserStatus};

fn saved(text: &str, dnd: bool, minutes: u32) -> SavedStatus {
    SavedStatus {
        activity: UserActivity::Meeting,
        text: text.to_owned(),
        dnd,
        minutes,
    }
}

/// The user may choose from: a plain one, one with Do Not Disturb, and one that ends.
fn with_statuses() -> AppState {
    let mut state = AppState::new();
    state.statuses = vec![
        saved("plain", false, 0),
        saved("quiet", true, 0),
        saved("short", true, 60),
    ];
    state
}

/// The same as [`with_statuses`] has at this place.
fn choose(place: usize) -> AppAction {
    AppAction::ChooseStatus(Some(with_statuses().statuses.swap_remove(place)))
}

fn text(state: &AppState) -> Option<String> {
    state.user_status().map(|status| status.text)
}

#[test]
fn a_status_is_made_changed_and_removed() {
    let mut state = AppState::new();
    assert!(!state.statuses.is_empty(), "there are some to begin with");
    let first = state.statuses.len();
    let save = |index, text: &str| AppAction::SaveStatus {
        index,
        status: saved(text, false, 0),
    };
    let effects = state.apply(save(None, "  back \n at two  "));
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Config)]));
    assert_eq!(state.statuses[first].text, "back at two");
    state.apply(save(Some(first), &"ą".repeat(200)));
    let length = state.statuses[first].text.chars().count();
    assert_eq!(length, sip_core::MAX_STATUS_CHARS);
    assert!(state.apply(save(Some(99), "nobody")).is_empty());
    assert!(state.apply(AppAction::DeleteStatus(99)).is_empty());
    state.apply(AppAction::DeleteStatus(first));
    assert_eq!(state.statuses.len(), first);
}

#[test]
fn the_chosen_status_is_told_until_another_or_none_is_chosen() {
    let mut state = with_statuses();
    assert_eq!(state.user_status(), None);
    let effects = state.apply(choose(0));
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Config)]));
    let told = UserStatus {
        activity: UserActivity::Meeting,
        text: String::from("plain"),
    };
    assert_eq!(state.user_status(), Some(told));
    assert!(!state.dnd);
    // It is a copy: what becomes of the list does not change what everybody was told.
    state.apply(AppAction::DeleteStatus(0));
    assert_eq!(text(&state).as_deref(), Some("plain"));
    state.apply(AppAction::ChooseStatus(None));
    assert_eq!(state.user_status(), None);
}

#[test]
fn do_not_disturb_comes_and_goes_with_its_status_only() {
    let mut state = with_statuses();
    state.apply(choose(1));
    assert!(state.dnd);
    state.apply(choose(0));
    assert!(!state.dnd);

    // One that was on before is the user's own.
    state.apply(AppAction::ToggleDnd);
    state.apply(choose(1));
    state.apply(AppAction::ChooseStatus(None));
    assert!(state.dnd);
    state.apply(AppAction::ToggleDnd);

    // Switched by hand it has nothing to do with the status any more.
    state.apply(choose(1));
    state.apply(AppAction::ToggleDnd);
    assert!(!state.dnd && state.status.is_some());
    state.apply(AppAction::ToggleDnd);
    state.apply(AppAction::ChooseStatus(None));
    assert!(state.dnd);
}

#[test]
fn a_status_ends_by_itself_with_its_do_not_disturb() {
    let mut state = with_statuses();
    state.apply(choose(2));
    let end = state.next_end().expect("an end");
    assert!(end > now_epoch_secs() + 3500);
    assert_eq!(state.dnd_until, Some(end));
    if let Some(status) = &mut state.status {
        status.until = Some(1);
    }
    let effects = state.apply(AppAction::EndWhatIsDue);
    assert!(matches!(effects[..], [Effect::Save(StoredFile::Config)]));
    assert!(state.status.is_none() && !state.dnd);
}

#[test]
fn a_status_outlives_a_restart_but_not_its_end() {
    let restarted = |state: &AppState| {
        let mut next = AppState::new();
        next.apply(AppAction::ConfigLoaded(Box::new(state.to_persisted())));
        next
    };
    let mut state = with_statuses();
    state.apply(choose(2));
    let next = restarted(&state);
    assert_eq!(next.status, state.status);
    assert_eq!(next.statuses, state.statuses);
    assert!(next.dnd, "it ends by itself, so it is not forgotten");

    state.apply(choose(1));
    let mut next = restarted(&state);
    assert!(
        !next.dnd && next.status.is_some(),
        "off, as the setting says"
    );
    next.apply(AppAction::ToggleDnd);
    next.apply(AppAction::ChooseStatus(None));
    assert!(next.dnd);
    state.dnd_at_start = DndAtStart::On;
    let mut next = restarted(&state);
    next.apply(AppAction::ChooseStatus(None));
    assert!(next.dnd, "the setting wants it, not the status");

    if let Some(status) = &mut state.status {
        status.until = Some(1);
    }
    assert_eq!(restarted(&state).status, None);
}

#[test]
fn a_backup_brings_the_statuses_but_not_the_one_that_holds() {
    let mut theirs = with_statuses();
    theirs.apply(choose(1));
    let selection = BackupSelection::default();
    let bundle = Box::new(theirs.to_export_bundle(selection));
    let mut state = AppState::new();
    state.apply(AppAction::BundleImported { bundle, selection });
    assert_eq!(state.statuses, theirs.statuses);
    assert_eq!(state.status, None);
}

#[test]
fn a_file_with_no_status_of_any_kind_is_read() {
    let state = AppState::new();
    let text = toml::to_string(&state.to_persisted()).expect("serialize");
    assert!(text.contains("[[statuses]]"));
    let before = text.split("[[statuses]]").next().expect("the settings");
    let config: crate::models::PersistedConfig = toml::from_str(before).expect("an old file");
    assert_eq!(config.prefs.statuses, state.statuses);
    assert_eq!(config.prefs.status, None);
}

#[test]
fn what_colleagues_say_is_shown_and_forgotten_with_the_line() {
    let mut state = state_with_line();
    state.contacts = state_with_contact("1002@pbx.example", true).contacts;
    let line = state.lines[0].id;
    let lunch = UserStatus {
        activity: UserActivity::Meal,
        text: String::from("back at one"),
    };
    let told = |status| {
        AppAction::SipEvent(SipEvent::Reachability {
            line_id: line,
            target: String::from("1002@pbx.example"),
            reach: Reach::Reachable,
            status,
        })
    };
    state.apply(told(Some(lunch.clone())));
    assert_eq!(state.contacts[0].status_now(), Some(&lunch));
    state.apply(told(None));
    assert_eq!(state.contacts[0].status_now(), None);
    state.apply(told(Some(lunch)));
    state.apply(registration(line, RegistrationState::Unregistered));
    assert_eq!(state.contacts[0].status_now(), None);
}
