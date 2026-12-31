//! Smoke tests ensuring every widget view builds without panicking across EN and LT
//! and across the main application states.

use super::*;
use crate::screen::{
    ConsoleTab, InCallPanel, LineEditorTab, ScreenAction, ScreenState, SettingsTab, ViewState,
};
use crate::ui::i18n;
use crate::ui::theme::Palette;
use app_core::{
    AppAction, AppState, CallDirection, CallState, CallStatsMode, Language, LineId, StoredFile,
};

mod dnd;
mod speakerphone;
mod status;

/// The two states a view draws from.
struct Both {
    app: AppState,
    screen: ScreenState,
}

impl Both {
    fn new(language: Language) -> Self {
        let mut app = AppState::new();
        app.language = language;
        Self {
            app,
            screen: ScreenState::new(),
        }
    }

    fn view(&self) -> ViewState<'_> {
        ViewState {
            app: &self.app,
            screen: &self.screen,
        }
    }

    fn palette(&self) -> Palette {
        Palette::from_config(
            self.view().is_dark(),
            self.app.accent,
            self.app.surface_opacity,
        )
    }

    fn act(&mut self, action: ScreenAction) {
        for asked in self.screen.apply(action, &self.app) {
            self.app.apply(asked);
        }
    }
}

#[test]
fn all_main_widgets_build_without_panicking_in_en_and_lt() {
    for lang in [Language::En, Language::Lt] {
        for dark in [false, true] {
            let mut state = Both::new(lang);
            state.screen.system_dark = dark;
            let p = state.palette();

            // Idle phone widgets.
            let _ = top_bar::view(state.view(), p);
            let _ = display_unit::view(state.view(), p);
            let _ = dialer::view(state.view(), p);
            let _ = bottom_dock::view(state.view(), p, false);
            let _ = bottom_dock::view(state.view(), p, true);
            let _ = history::view(state.view(), p);
            let _ = file_alert::view(state.view(), p);
            state.app.unreadable_files.push(StoredFile::Config);
            let _ = file_alert::view(state.view(), p);

            // Console (Contacts & History).
            for tab in [
                ConsoleTab::Contacts,
                ConsoleTab::History,
                ConsoleTab::Parking,
            ] {
                state.screen.console_tab = tab;
                let _ = console::view(state.view(), p);
                let _ = console::body_view(state.view(), p);
            }

            // Dialing, Incoming, and Active call states + floating popups.
            state.app.call_state = CallState::Dialing {
                number: String::from("101"),
                contact_name: Some(String::from("Alice")),
                elapsed_secs: 3,
                ringing: true,
            };
            let _ = display_unit::view(state.view(), p);
            let _ = in_call::view(state.view(), p);

            state.app.call_state = CallState::Incoming {
                number: String::from("102"),
                contact_name: Some(String::from("Bob")),
                diverted_from: Some(String::from("200")),
                silenced: false,
            };
            let _ = in_call::view(state.view(), p);
            let _ = in_call::floating::incoming_popup_view(
                state.view(),
                p,
                ScreenAction::App(AppAction::AcceptCall),
                ScreenAction::App(AppAction::HangupCall),
                ScreenAction::DismissMenus,
            );

            state.app.expert_mode = true;
            state.app.call_state = CallState::Active {
                number: String::from("103"),
                contact_name: None,
                direction: CallDirection::Outgoing,
                elapsed_secs: 42,
                muted: true,
                on_hold: true,
            };
            for panel in [
                InCallPanel::Actions,
                InCallPanel::Keypad,
                InCallPanel::Transfer,
            ] {
                state.screen.in_call_panel = panel;
                let _ = in_call::view(state.view(), p);
            }
            let _ = in_call::floating::mini_call_view(
                state.view(),
                p,
                ScreenAction::App(AppAction::ToggleMute),
                ScreenAction::App(AppAction::ToggleHold),
                ScreenAction::App(AppAction::ToggleRecording),
                ScreenAction::App(AppAction::HangupCall),
                ScreenAction::DismissMenus,
            );

            // Settings tabs + open line editor modal.
            for tab in SettingsTab::ALL {
                state.screen.settings_tab = tab;
                let _ = settings::window_view(state.view(), p);
                let _ = settings::embedded_view(state.view(), p);
            }
            state.act(ScreenAction::OpenNewLineModal);
            let _ = settings::window_view(state.view(), p);
            state.act(ScreenAction::ToggleLineEditorAdvanced);
            for ltab in LineEditorTab::ALL {
                state.act(ScreenAction::SelectLineEditorTab(ltab));
                let _ = settings::window_view(state.view(), p);
            }
            state.act(ScreenAction::UpdateDraftLabel(String::from("Office")));
            let _ = top_bar::view(state.view(), p);

            state.screen.line_modal = None;
            state.app.lines = vec![
                app_core::SipLine::new_template(LineId::from_u128(1), 1),
                app_core::SipLine::new_template(LineId::from_u128(2), 2),
            ];
            let _ = settings::window_view(state.view(), p);
        }
    }
}

