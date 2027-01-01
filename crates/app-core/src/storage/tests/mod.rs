//! Tests for config, line and contact storage.

use std::num::{NonZeroU16, NonZeroU32};

use super::keychain::Keychain;
use super::secrets::SecretKind;
use super::*;
use crate::AppState;
use sip_core::Codec;

mod foreign_backup;

fn temp_contacts_path(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sipphone-{test}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    dir.join("contacts.json")
}

fn secret(line: u128, kind: SecretKind, text: &str) -> LineSecret {
    LineSecret {
        line_id: LineId::from_u128(line),
        kind,
        text: Zeroizing::new(text.to_owned()),
    }
}

#[test]
fn passwords_live_in_lines_toml_and_come_back_by_line_id() {
    let mut state = AppState::new();
    for id in [3, 4].map(LineId::from_u128) {
        let mut line = crate::SipLine::new_template(id, 1);
        line.has_password = true;
        state.lines.push(line);
    }
    let text = lines_toml(
        &state.to_persisted_lines(),
        &[
            secret(3, SecretKind::Sip, "pw-three"),
            secret(3, SecretKind::Turn, "turn-three"),
            secret(4, SecretKind::Turn, "turn-four"),
        ],
    )
    .expect("serialize");

    let found = secrets_in_file(&text).expect("parse");
    let of = |line, kind| {
        let found = found.get(&(LineId::from_u128(line), kind));
        found.map(|text| text.as_str())
    };
    assert_eq!(of(3, SecretKind::Sip), Some("pw-three"));
    assert_eq!(of(3, SecretKind::Turn), Some("turn-three"));
    assert_eq!(of(4, SecretKind::Sip), None);
    assert_eq!(of(4, SecretKind::Turn), Some("turn-four"));
    // The typed schema still reads the same file.
    let mut parsed: PersistedLines = parse_toml(&text).expect("typed parse");
    assert_eq!(parsed.lines.len(), 2);
    let first = &mut parsed.lines[0];
    assert!(
        first.password.is_empty() && first.turn.password.is_empty(),
        "the model never carries them from disk"
    );
    secrets::restore(&Keychain::default(), first, &found);
    assert_eq!(first.password, "pw-three");
    assert_eq!(first.turn.password, "turn-three");
    assert!(first.has_password && first.turn.has_password);
}

#[test]
fn only_passwords_that_there_are_go_to_be_saved() {
    let mut lines = [5, 6].map(|id| crate::SipLine::new_template(LineId::from_u128(id), 1));
    lines[0].password = String::from("sip");
    lines[1].turn.password = String::from("turn");
    let found = secrets_of(&lines);
    let found: Vec<_> = found
        .iter()
        .map(|secret| (secret.line_id, secret.kind, secret.text.as_str()))
        .collect();
    let expected = [
        (lines[0].id, SecretKind::Sip, "sip"),
        (lines[1].id, SecretKind::Turn, "turn"),
    ];
    assert_eq!(found, expected);
}

