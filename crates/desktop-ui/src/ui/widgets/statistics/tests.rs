use std::net::SocketAddr;
use std::time::Duration;

use super::*;
use crate::screen::{ScreenState, support_info};
use crate::ui::widgets::WINDOW_HEIGHT;
use app_core::test_support::sample_statistics;
use app_core::{
    AppAction, AppState, CallDirection, CallEvent, CallState, DtlsParties, IceCandidate, IceState,
    KeyExchange, Language, OutsideAddress, SeenBy, SessionRefresh, SipEvent, Transport,
};

/// Value and level of the row with this name.
fn row_of(
    statistics: &CallStatistics,
    s: &StatisticsStrings,
    label: &str,
) -> (String, Option<QualityLevel>) {
    let lines = sections(statistics, None, s).into_iter();
    let line = lines
        .flat_map(|(_, lines)| lines)
        .find(|line| line.label == label);
    let line = line.expect("the row");
    (line.value, line.level)
}

#[test]
fn values_are_shown_in_readable_units_and_faults_stand_out() {
    let mut statistics = sample_statistics();
    statistics.media.received.lost = 5;
    statistics.media.received.lost_permille = 62;
    statistics.media.audio.sent_peak = 16_384;
    statistics.media.errors.decrypt_failed = 3;
    let s = &i18n::strings(Language::En).statistics;
    assert_eq!(
        sections(&statistics, None, s).len(),
        COLUMNS.iter().sum::<usize>()
    );
    let poor = Some(QualityLevel::Poor);
    for (label, value, level) in [
        (s.lost, "5 (6.2%)", poor),
        (s.method, s.none, Some(QualityLevel::Fair)),
        (s.cipher, UNKNOWN, None),
        (s.sent_peak, "-6 dBFS", None),
        (s.played_peak, s.silence, None),
        (s.decrypt_failed, "3", poor),
        (s.malformed, "0", None),
        (s.round_trip, UNKNOWN, None),
        (s.remote_audio, "192.0.2.10:40000", None),
    ] {
        let expected = (value.to_owned(), level);
        assert_eq!(row_of(&statistics, s, label), expected, "{label}");
    }
}

#[test]
fn the_encryption_names_the_cipher_and_where_its_keys_come_from() {
    let good = Some(QualityLevel::Good);
    let fair = Some(QualityLevel::Fair);
    for language in [Language::En, Language::Lt] {
        let s = &i18n::strings(language).statistics;
        let mut statistics = sample_statistics();
        let row = |statistics: &CallStatistics, label| row_of(statistics, s, label);
        let on = |keys| AudioEncryption::On {
            keys,
            suite: "AEAD_AES_256_GCM",
        };

        statistics.media.path.encryption = on(KeyExchange::Sdes);
        assert_eq!(row(&statistics, s.method), ("SRTP".to_owned(), good));
        assert_eq!(row(&statistics, s.cipher).0, "AEAD_AES_256_GCM");
        for (transport, keys, level) in [
            (Transport::Udp, s.keys_sdes_open, fair),
            (Transport::Tcp, s.keys_sdes_open, fair),
            (Transport::Tls, s.keys_sdes, None),
            (Transport::Wss, s.keys_sdes, None),
        ] {
            statistics.transport = transport;
            assert_eq!(row(&statistics, s.keys), (keys.to_owned(), level));
        }

        statistics.transport = Transport::Udp;
        statistics.dtls = Some(DtlsParties {
            we_open: true,
            our_fingerprint: String::from("AA:BB"),
            their_fingerprint: String::from("CC:DD"),
        });
        statistics.media.path.encryption = AudioEncryption::AwaitingKeys;
        assert_eq!(row(&statistics, s.method), ("DTLS-SRTP".to_owned(), fair));
        assert_eq!(row(&statistics, s.keys), (s.awaiting_keys.to_owned(), fair));
        statistics.media.path.encryption = on(KeyExchange::Dtls);
        assert_eq!(row(&statistics, s.method), ("DTLS-SRTP".to_owned(), good));
        assert_eq!(row(&statistics, s.keys), (s.keys_dtls.to_owned(), None));
        assert_eq!(row(&statistics, s.handshake).0, s.opened_by_us);
        assert_eq!(row(&statistics, s.our_certificate).0, "AA:\nBB");
        assert_eq!(row(&statistics, s.their_certificate).0, "CC:\nDD");
    }
}