#[test]
fn the_statistics_window_builds_before_and_after_the_first_report() {
    use app_core::{CallEvent, SipEvent};
    for lang in [Language::En, Language::Lt] {
        let mut state = Both::new(lang);
        state.act(ScreenAction::App(AppAction::ToggleExpertMode));
        state.app.call_id = Some(1);
        state.app.call_state = CallState::Active {
            number: String::from("103"),
            contact_name: None,
            direction: CallDirection::Outgoing,
            elapsed_secs: 1,
            muted: false,
            on_hold: false,
        };
        state.act(ScreenAction::App(AppAction::ToggleStatistics));
        let p = state.palette();
        let _ = statistics::view(state.view(), 1, p);
        let sample = app_core::test_support::sample_statistics();
        state.act(ScreenAction::App(AppAction::SipEvent(SipEvent::Call {
            call_id: 1,
            event: CallEvent::Statistics(Box::new(sample)),
        })));
        assert!(state.app.call_statistics(1).is_some());
        let _ = statistics::view(state.view(), 1, p);
    }
}

/// Calls `1..=3`, with those of `joined` in a conference and `current` on screen.
fn three_calls(state: &mut Both, current: u64, joined: &[u64]) {
    use sip_core::{CallEvent, CallStatus, CallsState, SipEvent};
    let names = [
        ("37060000001", Some("Jonas Jonaitis")),
        ("1003", None),
        ("1004", Some("Ona")),
    ];
    let status = |call_id| CallStatus {
        call_id,
        held: if joined.contains(&current) {
            !joined.contains(&call_id)
        } else {
            call_id != current
        },
        muted: false,
        recording: false,
        conference: joined.contains(&call_id),
        silenced: joined.contains(&call_id) && call_id == 2,
        deafened: joined.contains(&call_id) && call_id == 1,
        organizer: joined.contains(&call_id) && call_id == 3,
    };
    for (call_id, (number, name)) in (1..).zip(names) {
        let incoming = CallEvent::Incoming {
            line_id: LineId::from_u128(1),
            number: number.to_owned(),
            name: name.map(str::to_owned),
            diverted_from: None,
        };
        for event in [incoming, CallEvent::Answered] {
            let event = SipEvent::Call { call_id, event };
            state.app.apply(AppAction::SipEvent(event));
        }
    }
    let calls = CallsState {
        current: Some(current),
        can_join: joined.is_empty(),
        calls: [1, 2, 3].map(status).to_vec(),
    };
    state.app.apply(AppAction::SipEvent(SipEvent::Calls(calls)));
}

#[test]
fn a_conference_builds_on_screen_and_behind_another_call() {
    for lang in [Language::En, Language::Lt] {
        for (current, joined) in [(3, &[][..]), (3, &[1, 2, 3]), (3, &[1, 2])] {
            let mut state = Both::new(lang);
            three_calls(&mut state, current, joined);
            assert_eq!(state.app.in_conference(), joined.contains(&current));
            let p = state.palette();
            let _ = in_call::view(state.view(), p);
            let _ = in_call::floating::mini_call_view(
                state.view(),
                p,
                ScreenAction::App(AppAction::ToggleMute),
                ScreenAction::App(AppAction::ToggleHold),
                ScreenAction::App(AppAction::ToggleRecording),
                ScreenAction::App(AppAction::HangupCall),
                ScreenAction::DismissMenus,
            );
        }
    }
}

#[test]
fn the_parking_view_builds_without_a_list_with_free_places_and_with_a_parked_call() {
    for lang in [Language::En, Language::Lt] {
        let mut state = Both::new(lang);
        let mut line = app_core::SipLine::new_template(LineId::from_u128(1), 1);
        line.domain = String::from("pbx.example");
        state.app.lines = vec![line];
        let p = state.palette();
        let _ = parking::view(state.view(), p);
        state
            .app
            .show_parking_for_test(LineId::from_u128(1), &["701", "702"], &["701"]);
        assert_eq!(state.app.parked_calls().count(), 1);
        let _ = parking::view(state.view(), p);
        state.screen.console_tab = ConsoleTab::Parking;
        let _ = console::view(state.view(), p);
    }
}

