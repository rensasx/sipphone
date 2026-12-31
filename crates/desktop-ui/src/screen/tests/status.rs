//! The menu of the status on the display and its form in Settings.

use super::*;
use app_core::{SavedStatus, UserActivity};

#[test]
fn choosing_a_status_closes_its_menu() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::ToggleLineMenu);
    phone.act(ScreenAction::ToggleStatusMenu);
    assert!(phone.screen.status_menu_open && !phone.screen.line_menu_open);
    let first = phone.app.statuses[0].clone();
    phone.act(ScreenAction::App(AppAction::ChooseStatus(Some(first))));
    assert!(phone.app.status.is_some() && !phone.screen.status_menu_open);

    phone.act(ScreenAction::ToggleStatusMenu);
    phone.act(ScreenAction::EscapePressed);
    assert!(!phone.screen.status_menu_open);
}

#[test]
fn a_status_in_own_words_is_told_without_being_saved() {
    let mut phone = Phone::new();
    let saved = phone.app.statuses.clone();
    phone.act(ScreenAction::ToggleStatusMenu);
    phone.act(ScreenAction::OwnStatusChanged(String::from("  ")));
    assert!(phone.act(ScreenAction::TellOwnStatus).is_empty());
    phone.act(ScreenAction::OwnStatusChanged(String::from("back at two")));
    phone.act(ScreenAction::TellOwnStatus);
    let told = phone.app.status.as_ref().expect("a status");
    assert_eq!(told.text, "back at two");
    assert_eq!(phone.app.statuses, saved);
    assert!(phone.screen.own_status.is_empty() && !phone.screen.status_menu_open);
}

#[test]
fn a_status_is_made_and_changed_in_a_form() {
    let mut phone = Phone::new();
    let before = phone.app.statuses.len();
    phone.act(ScreenAction::EditStatusList);
    assert!(phone.screen.settings_open);
    assert_eq!(phone.screen.settings_tab, SettingsTab::Calls);
    // Without a form there is nothing to change.
    phone.act(ScreenAction::ToggleStatusDnd);
    phone.act(ScreenAction::EditStatus(None));
    phone.act(ScreenAction::SetStatusActivity(UserActivity::Travel));
    phone.act(ScreenAction::SetStatusText(String::from("on the road")));
    phone.act(ScreenAction::ToggleStatusDnd);
    phone.act(ScreenAction::SetStatusMinutes(120));
    phone.act(ScreenAction::SaveStatusForm);
    let made = SavedStatus {
        activity: UserActivity::Travel,
        text: String::from("on the road"),
        dnd: true,
        minutes: 120,
    };
    assert_eq!(phone.app.statuses.last(), Some(&made));
    assert!(phone.screen.status_form.is_none());

    phone.act(ScreenAction::EditStatus(Some(before)));
    phone.act(ScreenAction::ToggleStatusDnd);
    phone.act(ScreenAction::CancelStatusForm);
    assert_eq!(phone.app.statuses[before], made);
    phone.act(ScreenAction::EditStatus(Some(before)));
    phone.act(ScreenAction::ToggleStatusDnd);
    phone.act(ScreenAction::SaveStatusForm);
    assert!(!phone.app.statuses[before].dnd);

    // The place means another status once one is gone.
    phone.act(ScreenAction::EditStatus(Some(before)));
    phone.act(ScreenAction::App(AppAction::DeleteStatus(0)));
    assert!(phone.screen.status_form.is_none());
    phone.act(ScreenAction::EditStatus(Some(99)));
    assert!(phone.screen.status_form.is_none());
}
