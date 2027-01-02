//! Behavioral tests for `AppAction` handling across preferences, contacts, persistence and lines.

use std::num::NonZeroU16;

use super::super::*;

#[test]
fn preferences_actions_update_state_and_audio_inventory() {
    let mut state = AppState::new();
    state.apply(AppAction::SetTheme(ThemeMode::System));
    state.apply(AppAction::CycleThemeMode);
    assert_eq!(state.theme_mode, ThemeMode::DarkGlass);
    state.apply(AppAction::CycleThemeMode);
    assert_eq!(state.theme_mode, ThemeMode::LightFrost);
    state.apply(AppAction::CycleThemeMode);
    assert_eq!(state.theme_mode, ThemeMode::System);

    state.apply(AppAction::SetLanguage(Language::Lt));
    assert_eq!(state.language, Language::Lt);
    state.apply(AppAction::SetAccent(AccentColor::Emerald));
    assert_eq!(state.accent, AccentColor::Emerald);
    state.apply(AppAction::SetSurfaceOpacity(SurfaceOpacity::Solid));
    assert_eq!(state.surface_opacity, SurfaceOpacity::Solid);

    let prev = state.compact_keypad;
    state.apply(AppAction::ToggleCompactKeypad);
    assert_ne!(state.compact_keypad, prev);
    let prev = state.show_keypad_letters;
    state.apply(AppAction::ToggleKeypadLetters);
    assert_ne!(state.show_keypad_letters, prev);
    let prev = state.show_domain_on_display;
    state.apply(AppAction::ToggleShowDomain);
    assert_ne!(state.show_domain_on_display, prev);
    let prev = state.show_blf;
    state.apply(AppAction::ToggleShowBlf);
    assert_ne!(state.show_blf, prev);

    let timers = state.blf_timers;
    state.apply(AppAction::ToggleBlfTimer(Presence::Ringing));
    state.apply(AppAction::ToggleBlfTimer(Presence::Busy));
    state.apply(AppAction::ToggleBlfTimer(Presence::Available));
    state.apply(AppAction::ToggleBlfTimer(Presence::Unknown));
    assert_ne!(state.blf_timers.ringing, timers.ringing);
    assert_ne!(state.blf_timers.busy, timers.busy);
    assert_ne!(state.blf_timers.available, timers.available);

    state.apply(AppAction::SetCallStats(CallStatsMode::Off));
    assert_eq!(state.call_stats, CallStatsMode::Off);
    state.apply(AppAction::SetMediaTimeout(45));
    assert_eq!(state.media_timeout_secs, 45);

    let saved_cw = state.call_waiting;
    state.apply(AppAction::ToggleCallWaitingNow);
    assert_eq!(state.call_waiting, saved_cw);
    assert_ne!(state.call_waiting_now, saved_cw);
    state.apply(AppAction::ToggleCallWaiting);
    assert_ne!(state.call_waiting, saved_cw);
    assert_eq!(state.call_waiting_now, state.call_waiting);

    state.audio_codecs.mic_device = String::from("Old Mic");
    state.apply(AppAction::SetAudioInventory {
        inputs: vec![String::from("Mic A"), String::from("Mic B")],
        outputs: vec![String::from("Spk A")],
        mobile_routing: true,
    });
    assert!(state.audio_codecs.mobile_audio_routing);
    assert_eq!(state.audio_codecs.mic_device, "Mic A");
    assert_eq!(state.audio_codecs.speaker_device, "Spk A");

    // Empty inventory does not clear existing devices.
    state.apply(AppAction::SetAudioInventory {
        inputs: Vec::new(),
        outputs: Vec::new(),
        mobile_routing: false,
    });
    assert_eq!(state.audio_codecs.mic_options.len(), 2);
    assert_eq!(state.audio_codecs.speaker_options.len(), 1);

    state.apply(AppAction::SelectMicDevice(String::from("Mic B")));
    state.apply(AppAction::SelectSpeakerDevice(String::from("Spk A")));
    state.apply(AppAction::SelectRingtone(Ringtone::ClassicBell));
    assert!(!state.audio_codecs.echo_cancellation);
    let aa = state.audio_codecs.auto_answer;
    state.apply(AppAction::ToggleAutoAnswer);
    assert_ne!(state.audio_codecs.auto_answer, aa);

    state.apply(AppAction::DefaultRecordingDirDetected(String::from("/def")));
    assert_eq!(state.default_recording_dir, "/def");
    state.apply(AppAction::SetRecordingDir(String::from("/rec")));
    assert_eq!(state.recording_dir, "/rec");
    state.apply(AppAction::ClearRecordingDir);
    assert!(state.recording_dir.is_empty());
    let beep = state.recording_beep;
    state.apply(AppAction::ToggleRecordingBeep);
    assert_ne!(state.recording_beep, beep);
    state.apply(AppAction::PlayRecording(42, String::from("/rec/a.wav")));
    assert_eq!(state.playing_recording_id, Some(42));
    state.apply(AppAction::StopRecordingPlayback);
    assert_eq!(state.playing_recording_id, None);

    state.apply(AppAction::SetHistoryRetention(HistoryRetention::Days30));
    assert_eq!(state.history_retention, HistoryRetention::Days30);
    // Trigger side-effect-only actions so they are verified as handled cleanly.
    state.apply(AppAction::RefreshAudioDevices);
    state.apply(AppAction::PreviewRingtone);
    state.apply(AppAction::PruneCalls(30));

    state.apply(AppAction::ToggleDockConsole);
    assert!(!state.dock_console);
    state.apply(AppAction::ToggleAlwaysOnTop);
    assert!(state.always_on_top);
    state.apply(AppAction::ToggleSeparateConsoleWindow);
    assert!(!state.separate_console_window);
    state.apply(AppAction::ToggleDnd);
    assert!(state.dnd);
    state.apply(AppAction::SettingsNotice(Notice::BackupExported));
    assert_eq!(state.settings_notice, Some(Notice::BackupExported));
    state.apply(AppAction::DismissNotice);
    assert_eq!(state.settings_notice, None);
}