/// The Keychain is not asked: both passwords are in the file and stay there.
#[test]
fn a_password_that_the_file_keeps_is_saved_there_again() {
    let dir = std::env::temp_dir().join(format!("sipphone-secrets-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let mut state = AppState::new();
    state.lines = vec![crate::SipLine::new_template(LineId::from_u128(3), 1)];
    let old = [
        secret(3, SecretKind::Sip, "old"),
        secret(3, SecretKind::Turn, "old-turn"),
    ];
    let text = lines_toml(&state.to_persisted_lines(), &old).expect("serialize");
    fs::write(dir.join("lines.toml"), text).expect("write");
    let storage = Storage::new(Some(dir.clone()));
    let loaded = storage.load_lines_and_passwords().expect("loads");
    let mut data = loaded.expect("a file").data;
    assert_eq!(data.lines[0].turn.password, "old-turn");
    data.lines[0].password = String::from("new");
    data.lines[0].turn.password = String::from("new-turn");
    let saved = storage.save_lines_and_passwords(storage.ticket(), &data, secrets_of(&data.lines));
    saved.expect("saves");
    let again = storage.load_lines_and_passwords().expect("loads");
    let line = &again.expect("a file").data.lines[0];
    assert_eq!(line.password, "new");
    assert_eq!(line.turn.password, "new-turn");
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn unreadable_file_is_never_overwritten() {
    let path = temp_contacts_path("unreadable");
    let store = StoreGuard::new(StoredFile::Contacts, path.parent());
    fs::write(&path, "[{ broken").expect("write broken file");

    assert!(store.load(parse_json::<Vec<Contact>>).is_err());
    assert!(matches!(
        store.save("[]"),
        Err(AppError::OverwriteBlocked("contacts.json"))
    ));
    assert_eq!(fs::read_to_string(&path).expect("read"), "[{ broken");

    // Once the owner repairs the file and it reloads, saving works again.
    fs::write(&path, "[]").expect("repair file");
    let loaded = store.load(parse_json::<Vec<Contact>>);
    assert!(matches!(loaded, Ok(Some(contacts)) if contacts.is_empty()));
    store.save("[ ]").expect("save after repair");
    assert_eq!(fs::read_to_string(&path).expect("read"), "[ ]");

    fs::remove_dir_all(path.parent().expect("parent")).expect("cleanup");
}

#[test]
fn missing_file_can_be_created() {
    let path = temp_contacts_path("missing");
    let store = StoreGuard::new(StoredFile::Contacts, path.parent());
    assert!(store.save("[]").is_err(), "not loaded yet");

    let loaded = store.load(parse_json::<Vec<Contact>>);
    assert!(matches!(loaded, Ok(None)));
    store.save("[]").expect("first save");
    assert_eq!(fs::read_to_string(&path).expect("read"), "[]");

    fs::remove_dir_all(path.parent().expect("parent")).expect("cleanup");
}

#[test]
fn persisted_config_toml_round_trip() {
    let state = AppState::new();
    let cfg = state.to_persisted();
    let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
    let parsed: PersistedConfig = toml::from_str(&serialized).expect("deserialize config");
    assert_eq!(parsed.version, cfg.version);
    assert_eq!(parsed.prefs.language, cfg.prefs.language);
    assert_eq!(
        parsed.prefs.separate_console_window,
        cfg.prefs.separate_console_window
    );
    assert_eq!(parsed.prefs.history_retention, cfg.prefs.history_retention);
    assert_eq!(
        parsed.prefs.show_retention_settings,
        cfg.prefs.show_retention_settings
    );
}

#[test]
fn old_config_without_the_hidden_timeout_gets_five_seconds() {
    let state = AppState::new();
    let saved = toml::to_string_pretty(&state.to_persisted()).expect("serialize");
    assert!(saved.contains("sip_request_timeout_secs = 5"));

    let old: String = saved
        .lines()
        .filter(|l| !l.starts_with("sip_request_timeout_secs"))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed: PersistedConfig = toml::from_str(&old).expect("old config still loads");
    assert_eq!(parsed.prefs.sip_request_timeout_secs, 5);

    let tuned = saved.replace(
        "sip_request_timeout_secs = 5",
        "sip_request_timeout_secs = 12",
    );
    let parsed: PersistedConfig = toml::from_str(&tuned).expect("tuned config loads");
    assert_eq!(parsed.prefs.sip_request_timeout_secs, 12);
}

#[test]
fn persisted_lines_toml_round_trip() {
    let mut state = AppState::new();
    let mut draft = crate::SipLine::new_template(crate::LineId::now_v7(), 1);
    draft.label = String::from("Office");
    draft.domain = String::from("pbx.example.com");
    draft.username = String::from("201");
    draft.password = String::from("s3cr3t");
    draft.turn.password = String::from("s3cr3t-turn");
    state.apply(crate::AppAction::SaveLine {
        index: None,
        draft: Box::new(draft),
    });

    let lines = state.to_persisted_lines();
    let serialized = toml::to_string_pretty(&lines).expect("serialize lines");
    assert!(!serialized.contains("s3cr3t"));
    let parsed: PersistedLines = toml::from_str(&serialized).expect("deserialize lines");
    assert_eq!(parsed.lines.len(), 1);
    assert_eq!(parsed.lines[0].label, "Office");
    assert_eq!(parsed.lines[0].extension, "201");
    assert!(parsed.lines[0].has_password);
    assert!(parsed.lines[0].turn.has_password);
}

#[test]
fn export_bundle_toml_round_trip() {
    let state = AppState::new();
    let bundle = state.to_export_bundle(crate::BackupSelection::default());
    let serialized = toml::to_string_pretty(&bundle).expect("serialize bundle");
    let parsed: ExportBundle = toml::from_str(&serialized).expect("deserialize bundle");
    assert_eq!(parsed.version, 1);
    assert!(parsed.settings.is_some());
    assert!(parsed.lines.is_some());
    assert!(parsed.contacts.is_some());
}

#[test]
fn corrupt_config_and_lines_block_overwrite() {
    let dir = std::env::temp_dir().join(format!("sipphone-corrupt-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");

    let cfg_path = dir.join("config.toml");
    fs::write(&cfg_path, "version = [broken").expect("write corrupt config");
    let cfg_guard = StoreGuard::new(StoredFile::Config, Some(&dir));
    assert!(cfg_guard.load(parse_toml::<PersistedConfig>).is_err());
    assert!(matches!(
        cfg_guard.save("version = 1"),
        Err(AppError::OverwriteBlocked("config.toml"))
    ));
    assert_eq!(fs::read_to_string(&cfg_path).unwrap(), "version = [broken");

    let lines_path = dir.join("lines.toml");
    fs::write(&lines_path, "[[lines\nbroken").expect("write corrupt lines");
    let lines_guard = StoreGuard::new(StoredFile::Lines, Some(&dir));
    assert!(lines_guard.load(parse_toml::<PersistedLines>).is_err());
    assert!(matches!(
        lines_guard.save("version = 1"),
        Err(AppError::OverwriteBlocked("lines.toml"))
    ));

    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn config_missing_optional_fields_uses_defaults() {
    let state = AppState::new();
    let full = toml::to_string_pretty(&state.to_persisted()).expect("serialize");
    let stripped: String = full
        .lines()
        .filter(|l| {
            !l.starts_with("max_calls")
                && !l.starts_with("max_conference_calls")
                && !l.starts_with("recording_dir")
                && !l.starts_with("recording_beep")
                && !l.starts_with("history_retention")
                && !l.starts_with("media_timeout_secs")
                && !l.starts_with("session_timer_secs")
                && !l.starts_with("server_check_secs")
                && !l.starts_with("tls_spki_pins")
                && !l.starts_with("sip_request_timeout_secs")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parsed: PersistedConfig =
        parse_toml(&stripped).expect("config without optional fields parses");
    assert_eq!(parsed.version, crate::models::CONFIG_VERSION);
    assert_eq!(parsed.prefs.max_calls, sip_core::DEFAULT_MAX_CALLS);
    assert_eq!(parsed.prefs.max_conference_calls, 3);
    assert_eq!(parsed.prefs.server_check_secs, 25);
    assert_eq!(parsed.prefs.session_timer_secs, 300);
    assert_eq!(parsed.prefs.sip_request_timeout_secs, 5);
    assert!(parsed.prefs.recording_beep);
    assert!(parsed.prefs.recording_dir.is_empty());
    assert!(parsed.prefs.tls_spki_pins.is_empty());
}

#[test]
fn old_config_missing_echo_cancellation_and_auto_answer_defaults_false() {
    let state = AppState::new();
    let full = toml::to_string_pretty(&state.to_persisted()).expect("serialize");
    let stripped: String = full
        .lines()
        .filter(|l| !l.starts_with("echo_cancellation") && !l.starts_with("auto_answer"))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed: PersistedConfig =
        parse_toml(&stripped).expect("old config without echo/auto_answer");
    assert!(!parsed.prefs.echo_cancellation);
    assert!(!parsed.prefs.auto_answer);

    // Old config with echo_cancellation = true still loads.
    let legacy = full.replace("echo_cancellation = false", "echo_cancellation = true");
    let parsed_legacy: PersistedConfig = parse_toml(&legacy).expect("legacy config");
    assert!(parsed_legacy.prefs.echo_cancellation);
}

#[test]
fn a_line_from_before_tells_its_state_and_picks_what_is_new() {
    let mut state = AppState::new();
    state
        .lines
        .push(crate::SipLine::new_template(LineId::from_u128(1), 1));
    let raw = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    let is_new = |line: &&str| line.starts_with("publish_state") || line.starts_with("sync");
    let is_old = raw.lines().filter(|line| !is_new(line));
    let stripped = is_old.collect::<Vec<_>>().join("\n");
    assert!(stripped.len() < raw.len());
    let parsed: PersistedLines = parse_toml(&stripped).expect("old lines.toml");
    assert_eq!(parsed.lines.len(), 1);
    assert!(parsed.lines[0].publish_state && parsed.lines[0].dnd.sync);
}

#[test]
fn atomic_save_leaves_no_tmp_file_and_sets_owner_only_mode() {
    let dir = std::env::temp_dir().join(format!("sipphone-atomic-{}", std::process::id()));
    let path = dir.join("lines.toml");
    let guard = StoreGuard::new(StoredFile::Lines, Some(&dir));
    assert!(matches!(guard.load(parse_toml::<PersistedLines>), Ok(None)));

    let mut state = AppState::new();
    let mut line = crate::SipLine::new_template(LineId::from_u128(9), 1);
    line.has_password = true;
    state.lines.push(line);
    let text = lines_toml(
        &state.to_persisted_lines(),
        &[secret(9, SecretKind::Sip, "fallback-pw")],
    )
    .expect("serialize lines");
    guard.save(&text).expect("atomic save");

    assert!(!dir.join("lines.toml.tmp").exists());
    let loaded = secrets_in_file(&fs::read_to_string(&path).unwrap()).unwrap();
    let found = loaded.get(&(LineId::from_u128(9), SecretKind::Sip));
    assert_eq!(found.map(|found| found.as_str()), Some("fallback-pw"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn volumes_and_microphone_processing_are_saved_and_an_old_config_gets_the_defaults() {
    let mut state = AppState::new();
    state.audio_codecs.microphone_volume = 130;
    state.audio_codecs.speaker_volume = 45;
    state.audio_codecs.noise_suppression = true;
    state.audio_codecs.automatic_gain = true;
    let full = toml::to_string_pretty(&state.to_persisted()).expect("serialize");
    let mut loaded = AppState::new();
    loaded.apply_persisted(parse_toml(&full).expect("config"));
    let audio = &loaded.audio_codecs;
    assert_eq!((audio.microphone_volume, audio.speaker_volume), (130, 45));
    assert!(audio.noise_suppression);
    assert!(audio.automatic_gain);

    let old: String = full
        .lines()
        .filter(|l| {
            !l.contains("_volume")
                && !l.starts_with("noise_suppression")
                && !l.starts_with("automatic_gain")
        })
        .collect::<Vec<_>>()
        .join("\n");
    loaded.apply_persisted(parse_toml(&old).expect("old config"));
    let audio = &loaded.audio_codecs;
    assert_eq!((audio.microphone_volume, audio.speaker_volume), (100, 100));
    assert!(!audio.noise_suppression);
    assert!(!audio.automatic_gain);
}

#[test]
fn the_codec_order_is_saved_and_a_file_without_a_codec_gets_it_last_and_off() {
    let mut line = crate::SipLine::new_template(LineId::from_u128(1), 1);
    assert_eq!(line.codecs[0].codec, Codec::Pcma, "a new line prefers PCMA");
    line.codecs.swap(0, 3);
    line.codecs[1].enabled = false;
    let wanted = line.codecs.clone();
    let mut state = AppState::new();
    state.lines.push(line);
    let raw = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    let parsed: PersistedLines = parse_toml(&raw).expect("lines.toml");
    assert_eq!(parsed.lines[0].codecs, wanted);

    state.lines[0].codecs.truncate(1);
    state.lines[0].codecs.extend([wanted[0], wanted[2]]);
    let raw = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    let parsed: PersistedLines = parse_toml(&raw).expect("lines.toml");
    let read: Vec<_> = parsed.lines[0]
        .codecs
        .iter()
        .map(|c| (c.codec, c.enabled))
        .collect();
    let expected = [
        (Codec::Opus, true),
        (Codec::G722, true),
        (Codec::Pcma, false),
        (Codec::Pcmu, false),
    ];
    assert_eq!(read, expected, "each once");

    // A file from before the order existed.
    state.lines[0].codecs.clear();
    let raw = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    let old: String = raw
        .lines()
        .filter(|l| !l.starts_with("codecs"))
        .chain(["opus_enabled = false"])
        .collect::<Vec<_>>()
        .join("\n");
    let parsed: PersistedLines = parse_toml(&old).expect("old lines.toml");
    assert_eq!(parsed.lines[0].codecs[0].codec, Codec::Pcma);
    assert!(parsed.lines[0].codecs.iter().all(|c| c.enabled));
}

#[test]
fn two_data_folders_never_meet() {
    let root = std::env::temp_dir().join(format!("sipphone-two-{}", std::process::id()));
    let [first, second] = ["a", "b"].map(|name| Storage::new(Some(root.join(name))));
    assert!(matches!(first.load_contacts(), Ok(None)));
    first.save_contacts(first.ticket(), &[]).expect("save");
    assert!(matches!(first.load_contacts(), Ok(Some(_))));
    assert!(matches!(second.load_contacts(), Ok(None)));
    assert!(
        matches!(
            first.save_config(first.ticket(), &AppState::new().to_persisted()),
            Err(AppError::OverwriteBlocked(_))
        ),
        "never loaded here"
    );

    assert!(first.calls.load().expect("empty log").is_empty());
    assert!(root.join("a/calls.db").exists() && !root.join("b/calls.db").exists());
    // Windows does not delete a database that is still open.
    drop((first, second));
    fs::remove_dir_all(&root).expect("cleanup");
}

#[test]
fn without_a_data_folder_everything_is_refused_and_nothing_breaks() {
    let storage = Storage::new(None);
    assert!(matches!(storage.load_config(), Err(AppError::NoDataDir)));
    assert!(matches!(storage.calls.load(), Err(AppError::NoDataDir)));
    assert_eq!(storage.contacts_modified_time(), None);
}

#[test]
fn lines_of_an_older_version_keep_their_ports() {
    let mut state = AppState::new();
    let mut line = crate::SipLine::new_template(LineId::from_u128(1), 1);
    line.port = NonZeroU16::new(5070);
    state.lines = vec![line];
    let raw = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    assert!(raw.contains("port = 5070") && !raw.contains("backup_port"));
    let old = raw.replace(
        "port = 5070",
        "port = \"5070\"\nbackup_port = \"\"\nregister_expires = \"120\"",
    );
    let parsed: PersistedLines = parse_toml(&old).expect("old lines.toml");
    let line = &parsed.lines[0];
    assert_eq!((line.port, line.backup_port), (NonZeroU16::new(5070), None));
    assert_eq!(line.register_expires, NonZeroU32::new(120));
}

#[test]
fn forgetting_a_password_stops_older_saves_and_no_newer_one() {
    let storage = Storage::new(None);
    let [older, forget, newer] = [(); 3].map(|()| storage.ticket());
    drop(storage.lines.supersede(forget));
    assert!(storage.lines.turn(older).is_none());
    assert!(storage.lines.turn(newer).is_some());
    drop(storage.lines.supersede(forget));
    assert!(storage.lines.turn(older).is_none());
    assert!(storage.lines.turn(newer).is_some(), "still the newest");
}