/// The room that the phone window leaves for the call.
const CALL_CARD: iced::Size = iced::Size::new(412.0, 640.0);

/// The words of the controls on each panel of a running call.
fn controls(panel: InCallPanel, s: &'static i18n::Strings) -> Vec<&'static str> {
    match panel {
        InCallPanel::Actions => vec![
            s.ctrl_mute,
            s.ctrl_keypad,
            s.ctrl_hold,
            s.ctrl_add_call,
            s.ctrl_record,
            s.ctrl_park,
            s.ctrl_statistics,
        ],
        InCallPanel::Keypad => vec!["1", "0", "#", s.ctrl_mute, s.ctrl_hide_keypad, s.ctrl_hold],
        InCallPanel::Transfer => vec![s.transfer_btn, s.btn_cancel],
    }
}

/// Whatever else the screen shows, the controls keep their size.
#[test]
fn no_control_of_a_call_is_ever_cut_off() {
    for (lang, with_others) in [
        (Language::En, false),
        (Language::Lt, false),
        (Language::Lt, true),
    ] {
        let mut state = Both::new(lang);
        state.act(ScreenAction::App(AppAction::ToggleExpertMode));
        state.app.call_stats = CallStatsMode::Detailed;
        three_calls(&mut state, 1, &[]);
        if !with_others {
            state.app.other_calls.clear();
        }
        for panel in [
            InCallPanel::Actions,
            InCallPanel::Keypad,
            InCallPanel::Transfer,
        ] {
            state.screen.in_call_panel = panel;
            let (real, tall) = (CALL_CARD.height, CALL_CARD.height * 2.0);
            let (real, tall) = (
                above_the_end(&state, panel, real),
                above_the_end(&state, panel, tall),
            );
            for (word, real, tall) in real.into_iter().zip(tall).map(|(a, b)| (a.0, a.1, b.1)) {
                assert!(
                    (real - tall).abs() < 0.1,
                    "{word:?}: {real} instead of {tall}"
                );
            }
        }
    }
}

/// How far above the button that ends the call each control stands in a window of this height. One
/// that is squeezed comes closer than where there is room for everything.
fn above_the_end(state: &Both, panel: InCallPanel, height: f32) -> Vec<(&'static str, f32)> {
    let size = iced::Size::new(CALL_CARD.width, height);
    let call = in_call::view(state.view(), state.palette());
    let mut screen = iced_test::Simulator::with_size(iced::Settings::default(), size, call);
    let s = i18n::strings(state.app.language);
    let mut top = |word: &'static str| {
        screen
            .find(word)
            .unwrap_or_else(|_| panic!("no {word:?}"))
            .bounds()
            .y
    };
    let end = top(s.hangup_btn);
    let words = controls(panel, s).into_iter();
    words.map(|word| (word, end - top(word))).collect()
}

#[test]
fn the_keypad_of_a_call_has_a_way_back() {
    let mut state = Both::new(Language::Lt);
    three_calls(&mut state, 1, &[]);
    state.act(ScreenAction::SetInCallPanel(InCallPanel::Keypad));
    let pressed: Vec<ScreenAction> = {
        let call = in_call::view(state.view(), state.palette());
        let mut screen =
            iced_test::Simulator::with_size(iced::Settings::default(), CALL_CARD, call);
        let hide = i18n::strings(Language::Lt).ctrl_hide_keypad;
        screen.click(hide).expect("the button");
        screen.into_messages().collect()
    };
    for action in pressed {
        state.act(action);
    }
    assert_eq!(state.screen.in_call_panel, InCallPanel::Actions);
}

#[test]
fn a_conference_has_no_picture_that_could_push_the_measurements_out() {
    let is_shown_at = |joined: &[u64], height: f32| {
        let mut state = Both::new(Language::En);
        three_calls(&mut state, 3, joined);
        if joined.is_empty() {
            // Without the strip of the other calls, which a conference does not have.
            for call_id in [1, 2] {
                let event = sip_core::CallEvent::Ended(sip_core::CallEnd::RemoteHangup);
                let event = sip_core::SipEvent::Call { call_id, event };
                state.app.apply(AppAction::SipEvent(event));
            }
        }
        state.app.call_stats = CallStatsMode::Detailed;
        let size = iced::Size::new(CALL_CARD.width, height);
        let call = in_call::view(state.view(), state.palette());
        let mut screen = iced_test::Simulator::with_size(iced::Settings::default(), size, call);
        screen
            .find(i18n::strings(Language::En).detail_round_trip)
            .is_ok()
    };
    let lowest = |joined: &[u64]| {
        let mut heights = (300..900u16).step_by(16).map(f32::from);
        heights.find(|height| is_shown_at(joined, *height))
    };
    let (call, conference) = (lowest(&[]), lowest(&[1, 2, 3]));
    assert!(call.is_some());
    assert!(conference < call, "{conference:?} instead of {call:?}");
}

