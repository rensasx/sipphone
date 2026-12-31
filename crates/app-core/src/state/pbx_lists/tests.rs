use sip_core::{ListMember, ListUpdate, PbxList, Reach};

use super::*;

const LINE: LineId = LineId::from_u128(1);
const SAME_PBX: LineId = LineId::from_u128(2);
const OTHER_PBX: LineId = LineId::from_u128(3);
const BOTH: [PbxList; 2] = [PbxList::Extensions, PbxList::Parking];

fn line_at(id: LineId, host: &str) -> SipLine {
    let mut line = SipLine::new_template(id, 1);
    line.domain = host.to_owned();
    line.status = LineStatus::Registered;
    line
}

/// Three lines, two of them on one PBX; the first one is selected and was asked for its lists.
fn asked() -> AppState {
    let mut state = AppState::new();
    state.lines = vec![
        line_at(LINE, "pbx.example"),
        line_at(SAME_PBX, "pbx.example"),
        line_at(OTHER_PBX, "other.example"),
    ];
    state.apply(AppAction::AddContact {
        name: String::from("Alice"),
        number: String::from("1001@pbx.example"),
    });
    state.begin_lists(Some(LINE), &BOTH);
    state
}

fn member(number: &str, presence: Option<Presence>, reach: Option<Reach>) -> ListMember {
    ListMember {
        number: number.to_owned(),
        name: None,
        presence,
        reach,
        status: None,
    }
}

fn tell(state: &mut AppState, list: PbxList, update: ListUpdate) {
    state.apply(AppAction::SipEvent(SipEvent::List {
        line_id: LINE,
        list,
        update,
    }));
}

fn lamps(state: &mut AppState, full: bool, members: &[(&str, Presence)]) {
    let members = members
        .iter()
        .map(|(number, presence)| member(number, Some(*presence), None))
        .collect();
    tell(
        state,
        PbxList::Extensions,
        ListUpdate::Members { full, members },
    );
}

fn parked(state: &mut AppState, full: bool, members: &[(&str, Presence)]) {
    let members = members
        .iter()
        .map(|(number, presence)| member(number, Some(*presence), None))
        .collect();
    tell(
        state,
        PbxList::Parking,
        ListUpdate::Members { full, members },
    );
}

fn numbers(state: &AppState) -> Vec<&str> {
    state.contacts.iter().map(|c| c.number.as_str()).collect()
}

fn find<'a>(state: &'a AppState, number: &str) -> &'a Contact {
    let found = state.contacts.iter().find(|c| c.number == number);
    found.expect("the contact")
}

#[test]
fn the_extensions_of_the_pbx_join_the_users_contacts_but_are_not_saved() {
    let mut state = asked();
    lamps(
        &mut state,
        true,
        &[("1001", Presence::Busy), ("1002", Presence::Available)],
    );
    assert_eq!(numbers(&state), ["1001@pbx.example", "1002@pbx.example"]);
    assert_eq!(state.contacts[0].name, "Alice", "the user's name stays");
    assert_eq!(state.contacts[0].presence, Presence::Busy);
    assert_eq!(state.contacts[1].name, "1002");
    let saved = state.own_contacts();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Alice");
}

#[test]
fn an_extension_the_pbx_removes_goes_and_a_change_touches_only_its_own() {
    let mut state = asked();
    lamps(
        &mut state,
        true,
        &[("1002", Presence::Available), ("1003", Presence::Available)],
    );
    lamps(&mut state, false, &[("1003", Presence::Ringing)]);
    assert_eq!(
        find(&state, "1002@pbx.example").presence,
        Presence::Available
    );
    assert_eq!(find(&state, "1003@pbx.example").presence, Presence::Ringing);
    lamps(&mut state, true, &[("1003", Presence::Available)]);
    assert_eq!(numbers(&state), ["1001@pbx.example", "1003@pbx.example"]);
}

#[test]
fn an_unreachable_extension_is_offline_whichever_list_comes_first() {
    for lamps_first in [true, false] {
        let mut state = asked();
        let reach = ListUpdate::Members {
            full: true,
            members: vec![member("1002", None, Some(Reach::Unreachable))],
        };
        if lamps_first {
            lamps(&mut state, true, &[("1002", Presence::Available)]);
            tell(&mut state, PbxList::Extensions, reach);
        } else {
            tell(&mut state, PbxList::Extensions, reach);
            lamps(&mut state, true, &[("1002", Presence::Available)]);
        }
        let shown = find(&state, "1002@pbx.example").reach;
        assert_eq!(shown, Reach::Unreachable, "{lamps_first}");
    }
}

