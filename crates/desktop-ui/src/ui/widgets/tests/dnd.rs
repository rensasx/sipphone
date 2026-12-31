//! Do Not Disturb: the display has it for every line, the list of lines for each.

use super::*;
use app_core::{Contact, Presence, Reach, SipLine};

fn two_lines() -> Both {
    let mut state = Both::new(Language::En);
    for number in [1, 2] {
        let id = LineId::from_u128(number.try_into().expect("small"));
        let mut line = SipLine::new_template(id, number);
        line.label = format!("Office {number}");
        line.enabled = true;
        state.app.lines.push(line);
    }
    state
}

/// The display has room for so much, and so has the menu in the main window.
const SIZE: iced::Size = iced::Size::new(400.0, 260.0);

fn screen(view: iced::Element<'_, ScreenAction>) -> iced_test::Simulator<'_, ScreenAction> {
    iced_test::Simulator::with_size(iced::Settings::default(), SIZE, view)
}

#[test]
fn the_display_says_where_it_is_on() {
    let mut state = two_lines();
    let shows = |state: &Both, words: &str| {
        let view = display_unit::view(state.view(), state.palette());
        screen(view).find(words).is_ok()
    };
    assert!(shows(&state, "Ready"));
    // The other line is the selected one.
    state.app.apply(AppAction::ToggleLineDnd(1));
    assert!(shows(&state, "DND: Office 2"));
    state.app.apply(AppAction::ToggleLineDnd(0));
    assert!(shows(&state, "DND: Office 1, Office 2"));
    state.app.apply(AppAction::ToggleDnd);
    assert!(shows(&state, "DND: all lines"));
}

fn pressed(view: iced::Element<'_, ScreenAction>) -> Vec<ScreenAction> {
    let mut screen = screen(view);
    screen.click("DND").expect("the chip");
    screen.into_messages().collect()
}

#[test]
fn the_display_switches_every_line_and_the_list_a_single_one() {
    let mut state = two_lines();
    let p = state.palette();
    let everywhere = pressed(display_unit::view(state.view(), p));
    let [ScreenAction::App(AppAction::ToggleDnd)] = everywhere[..] else {
        panic!("{everywhere:?}");
    };
    // One line, so there is one chip in the list.
    state.app.lines.truncate(1);
    let single = pressed(top_bar::line_menu_popover(state.view(), p));
    let [ScreenAction::App(AppAction::ToggleLineDnd(0))] = single[..] else {
        panic!("{single:?}");
    };
    // While it holds everywhere, a single line cannot be taken out, nor picked by a slip.
    state.app.apply(AppAction::ToggleDnd);
    let nothing = pressed(top_bar::line_menu_popover(state.view(), p));
    let is_dnd = |a: &ScreenAction| matches!(a, ScreenAction::App(AppAction::ToggleLineDnd(_)));
    assert!(!nothing.iter().any(is_dnd), "{nothing:?}");
}

#[test]
fn the_lamp_of_a_contact_tells_that_it_takes_no_calls() {
    let mut state = Both::new(Language::En);
    state.app.apply(AppAction::AddContact {
        name: String::from("Alice"),
        number: String::from("101"),
    });
    let p = state.palette();
    let s = i18n::strings(Language::En);
    let contact = &mut state.app.contacts[0];
    contact.presence = Presence::Available;
    contact.reach = Reach::DoNotDisturb;
    let shown = |contact: &Contact| {
        let (lamp, _, words) = console::blf_visuals(contact, state.app.blf_timers, p, s);
        (lamp, words)
    };
    assert_eq!(shown(&state.app.contacts[0]), (p.danger, "DND".to_owned()));
}