#[test]
fn a_call_is_described_with_its_timer_and_its_way() {
    let s = &i18n::strings(Language::En).statistics;
    let mut statistics = sample_statistics();
    let row = |statistics: &CallStatistics, label| row_of(statistics, s, label).0;
    assert_eq!(row(&statistics, s.direction), s.outgoing);
    assert_eq!(row(&statistics, s.session_timer), s.none);
    assert_eq!(row(&statistics, s.far_end_software), UNKNOWN);
    assert_eq!(row(&statistics, s.ice), s.none);

    statistics.incoming = true;
    statistics.number.clear();
    statistics.lasted = Duration::from_secs(83);
    statistics.far_end_software = Some(String::from("PBX 1"));
    statistics.session_refresh = Some(SessionRefresh {
        expires: Duration::from_secs(1800),
        by_us: false,
    });
    assert_eq!(row(&statistics, s.direction), s.incoming);
    assert_eq!(row(&statistics, s.number), UNKNOWN, "a hidden number");
    assert_eq!(row(&statistics, s.lasted), "01:23");
    assert_eq!(row(&statistics, s.far_end_software), "PBX 1");
    assert_eq!(
        row(&statistics, s.session_timer),
        "1800 s, far end refreshes"
    );

    let address: SocketAddr = "192.0.2.1:30000".parse().expect("an address");
    let kind = String::from("srflx");
    let ours = Some(IceCandidate { kind, address });
    for (state, shown) in [
        (IceState::Checking, "searching"),
        (IceState::Connected { ours: None }, "found"),
        (IceState::Connected { ours }, "found (srflx)"),
    ] {
        statistics.media.path.ice = state;
        assert_eq!(row(&statistics, s.ice), shown);
    }
}

#[test]
fn the_address_outside_says_who_has_told_it_and_the_ip_version_is_named() {
    let s = &i18n::strings(Language::En).statistics;
    let mut statistics = sample_statistics();
    assert_eq!(row_of(&statistics, s, s.outside).0, UNKNOWN);
    for (ip, port, seen_by, shown) in [
        (
            "198.51.100.7",
            Some(41000),
            SeenBy::Ice,
            "198.51.100.7:41000 (ICE)",
        ),
        (
            "198.51.100.7",
            Some(41000),
            SeenBy::Stun,
            "198.51.100.7:41000 (STUN)",
        ),
        (
            "198.51.100.7",
            Some(41000),
            SeenBy::Turn,
            "198.51.100.7:41000 (TURN)",
        ),
        ("198.51.100.7", None, SeenBy::Sip, "198.51.100.7 (SIP)"),
        (
            "2001:db8::7",
            Some(41000),
            SeenBy::Ice,
            "[2001:db8::7]:41000 (ICE)",
        ),
        ("2001:db8::7", None, SeenBy::Sip, "2001:db8::7 (SIP)"),
    ] {
        let ip = ip.parse().expect("an IP address");
        statistics.outside = Some(OutsideAddress { ip, port, seen_by });
        assert_eq!(row_of(&statistics, s, s.outside).0, shown);
    }
    for (remote, version) in [
        ("192.0.2.1:4000", "IPv4"),
        ("[::ffff:192.0.2.1]:4000", "IPv4"),
        ("[2001:db8::7]:4000", "IPv6"),
    ] {
        statistics.media.path.remote = remote.parse().expect("an address");
        assert_eq!(row_of(&statistics, s, s.ip_version).0, version);
    }
}

/// A call for which every row that can be long is as long as it gets in practice.
fn long_statistics() -> CallStatistics {
    let mut statistics = sample_statistics();
    let certificate = vec!["AB"; 32].join(":");
    statistics.number = String::from("+37060000000");
    statistics.sip_call_id = format!("{}@{}", "a".repeat(32), app_core::APP_NAME);
    statistics.sip_server = String::from("secure.voice.example.com:5061");
    statistics.far_end_software = Some(String::from("Asterisk PBX 18.20.2~dfsg+~cs6.13"));
    statistics.session_refresh = Some(SessionRefresh {
        expires: Duration::from_secs(1800),
        by_us: false,
    });
    statistics.outside = Some(OutsideAddress {
        ip: "198.51.100.100".parse().expect("an IP address"),
        port: Some(50000),
        seen_by: SeenBy::Stun,
    });
    statistics.sdp_profile = "UDP/TLS/RTP/SAVPF";
    statistics.dtls = Some(DtlsParties {
        we_open: true,
        our_fingerprint: certificate.clone(),
        their_fingerprint: certificate,
    });
    statistics.media.path.encryption = AudioEncryption::On {
        keys: KeyExchange::Dtls,
        suite: "AES_CM_128_HMAC_SHA1_80",
    };
    statistics.media.path.ice = IceState::Connected {
        ours: Some(IceCandidate {
            kind: String::from("srflx"),
            address: "198.51.100.100:50000".parse().expect("an address"),
        }),
    };
    statistics
}

/// The application in call 1, with its window open and this report in it.
fn in_a_call(language: Language, statistics: CallStatistics) -> AppState {
    let mut state = AppState::new();
    state.language = language;
    state.expert_mode = true;
    state.call_id = Some(1);
    state.call_state = CallState::Active {
        number: String::from("103"),
        contact_name: None,
        direction: CallDirection::Outgoing,
        elapsed_secs: 1,
        muted: false,
        on_hold: false,
    };
    state.apply(AppAction::ToggleStatistics);
    let event = CallEvent::Statistics(Box::new(statistics));
    state.apply(AppAction::SipEvent(SipEvent::Call { call_id: 1, event }));
    state
}