#[test]
fn contacts_are_watched_alone_only_when_the_list_does_not_tell_them() {
    let alone = |state: &AppState| state.contacts_watched_alone().count();
    let mut state = asked();
    assert_eq!(alone(&state), 0, "the PBX has not answered yet");
    lamps(&mut state, true, &[("1002", Presence::Available)]);
    assert_eq!(alone(&state), 1, "Alice is not on the list");
    lamps(
        &mut state,
        true,
        &[("1001", Presence::Available), ("1002", Presence::Available)],
    );
    assert_eq!(alone(&state), 0);
    tell(&mut state, PbxList::Extensions, ListUpdate::WithoutPresence);
    assert_eq!(alone(&state), 2, "only that way it is known who is offline");
    tell(&mut state, PbxList::Extensions, ListUpdate::Unavailable);
    assert_eq!(numbers(&state), ["1001@pbx.example"]);
    assert_eq!(alone(&state), 1, "as with a PBX without lists");
}

#[test]
fn changing_an_extension_makes_it_the_users_own_and_deleting_gives_it_back() {
    let mut state = asked();
    lamps(&mut state, true, &[("1002", Presence::Busy)]);
    let id = find(&state, "1002@pbx.example").id;
    state.apply(AppAction::ToggleFavoriteContact(id));
    assert_eq!(state.own_contacts().len(), 2);
    state.apply(AppAction::DeleteContact(id));
    assert_eq!(state.own_contacts().len(), 1);
    let back = find(&state, "1002@pbx.example");
    assert!(!back.favorite);
    assert_eq!(back.presence, Presence::Busy, "the PBX still reports it");
}

#[test]
fn adding_a_listed_number_does_not_show_it_twice() {
    let mut state = asked();
    lamps(&mut state, true, &[("1002", Presence::Busy)]);
    state.apply(AppAction::AddContact {
        name: String::from("Bob"),
        number: String::from("1002@pbx.example"),
    });
    assert_eq!(state.contacts.len(), 2);
    let bob = find(&state, "1002@pbx.example");
    assert_eq!((bob.name.as_str(), bob.presence), ("Bob", Presence::Busy));
    assert!(bob.listed);
}

#[test]
fn a_reloaded_contacts_file_keeps_the_lamps_and_the_extensions_of_the_pbx() {
    let mut state = asked();
    lamps(
        &mut state,
        true,
        &[("1001", Presence::Busy), ("1002", Presence::Available)],
    );
    let mut saved = state.own_contacts();
    saved[0].presence = Presence::Unknown;
    saved[0].listed = false;
    state.apply(AppAction::ContactsLoaded(saved));
    assert_eq!(numbers(&state), ["1001@pbx.example", "1002@pbx.example"]);
    assert_eq!(state.contacts[0].presence, Presence::Busy);
    assert_ne!(state.contacts[0].id, state.contacts[1].id);
}

#[test]
fn another_line_shows_its_own_pbx() {
    let mut state = asked();
    lamps(&mut state, true, &[("1002", Presence::Busy)]);
    parked(&mut state, true, &[("701", Presence::Busy)]);

    let place = state.parked_calls().next().expect("a parked call").clone();

    // A line of the same PBX: the names stay, the states are asked for anew.
    state.active_line = 1;
    state.begin_lists(Some(SAME_PBX), &BOTH);
    assert_eq!(numbers(&state), ["1001@pbx.example", "1002@pbx.example"]);
    assert_eq!(find(&state, "1002@pbx.example").presence, Presence::Unknown);
    assert_eq!(
        state.parked_calls().next(),
        Some(&place),
        "the parked call keeps its time"
    );
    lamps(&mut state, true, &[("1009", Presence::Busy)]);
    assert_eq!(state.contacts.len(), 2, "a late report of the first line");

    // A line of another PBX: only the user's own contacts stay.
    state.active_line = 2;
    state.begin_lists(Some(OTHER_PBX), &BOTH);
    assert_eq!(numbers(&state), ["1001@pbx.example"]);
    assert!(state.parking_places().is_none());
}

#[test]
fn a_parked_call_is_seen_with_its_place_and_time_until_it_is_taken_back() {
    let mut state = asked();
    assert!(state.parking_places().is_none());
    parked(
        &mut state,
        true,
        &[("701", Presence::Busy), ("702", Presence::Available)],
    );
    assert_eq!(state.parking_places().map(<[_]>::len), Some(2));
    let place = state.parked_calls().next().expect("a parked call").clone();
    assert_eq!(place.number, "701@pbx.example");
    assert_eq!(place.title(), "701");
    assert_eq!(place.parked_secs(), Some(0));

    // Told again, it still stands there since the same moment.
    parked(&mut state, false, &[("701", Presence::Busy)]);
    assert_eq!(state.parked_calls().next(), Some(&place));

    // Whatever the PBX calls it, somebody waits there.
    parked(&mut state, false, &[("701", Presence::OnHold)]);
    assert_eq!(state.parked_calls().next(), Some(&place));

    parked(&mut state, false, &[("701", Presence::Available)]);
    assert_eq!(state.parked_calls().count(), 0);
    assert_eq!(state.parking_places().map(<[_]>::len), Some(2));
    tell(&mut state, PbxList::Parking, ListUpdate::Unavailable);
    assert!(state.parking_places().is_none());
}