#[test]
fn about_tells_the_version_and_copies_what_support_needs() {
    for lang in [Language::En, Language::Lt] {
        let mut state = Both::new(lang);
        state.act(ScreenAction::SelectSettingsTab(SettingsTab::About));
        let s = i18n::strings(lang);
        let size = iced::Size::new(settings::WINDOW_WIDTH, WINDOW_HEIGHT);
        let view = settings::window_view(state.view(), state.palette());
        let mut screen = iced_test::Simulator::with_size(iced::Settings::default(), size, view);
        let version = format!("{} {}", s.menu_version, env!("CARGO_PKG_VERSION"));
        for shown in [i18n::APP_NAME, version.as_str(), s.about_support_info] {
            assert!(screen.find(shown).is_ok(), "no {shown:?}");
        }
        screen.click(s.btn_copy).expect("the button");
        let pressed: Vec<ScreenAction> = screen.into_messages().collect();
        assert!(matches!(
            pressed.as_slice(),
            [ScreenAction::CopySupportInfo]
        ));
    }
}

#[test]
fn every_state_of_a_lamp_has_its_own_word_in_both_languages() {
    use app_core::Presence;
    let words = |lang: Language| {
        let mut state = Both::new(lang);
        state.app.contacts.clear();
        let line = app_core::SipLine::new_template(LineId::from_u128(1), 1);
        state.app.lines.push(line);
        state.app.show_blf = true;
        let s = i18n::strings(lang);
        let states = [
            (Presence::Available, s.blf_idle),
            (Presence::Ringing, s.blf_ringing),
            (Presence::Calling, s.blf_calling),
            (Presence::OnHold, s.on_hold_label),
            (Presence::Busy, s.blf_busy),
        ];
        for (id, (presence, _)) in (1..).zip(states) {
            state.app.apply(AppAction::AddContact {
                name: format!("Ona {id}"),
                number: format!("100{id}@pbx.example"),
            });
            let contact = state.app.contacts.first_mut().expect("a contact");
            (contact.blf_subscribe, contact.presence) = (true, presence);
        }
        let size = iced::Size::new(440.0, 700.0);
        let view = console::body_view(state.view(), state.palette());
        let mut screen = iced_test::Simulator::with_size(iced::Settings::default(), size, view);
        for (_, word) in states {
            let shown = format!("· {word}");
            assert!(screen.find(shown.as_str()).is_ok(), "no {word:?}");
        }
        let summary = s.blf_summary.replace("{free}", "1");
        let summary = summary.replace("{active}", "4");
        assert!(screen.find(summary.as_str()).is_ok(), "no {summary:?}");
        states.map(|(_, word)| word)
    };
    let (english, lithuanian) = (words(Language::En), words(Language::Lt));
    for (one, other) in english.iter().zip(&lithuanian) {
        assert_ne!(one, other);
    }
}

#[test]
fn the_call_card_tells_the_two_kinds_of_encryption_apart() {
    use app_core::KeyExchange;
    let mut state = Both::new(Language::En);
    three_calls(&mut state, 1, &[]);
    for (keys, shown, other) in [
        (KeyExchange::Sdes, "SRTP", "DTLS-SRTP"),
        (KeyExchange::Dtls, "DTLS-SRTP", "SRTP"),
    ] {
        state.app.encrypted_calls.insert(1, keys);
        let call = in_call::view(state.view(), state.palette());
        let mut screen =
            iced_test::Simulator::with_size(iced::Settings::default(), CALL_CARD, call);
        assert!(screen.find(shown).is_ok(), "{shown}");
        assert!(screen.find(other).is_err(), "{other}");
    }
}

#[test]
fn a_long_address_leaves_the_buttons_of_a_contact_on_screen() {
    let mut state = Both::new(Language::En);
    state.app.apply(AppAction::AddContact {
        name: String::from("Sales department of the second office"),
        number: String::from("a-very-long-user-name@pbx.second-office.example"),
    });
    let view = console::body_view(state.view(), state.palette());
    let size = iced::Size::new(330.0, 300.0);
    let mut screen = iced_test::Simulator::with_size(iced::Settings::default(), size, view);
    screen.click("×").expect("the last button");
    let pressed: Vec<ScreenAction> = screen.into_messages().collect();
    assert!(matches!(
        pressed[..],
        [ScreenAction::RequestDeleteContact(_)]
    ));
}
