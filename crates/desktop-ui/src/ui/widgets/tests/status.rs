//! The status of the user on the display, and those of others at the contacts.

use super::*;
use app_core::{Contact, Presence, SavedStatus, UserActivity, UserStatus};

const SIZE: iced::Size = iced::Size::new(400.0, 760.0);

fn screen(view: iced::Element<'_, ScreenAction>) -> iced_test::Simulator<'_, ScreenAction> {
    iced_test::Simulator::with_size(iced::Settings::default(), SIZE, view)
}

#[test]
fn the_display_shows_the_status_and_opens_the_menu() {
    for (language, set, busy) in [
        (Language::En, "Set a status ▾", "Busy ▾"),
        (Language::Lt, "Nustatyti būseną ▾", "Užsiėmęs ▾"),
    ] {
        let mut state = Both::new(language);
        let pressed = |state: &Both, words: &str| {
            let mut screen = screen(display_unit::view(state.view(), state.palette()));
            screen.click(words).expect(words);
            screen.into_messages().collect::<Vec<_>>()
        };
        let opens = pressed(&state, set);
        assert!(matches!(opens[..], [ScreenAction::ToggleStatusMenu]));
        let status = SavedStatus {
            activity: UserActivity::Busy,
            ..SavedStatus::default()
        };
        state.app.apply(AppAction::ChooseStatus(Some(status)));
        pressed(&state, busy);
    }
}

#[test]
fn a_click_in_the_menu_tells_that_status_or_none() {
    let state = Both::new(Language::En);
    let chosen = |words: &str| {
        let mut screen = screen(user_status::popover(state.view(), state.palette()));
        screen.click(words).expect(words);
        match screen.into_messages().next() {
            Some(ScreenAction::App(AppAction::ChooseStatus(chosen))) => chosen,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(chosen("No status"), None);
    let meeting = chosen("Meeting").expect("a status");
    assert_eq!(meeting.activity, UserActivity::Meeting);
    assert!(meeting.dnd && meeting.minutes == 60);
}

#[test]
fn a_contact_shows_what_the_person_says() {
    let mut state = Both::new(Language::En);
    state.app.apply(AppAction::AddContact {
        name: String::from("Alice"),
        number: String::from("101"),
    });
    state.app.contacts[0].presence = Presence::Available;
    let words = |contact: &Contact| {
        let s = i18n::strings(Language::En);
        console::blf_visuals(contact, state.app.blf_timers, state.palette(), s).2
    };
    let mut contact = state.app.contacts[0].clone();
    let lamp = words(&contact);
    for (activity, text, shown) in [
        (UserActivity::Available, "", lamp.clone()),
        (
            UserActivity::Available,
            "ask me",
            format!("{lamp} · ask me"),
        ),
        (UserActivity::Meal, "", format!("{lamp} · Meal")),
        (
            UserActivity::Meal,
            "until one",
            format!("{lamp} · until one"),
        ),
    ] {
        let text = text.to_owned();
        contact.status = Some(UserStatus { activity, text });
        assert_eq!(words(&contact), shown);
    }
}

#[test]
fn lengths_and_ends_are_in_words() {
    let s = i18n::strings(Language::En);
    let lengths = [0, 15, 60, 90, 480].map(|minutes| clock::length(minutes, s));
    assert_eq!(
        lengths,
        ["until I end it", "15 min", "1 h", "90 min", "8 h"]
    );
    assert_eq!(clock::until(None, s), None);
    let another_day = clock::until(Some(0), s).expect("a time");
    assert!(another_day.starts_with("until 01-01 ") || another_day.starts_with("until 12-31 "));
    assert_eq!(clock::until(Some(u64::MAX), s), None);
}
