//! The address book and its BLF lamps.

use super::*;

/// Replaces the name and number of contact 7.
fn change(state: &mut AppState, name: &str, number: &str) {
    state.apply(AppAction::ChangeContact {
        id: 7,
        name: name.to_owned(),
        number: number.to_owned(),
    });
}

#[test]
fn locked_contact_cannot_be_deleted() {
    let mut state = AppState::new();
    state.contacts.push(Contact {
        id: 42,
        name: String::from("NOC"),
        role: String::from("Support"),
        number: String::from("911"),
        favorite: true,
        rings_in_dnd: false,
        locked: true,
        blf_subscribe: false,
        presence: Presence::Unknown,
        presence_since: None,
        blf_note: None,
        reach: Reach::default(),
        status: None,
        own: None,
        from_pbx: false,
        listed: false,
    });
    state.apply(AppAction::DeleteContact(42));
    assert_eq!(state.contacts.len(), 1);
}

#[test]
fn a_changed_contact_keeps_its_id_and_position() {
    let mut state = state_with_contact("1001", false);
    change(&mut state, " Reception ", "1002@pbx.example");

    assert_eq!(state.contacts.len(), 1);
    let c = &state.contacts[0];
    assert_eq!(
        (c.id, c.name.as_str(), c.number.as_str()),
        (7, "Reception", "1002@pbx.example")
    );
    assert!(c.blf_subscribe, "a user@host number gets BLF");
    assert_eq!(
        c.presence,
        Presence::Unknown,
        "a changed number forgets the old lamp"
    );
    assert!(c.favorite, "other fields stay");
}

#[test]
fn an_empty_name_or_number_is_not_saved() {
    let mut state = state_with_contact("1001", false);
    change(&mut state, "Dev", "  ");
    change(&mut state, "", "1002");
    assert_eq!(state.contacts[0].number, "1001");
    state.apply(AppAction::AddContact {
        name: String::from("Alice"),
        number: String::from(" "),
    });
    assert_eq!(state.contacts.len(), 1);
}

#[test]
fn an_unchanged_number_keeps_the_live_lamp() {
    let mut state = state_with_contact("1001@pbx.example", true);
    change(&mut state, "Renamed", "1001@pbx.example");
    assert_eq!(state.contacts[0].presence, Presence::Busy);
}

#[test]
fn blf_reports_count_only_from_the_selected_line() {
    let mut state = state_with_contact("1001@pbx.example", true);
    state.contacts[0].presence = Presence::Unknown;
    let mut a = crate::SipLine::new_template(LineId::from_u128(1), 1);
    a.enabled = true;
    let mut b = crate::SipLine::new_template(LineId::from_u128(2), 2);
    b.enabled = true;
    state.lines = vec![a, b];
    state.active_line = 1;

    let report = |line_id, presence| {
        AppAction::SipEvent(crate::SipEvent::Blf {
            line_id,
            target: String::from("1001@pbx.example"),
            presence,
            note: None,
        })
    };
    state.apply(report(LineId::from_u128(1), Presence::Busy));
    assert_eq!(
        state.contacts[0].presence,
        Presence::Unknown,
        "line 1 is not selected"
    );
    state.apply(report(LineId::from_u128(2), Presence::Ringing));
    assert_eq!(state.contacts[0].presence, Presence::Ringing);
}

#[test]
fn greying_keeps_only_the_listed_lamps() {
    let mut state = state_with_contact("1001@pbx.example", true);
    state.reset_blf_except(&["1001@PBX.example"]);
    assert_eq!(
        state.contacts[0].presence,
        Presence::Busy,
        "kept, case-insensitively"
    );
    state.reset_blf_except(&[]);
    assert_eq!(state.contacts[0].presence, Presence::Unknown);
}

#[test]
fn transfer_offers_matching_address_book_entries_favorites_first() {
    let mut state = AppState::new();
    state.contacts.clear();
    for (id, name, number, favorite) in [
        (1, "Alice", "1001@pbx", false),
        (2, "Bob", "1002@pbx", true),
        (3, "Carol", "1003@pbx", false),
    ] {
        state.contacts.push(Contact {
            id,
            name: name.into(),
            role: String::new(),
            number: number.into(),
            favorite,
            rings_in_dnd: false,
            locked: false,
            blf_subscribe: false,
            presence: Presence::default(),
            presence_since: None,
            blf_note: None,
            reach: Reach::default(),
            status: None,
            own: None,
            from_pbx: false,
            listed: false,
        });
    }
    let all = state.transfer_matches("");
    assert!(all.len() <= TRANSFER_CONTACT_LIMIT);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].name, "Bob");
    if let Some(first_plain) = all.iter().position(|c| !c.favorite) {
        assert!(
            all[first_plain..].iter().all(|c| !c.favorite),
            "favorites come first"
        );
    }

    let hits = state.transfer_matches("1003");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "Carol");

    assert!(state.transfer_matches("no-such-entry-zzz").is_empty());
}