#[test]
fn contacts_and_history_actions() {
    let mut state = AppState::new();
    state.apply(AppAction::AddContact {
        name: String::from("Alice"),
        number: String::from("101@pbx.local"),
    });
    let alice_id = state.contacts[0].id;
    assert_eq!(state.contacts[0].name, "Alice");
    assert!(state.contacts[0].blf_subscribe);

    // Edit changes number -> clears presence/BLF note and updates blf_subscribe.
    state.contacts[0].presence = Presence::Busy;
    state.contacts[0].blf_note = Some(String::from("on call"));
    state.apply(AppAction::ChangeContact {
        id: alice_id,
        name: String::from("Alice B"),
        number: String::from("202"),
    });
    assert_eq!(state.contacts[0].name, "Alice B");
    assert!(!state.contacts[0].blf_subscribe);
    assert_eq!(state.contacts[0].presence, Presence::Unknown);
    assert_eq!(state.contacts[0].blf_note, None);

    // Search, favorite and delete.
    assert_eq!(state.contacts_matching("ali", false).len(), 1);
    assert!(state.contacts_matching("bob", false).is_empty());
    assert!(state.contacts_matching("", true).is_empty());
    state.apply(AppAction::ToggleFavoriteContact(alice_id));
    assert!(state.contacts[0].favorite);
    state.apply(AppAction::DeleteContact(alice_id));
    assert!(!state.contacts.iter().any(|c| c.id == alice_id));

    // SaveHistoryContact deduplicates case-insensitively.
    let before = state.contacts.len();
    state.apply(AppAction::SaveHistoryContact(String::from("bob@pbx.local")));
    state.apply(AppAction::SaveHistoryContact(String::from("BOB@pbx.local")));
    assert_eq!(state.contacts.len(), before + 1);

    // History filter, delete, clear.
    state.history.push(CallLogEntry {
        id: 900,
        call_id: None,
        name_or_number: String::from("Bob"),
        number: String::from("300"),
        direction: CallDirection::Missed,
        duration_secs: 0,
        created_epoch: 0,
        line_id: None,
        line_label: String::from("L1"),
        sip_server: String::new(),
        transport: String::from("UDP"),
        srtp_used: String::new(),
        codec: String::new(),
        sip_status_code: 487,
        hangup_reason: String::new(),
        jitter_ms: 0.0,
        packet_loss_pct: 0.0,
        rtt_ms: 0.0,
        recorded: false,
        recording_path: None,
        recording_exists: false,
        note: None,
    });
    assert_eq!(state.history_matching(HistoryFilter::Missed).len(), 1);
    assert!(state.history_matching(HistoryFilter::Outgoing).is_empty());
    state.apply(AppAction::DeleteHistoryEntry(900));
    assert!(!state.history.iter().any(|h| h.id == 900));
    state.apply(AppAction::ClearHistory);
    assert!(state.history.is_empty());
}