#[test]
fn the_call_id_is_copied_with_a_button_that_tells_it_was() {
    let size = iced::Size::new(WINDOW_WIDTH, WINDOW_HEIGHT);
    for language in [Language::En, Language::Lt] {
        let words = i18n::strings(language);
        let state = in_a_call(language, sample_statistics());
        let mut screen = ScreenState::new();
        let p = Palette::from_config(true, state.accent, state.surface_opacity);
        let shows = |screen: &ScreenState, call_id, name: &str| {
            let shown = ViewState {
                app: &state,
                screen,
            };
            let shown = view(shown, call_id, p);
            let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), size, shown);
            let pressed = ui.click(name).is_ok();
            (pressed, ui.into_messages().collect::<Vec<_>>())
        };
        let (_, pressed) = shows(&screen, 1, words.btn_copy);
        let [ScreenAction::CopyCallId(1)] = pressed.as_slice() else {
            panic!("{pressed:?}");
        };
        screen.apply(ScreenAction::CopyCallId(2), &state);
        assert_eq!(screen.copied, None, "there is no such call");
        screen.apply(ScreenAction::CopyCallId(1), &state);
        assert!(shows(&screen, 1, words.btn_copied).0);

        // Something else is on the clipboard now.
        screen.apply(ScreenAction::CopyDialInput, &state);
        assert_eq!(screen.copied, Some(Copied::CallId(1)), "nothing was typed");
        screen.dial_input = String::from("103");
        screen.apply(ScreenAction::CopyDialInput, &state);
        assert_eq!(screen.copied, None);
        screen.apply(ScreenAction::CopyCallId(1), &state);
        screen.apply(ScreenAction::CopySupportInfo, &state);
        assert!(shows(&screen, 1, words.btn_copy).0);
    }
}

#[test]
fn the_whole_window_is_seen_without_scrolling() {
    let sdes_in_the_open = {
        let mut statistics = long_statistics();
        statistics.dtls = None;
        statistics.media.path.encryption = AudioEncryption::On {
            keys: KeyExchange::Sdes,
            suite: "AES_CM_128_HMAC_SHA1_80",
        };
        statistics
    };
    for language in [Language::En, Language::Lt] {
        let s = &i18n::strings(language).statistics;
        for statistics in [long_statistics(), sdes_in_the_open.clone()] {
            let state = in_a_call(language, statistics);
            let screen = ScreenState::new();
            let shown = ViewState {
                app: &state,
                screen: &screen,
            };
            let p = Palette::from_config(true, state.accent, state.surface_opacity);
            let size = iced::Size::new(WINDOW_WIDTH, WINDOW_HEIGHT);
            let shown = view(shown, 1, p);
            let mut screen =
                iced_test::Simulator::with_size(iced::Settings::default(), size, shown);
            // The last row of every column.
            for last in [s.ice, s.longest_silence, s.last_network_error] {
                let row = screen.find(last).expect("the row").bounds();
                let end = row.y + row.height + CARD_PADDING;
                let room = WINDOW_HEIGHT - BOTTOM;
                assert!(end <= room, "{last:?} ends at {end} of {room}");
            }
        }
    }
}

#[test]
fn support_gets_every_row_with_one_press() {
    let state = in_a_call(Language::Lt, long_statistics());
    assert_eq!(report(&state, 2), None);
    let told = report(&state, 1).expect("a report");
    assert!(told.starts_with(&support_info(&state)), "{told}");
    let s = &i18n::strings(Language::En).statistics;
    let statistics = long_statistics();
    for (title, lines) in sections(&statistics, None, s) {
        assert!(told.contains(&format!("\n{title}\n")), "{title}: {told}");
        for line in lines {
            let row = format!("  {}: {}\n", line.label, line.value.replace('\n', ""));
            assert!(told.contains(&row), "{row}: {told}");
        }
    }
    let certificate = statistics.dtls.expect("DTLS").their_fingerprint;
    assert!(told.contains(&certificate), "in one piece");
}

#[test]
fn the_button_for_everything_waits_for_the_first_report() {
    let size = iced::Size::new(WINDOW_WIDTH, WINDOW_HEIGHT);
    let settings = iced::Settings::default;
    let state = in_a_call(Language::En, sample_statistics());
    let words = i18n::strings(Language::En);
    let p = Palette::from_config(true, state.accent, state.surface_opacity);
    let mut screen = ScreenState::new();
    let press = |screen: &ScreenState, call_id, name: &str| {
        let shown = ViewState {
            app: &state,
            screen,
        };
        let mut ui = iced_test::Simulator::with_size(settings(), size, view(shown, call_id, p));
        ui.click(name).expect("the button");
        ui.into_messages().collect::<Vec<_>>()
    };
    let all = words.statistics.copy_all;
    assert!(press(&screen, 2, all).is_empty(), "nothing to copy yet");
    let pressed = press(&screen, 1, all);
    assert!(matches!(
        pressed.as_slice(),
        [ScreenAction::CopyStatistics(1)]
    ));
    screen.apply(ScreenAction::CopyStatistics(1), &state);
    let again = press(&screen, 1, words.btn_copied);
    assert!(matches!(
        again.as_slice(),
        [ScreenAction::CopyStatistics(1)]
    ));
    let other = press(&screen, 1, words.btn_copy);
    assert!(matches!(other.as_slice(), [ScreenAction::CopyCallId(1)]));
}