#[test]
fn a_presence_report_says_whether_a_contact_takes_calls() {
    let mut state = state_with_contact("1008@pbx.example", true);
    let mut line = crate::SipLine::new_template(LineId::from_u128(1), 1);
    line.enabled = true;
    state.lines = vec![line];
    state.active_line = 0;
    assert!(
        state.contacts[0].reach == Reach::Reachable,
        "online until the PBX says otherwise"
    );

    let report = |reach| {
        AppAction::SipEvent(crate::SipEvent::Reachability {
            line_id: LineId::from_u128(1),
            target: String::from("1008@pbx.example"),
            reach,
            status: None,
        })
    };
    for reach in [Reach::Unreachable, Reach::DoNotDisturb, Reach::Reachable] {
        state.apply(report(reach));
        state.contacts[0].presence = Presence::Available;
        assert_eq!(state.contacts[0].reach, reach);
        assert_eq!(state.contacts[0].is_free(), reach == Reach::Reachable);
        assert_eq!(state.contacts[0].is_in_dnd(), reach == Reach::DoNotDisturb);
        // A call says more: whoever refuses calls can still make one.
        state.contacts[0].presence = Presence::Busy;
        assert!(!state.contacts[0].is_in_dnd());
    }
}

/// The time of a call goes on while it is on hold, but it does not begin before the answer.
#[test]
fn the_timer_counts_the_call_and_not_its_holds() {
    let mut contact = Contact::named_by_pbx(1, String::from("Ona"), String::from("1001@pbx"));
    let mut since = |presence| {
        contact.show_lamp(presence, None);
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(contact.blf_timer_secs(BlfTimerStates::default()).is_some());
        contact.presence_since
    };
    let (calling, talking) = (since(Presence::Calling), since(Presence::Busy));
    assert_ne!(calling, talking);
    assert_eq!(since(Presence::OnHold), talking);
    assert_eq!(since(Presence::Busy), talking);
    assert_ne!(since(Presence::Ringing), talking);
}

#[test]
fn blf_timers_run_only_for_ringing_and_busy_and_do_not_reset_on_duplicate_notify() {
    let mut state = state_with_contact("1001@pbx.example", true);
    state
        .lines
        .push(SipLine::new_template(LineId::from_u128(1), 1));
    state.active_line = 0;

    let report = |presence: Presence| {
        AppAction::SipEvent(SipEvent::Blf {
            line_id: LineId::from_u128(1),
            target: String::from("1001@pbx.example"),
            presence,
            note: None,
        })
    };

    state.apply(report(Presence::Available));
    assert!(!state.has_active_blf_timers());
    assert!(state.contacts[0].blf_timer_secs(state.blf_timers).is_none());

    state.apply(report(Presence::Ringing));
    let ringing_since = state.contacts[0].presence_since;
    assert!(ringing_since.is_some());
    assert!(state.has_active_blf_timers());

    // Duplicate NOTIFY with the same state keeps the original start timestamp.
    state.apply(report(Presence::Ringing));
    assert_eq!(state.contacts[0].presence_since, ringing_since);

    // Transitioning Ringing -> Busy starts a fresh timer.
    state.apply(report(Presence::Busy));
    let busy_since = state.contacts[0].presence_since;
    assert!(busy_since.is_some());
    assert!(state.has_active_blf_timers());

    // Offline clears the timer.
    state.apply(AppAction::SipEvent(SipEvent::Reachability {
        line_id: LineId::from_u128(1),
        target: String::from("1001@pbx.example"),
        reach: Reach::Unreachable,
        status: None,
    }));
    assert!(!state.has_active_blf_timers());
    assert!(state.contacts[0].presence_since.is_none());

    // Back online as Available has no timer.
    state.apply(AppAction::SipEvent(SipEvent::Reachability {
        line_id: LineId::from_u128(1),
        target: String::from("1001@pbx.example"),
        reach: Reach::Reachable,
        status: None,
    }));
    state.apply(report(Presence::Ringing));
    assert!(state.has_active_blf_timers());
    state.apply(report(Presence::Available));
    assert!(!state.has_active_blf_timers());
    assert!(state.contacts[0].blf_timer_secs(state.blf_timers).is_none());

    state.apply(report(Presence::Busy));
    assert!(state.has_active_blf_timers());
    state.reset_blf_except(&[]);
    assert!(!state.has_active_blf_timers());
    assert!(state.contacts[0].presence_since.is_none());

    // Default settings track Ringing + Busy, not Idle (Available).
    assert!(state.blf_timers.ringing && state.blf_timers.busy && !state.blf_timers.available);
    state.apply(report(Presence::Available));
    assert!(!state.has_active_blf_timers());

    // Enabling Idle in settings turns on its timer immediately; disabling turns it back off.
    state.apply(AppAction::ToggleBlfTimer(Presence::Available));
    assert!(state.blf_timers.available);
    assert!(state.has_active_blf_timers());
    state.apply(AppAction::ToggleBlfTimer(Presence::Available));
    assert!(!state.has_active_blf_timers());

    // Disabling Ringing in settings stops its timer even while ringing.
    state.apply(report(Presence::Ringing));
    assert!(state.has_active_blf_timers());
    state.apply(AppAction::ToggleBlfTimer(Presence::Ringing));
    assert!(!state.has_active_blf_timers());
}

#[test]
fn a_line_the_pbx_cannot_reach_shows_no_old_blf_states() {
    let mut state = state_with_contact("101", true);
    let (selected, other) = (LineId::from_u128(1), LineId::from_u128(2));
    state.lines = vec![
        SipLine::new_template(selected, 1),
        SipLine::new_template(other, 2),
    ];
    state.active_line = 0;
    state.contacts[0].presence = Presence::Busy;
    let silent = |line_id| {
        AppAction::SipEvent(SipEvent::Inbound {
            line_id,
            inbound: Inbound::Silent,
        })
    };
    state.apply(silent(other));
    assert_eq!(state.contacts[0].presence, Presence::Busy);
    state.apply(silent(selected));
    assert_eq!(state.contacts[0].presence, Presence::Unknown);
}