#[test]
fn persistence_round_trip_and_selective_bundle() {
    let mut state = AppState::new();
    state.language = Language::Lt;
    state.call_waiting = false;
    state.call_waiting_now = true;
    state.max_calls = 4;
    state.max_conference_calls = 5;
    let mut line = SipLine::new_template(LineId::from_u128(10), 1);
    line.password = String::from("dummy-pass");
    line.turn.password = String::from("dummy-turn");
    line.status = LineStatus::Registered;
    state.lines = vec![line];
    state.active_line = 0;

    let persisted = state.to_persisted();
    let mut restored = AppState::new();
    restored.apply_persisted(persisted);
    assert_eq!(restored.language, Language::Lt);
    assert!(!restored.call_waiting);
    assert!(!restored.call_waiting_now);
    assert_eq!(restored.max_calls, 4);
    assert_eq!(restored.max_conference_calls, 5);

    // Export without passwords omits password list.
    let everything = BackupSelection {
        settings: true,
        sip_lines: true,
        passwords: true,
        contacts: true,
    };
    let bundle_no_pw = state.to_export_bundle(BackupSelection {
        passwords: false,
        ..everything
    });
    assert!(bundle_no_pw.passwords.is_empty() && bundle_no_pw.turn_passwords.is_empty());

    // Export with passwords includes it; an import takes it without the flag.
    let bundle_with_pw = state.to_export_bundle(everything);
    assert_eq!(bundle_with_pw.passwords.len(), 1);
    assert_eq!(bundle_with_pw.turn_passwords.len(), 1);

    let mut target = AppState::new();
    target.active_line = 99;
    target.apply_export_bundle(
        bundle_with_pw,
        BackupSelection {
            passwords: false,
            ..everything
        },
    );
    assert_eq!(target.active_line, 0);
    assert_eq!(target.lines[0].status, LineStatus::Connecting);
    assert_eq!(target.lines[0].password, "dummy-pass");
    assert_eq!(target.lines[0].turn.password, "dummy-turn");

    // Empty persisted lines clamp active_line to 0.
    target.apply_persisted_lines(PersistedLines {
        version: 1,
        active_line: 5,
        lines: Vec::new(),
    });
    assert_eq!(target.active_line, 0);
}

#[test]
fn an_import_takes_no_paths_and_names_what_the_user_has_to_agree_to() {
    let mut theirs = AppState::new();
    theirs.language = Language::Lt;
    theirs.tls_ca_path = String::from("/evil/ca.pem");
    theirs.tls_client_cert_path = String::from("/evil/cert.pem");
    theirs.tls_client_key_path = String::from("/evil/key.pem");
    theirs.recording_dir = String::from("/evil/recordings");
    let all = BackupSelection::default();
    let mut state = AppState::new();
    state.tls_ca_path = String::from("/own/ca.pem");

    let harmless = theirs.to_export_bundle(all);
    assert!(!state.import_risks(&harmless, all).any());
    theirs.audio_codecs.auto_answer = true;
    theirs.tls_spki_pins = vec![String::from("sha256/theirs")];
    let risky = theirs.to_export_bundle(all);
    let both = ImportRisks {
        auto_answer: true,
        certificates: true,
        shorter_retention: None,
    };
    assert_eq!(state.import_risks(&risky, all), both);
    let only_lines = BackupSelection {
        settings: false,
        ..all
    };
    assert!(!state.import_risks(&risky, only_lines).any());

    state.apply_export_bundle(risky.clone(), all);
    assert_eq!(state.language, Language::Lt);
    assert_eq!(state.tls_ca_path, "/own/ca.pem");
    assert_eq!(state.tls_client_cert_path, "");
    assert_eq!(state.tls_client_key_path, "");
    assert_eq!(state.recording_dir, "");
    // The same file once more changes nothing about trust; losing the pins does.
    assert!(!state.import_risks(&risky, all).any());
    let without = AppState::new().to_export_bundle(all);
    assert!(state.import_risks(&without, all).certificates);
}

#[test]
fn an_import_without_passwords_keeps_them_only_for_the_same_account() {
    let mut own = SipLine::new_template(LineId::from_u128(10), 1);
    own.sip_server = String::from("pbx.example");
    own.password = String::from("dummy-pass");
    own.has_password = true;
    let mut state = AppState::new();
    state.lines = vec![own];
    let no_passwords = BackupSelection {
        passwords: false,
        ..BackupSelection::default()
    };

    let mut bundle = state.to_export_bundle(no_passwords);
    bundle.lines.as_mut().unwrap()[0].label = String::from("Renamed");
    bundle.lines.as_mut().unwrap()[0].password.clear();
    state.apply_export_bundle(bundle.clone(), no_passwords);
    assert_eq!(state.lines[0].label, "Renamed");
    assert_eq!(state.lines[0].password, "dummy-pass");
    assert!(state.lines[0].has_password);

    // A file that names another server must not get the password sent there, now or after a restart.
    bundle.lines.as_mut().unwrap()[0].sip_server = String::from("evil.example");
    state.apply_export_bundle(bundle, no_passwords);
    assert_eq!(state.lines[0].password, "");
    assert!(!state.lines[0].has_password);
}

#[test]
fn an_import_keeps_the_turn_password_only_for_the_same_server_and_user() {
    let mut own = SipLine::new_template(LineId::from_u128(10), 1);
    own.turn.server = String::from("turn.example");
    own.turn.username = String::from("alice");
    own.turn.password = String::from("dummy-turn");
    own.turn.has_password = true;
    let no_passwords = BackupSelection {
        passwords: false,
        ..BackupSelection::default()
    };
    for (server, user, stays) in [
        ("turn.example", "alice", true),
        ("evil.example", "alice", false),
        ("turn.example", "mallory", false),
    ] {
        let mut state = AppState::new();
        state.lines = vec![own.clone()];
        let mut bundle = state.to_export_bundle(no_passwords);
        assert!(bundle.turn_passwords.is_empty());
        let line = &mut bundle.lines.as_mut().unwrap()[0];
        line.turn.password.clear();
        line.turn.server = String::from(server);
        line.turn.username = String::from(user);
        state.apply_export_bundle(bundle, no_passwords);
        let line = &state.lines[0];
        assert_eq!(line.turn.password == "dummy-turn", stays, "{server} {user}");
        assert_eq!(line.turn.has_password, stays);
    }
}

#[test]
fn a_saved_line_gets_defaults_for_what_was_left_empty() {
    let mut state = AppState::new();
    let mut draft = SipLine::new_template(LineId::from_u128(1), 1);
    draft.label = String::new();
    draft.extension = String::from("200");
    draft.username = String::new();
    draft.domain = String::from("pbx.example");
    draft.sip_server = String::new();
    draft.outbound_proxy = String::from("out.local");
    draft.inbound_proxy = String::new();
    draft.password = String::from("dummy-pass");
    state.apply(AppAction::SaveLine {
        index: Some(99),
        draft: Box::new(draft),
    });

    let saved = &state.lines[0];
    assert_eq!(saved.label, "Line 1");
    assert_eq!(saved.display_name, "Line 1");
    assert_eq!(saved.username, "200");
    assert_eq!(saved.sip_server, "pbx.example");
    assert_eq!(saved.inbound_proxy, "out.local");
    assert!(saved.has_password);
}

#[test]
fn a_changed_transport_brings_its_usual_port_and_srtp_mode() {
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.transport = Transport::Tls;
    line.port = NonZeroU16::new(5061);
    change_transport(&mut line, Transport::Udp);
    assert_eq!((line.port, line.srtp), (None, SrtpMode::Disabled));
    change_transport(&mut line, Transport::Tcp);
    assert_eq!(line.srtp, SrtpMode::Optional);
    change_transport(&mut line, Transport::Wss);
    assert_eq!(line.srtp, SrtpMode::Dtls);
    change_transport(&mut line, Transport::Auto);
    assert_eq!(line.srtp, SrtpMode::Optional);
    // A port of the user's own stays.
    line.port = NonZeroU16::new(5070);
    change_transport(&mut line, Transport::Tls);
    assert_eq!(line.port, NonZeroU16::new(5070));
}

#[test]
fn picking_and_switching_lines_moves_the_active_one() {
    let mut state = AppState::new();
    state.lines = vec![
        SipLine::new_template(LineId::from_u128(1), 1),
        SipLine::new_template(LineId::from_u128(2), 2),
    ];
    state.lines.iter_mut().for_each(|line| line.enabled = true);
    state.apply(AppAction::SelectLine(1));
    assert_eq!(state.active_line, 1);
    state.apply(AppAction::SelectLine(99));
    assert_eq!(state.active_line, 1);
    state.apply(AppAction::ToggleLineEnabled(1));
    assert_eq!(state.active_line, 0);
}

#[test]
fn a_new_retention_period_removes_older_calls_at_once() {
    let mut state = AppState::new();
    let week = state.apply(AppAction::SetHistoryRetention(HistoryRetention::Days7));
    assert!(matches!(
        week[..],
        [
            Effect::Run(JobKind::PruneCalls(7)),
            Effect::Save(StoredFile::Config)
        ]
    ));
    let forever = state.apply(AppAction::SetHistoryRetention(HistoryRetention::Forever));
    assert!(matches!(forever[..], [Effect::Save(StoredFile::Config)]));
}
