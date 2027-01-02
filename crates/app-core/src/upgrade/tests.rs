//! Files of an older and of a newer version of the app.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::storage::Storage;
use crate::{Notice, StoredFile};

/// An empty data folder.
fn folder(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("test-upgrade-{test}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// The copies of `file` in `dir`.
fn backups(dir: &Path, file: &str) -> Vec<PathBuf> {
    let start = format!("{file}.old-");
    fs::read_dir(dir)
        .expect("folder")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(&start))
        })
        .collect()
}

/// `lines.toml` with two lines that keep their passwords in it.
fn two_lines() -> String {
    let mut state = AppState::new();
    for id in [1, 2] {
        let mut line = SipLine::new_template(LineId::from_u128(id), 1);
        line.label = format!("Line of {id}");
        state.lines.push(line);
    }
    toml::to_string_pretty(&state.to_persisted_lines())
        .expect("lines")
        .replace("[[lines]]", "[[lines]]\npassword = \"secret\"")
}

/// How `lines.toml` of this version begins.
fn this_version() -> String {
    format!("version = {}\n", crate::models::LINES_VERSION)
}

/// The same lines as an older version wrote them.
fn older_lines() -> String {
    two_lines().replace(&this_version(), "version = 1\n")
}

fn read<T: DeserializeOwned>(text: &str) -> T {
    toml::from_str(text).expect("readable")
}

#[test]
fn a_file_of_this_version_is_left_alone() {
    let raw = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    assert!(config(&raw).expect("TOML").is_none());
    assert!(lines(&two_lines()).expect("TOML").is_none());
}

#[test]
fn unknown_keys_of_a_line_go_and_its_passwords_stay() {
    let raw = two_lines()
        .replacen("[[lines]]", "[[lines]]\nmoon_phase = 3", 1)
        .replacen(
            "[lines.turn]",
            "[lines.turn]\nmoon_phase = 3\npassword = \"relay\"",
            1,
        );
    let new = lines(&raw).expect("TOML").expect("changed");
    assert!(new.reset.is_empty(), "nothing of the user is lost");
    assert!(!new.text.contains("moon_phase"));
    assert_eq!(new.text.matches("password = \"secret\"").count(), 2);
    assert!(new.text.contains("password = \"relay\""));
}

#[test]
fn a_retired_key_leaves_the_file() {
    let full = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    let old = full
        .replace(
            &format!("version = {}\n", crate::models::CONFIG_VERSION),
            "version = 2\n",
        )
        .replace(
            "lock_retention_settings = false",
            "show_retention_settings = false",
        );
    let new = config(&old).expect("TOML").expect("changed");
    assert!(new.reset.is_empty(), "nothing of the user is lost");
    assert_eq!(read::<Table>(&new.text), read::<Table>(&full));
}

#[test]
fn a_missing_setting_is_added_with_its_default() {
    let full = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    // `accent` had to be there before, `max_calls` did not.
    let old: String = full
        .lines()
        .filter(|line| !line.starts_with("accent") && !line.starts_with("max_calls"))
        .map(|line| format!("{line}\n"))
        .collect();
    let new = config(&old).expect("TOML").expect("changed");
    assert!(new.reset.is_empty(), "nothing of the user is lost");
    assert_eq!(read::<Table>(&new.text), read::<Table>(&full));
}

#[test]
fn an_unknown_value_is_ignored_and_the_others_stay() {
    let raw = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    let raw = raw
        .replace("theme_mode = \"System\"", "theme_mode = \"Sepia\"")
        .replace("max_calls = 8", "max_calls = 3")
        + "\n[from_the_future]\nkey = 1\n";
    let new = config(&raw).expect("TOML").expect("changed");
    assert_eq!(new.reset, ["theme_mode"]);
    let saved: PersistedConfig = read(&new.text);
    assert_eq!(saved.prefs.theme_mode, crate::ThemeMode::System);
    assert_eq!(saved.prefs.max_calls, 3);
    assert!(!new.text.contains("from_the_future"));
}

#[test]
fn an_odd_value_costs_neither_the_line_nor_the_others() {
    let raw = two_lines()
        .replacen("srtp = \"Optional\"", "srtp = \"Quantum\"", 1)
        .replacen("active_line = 0", "active_line = \"first\"", 1);
    let new = lines(&raw).expect("TOML").expect("changed");
    assert_eq!(new.reset, ["lines[0].srtp", "active_line"]);
    let saved: PersistedLines = read(&new.text);
    let line = &saved.lines[0];
    assert_eq!(line.id, LineId::from_u128(1));
    assert_eq!(line.label, "Line of 1");
    assert_eq!(line.srtp, SrtpMode::Mandatory, "never less than was asked");
    assert_eq!(saved.lines[1].srtp, SrtpMode::Optional);
    assert_eq!(new.text.matches("password = \"secret\"").count(), 2);
}

#[test]
fn a_line_without_a_known_certificate_kind_shows_an_ecdsa_one() {
    let key = "dtls_certificate = \"Ecdsa\"\n";
    let full = two_lines();
    assert_eq!(full.matches(key).count(), 2);
    let raw = full
        .replacen(key, "", 1)
        .replacen(key, "dtls_certificate = \"Dsa\"\n", 1);
    let new = lines(&raw).expect("TOML").expect("changed");
    assert_eq!(new.reset, ["lines[1].dtls_certificate"]);
    assert_eq!(new.text.matches(key).count(), 2);
}

#[test]
fn entries_that_are_no_lines_are_left_out() {
    let new = lines("version = 2\nactive_line = 0\nlines = [1, \"two\"]");
    let new = new.expect("TOML").expect("changed");
    assert_eq!(new.reset, ["lines"]);
    assert!(read::<PersistedLines>(&new.text).lines.is_empty());
    let new = lines("lines = 5").expect("TOML").expect("changed");
    assert_eq!(new.reset, ["lines"]);
}

#[test]
fn an_older_file_is_copied_and_rewritten_once() {
    let dir = folder("older");
    let old = older_lines();
    fs::write(dir.join("lines.toml"), &old).expect("lines.toml");

    let storage = Storage::new(Some(dir.clone()));
    let loaded = storage.load_lines_and_passwords();
    let loaded = loaded.expect("readable").expect("there");
    assert_eq!(loaded.notice, None, "nothing was lost");
    assert_eq!(loaded.data.lines[1].password, "secret");
    let copies = backups(&dir, "lines.toml");
    assert_eq!(copies.len(), 1);
    assert_eq!(fs::read_to_string(&copies[0]).expect("copy"), old);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&copies[0]).expect("copy").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "it may hold passwords");
    }
    let new = fs::read_to_string(dir.join("lines.toml")).expect("lines.toml");
    assert!(new.contains(&this_version()));

    fs::remove_file(&copies[0]).expect("remove the copy");
    let again = Storage::new(Some(dir.clone())).load_lines_and_passwords();
    assert!(matches!(again, Ok(Some(_))));
    assert!(backups(&dir, "lines.toml").is_empty(), "not a second time");
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_file_of_a_newer_version_is_copied_and_the_user_hears_what_was_reset() {
    let dir = folder("newer");
    let raw = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    let newer = raw
        .replace("version = 2", "version = 99")
        .replace("ringtone = \"ApexPulse\"", "ringtone = \"Whale\"");
    fs::write(dir.join("config.toml"), &newer).expect("config.toml");

    let storage = Storage::new(Some(dir.clone()));
    let loaded = storage.load_config().expect("readable").expect("there");
    let copies = backups(&dir, "config.toml");
    let name = copies[0].file_name().expect("name").to_string_lossy();
    let expected = Notice::ValuesReset {
        file: StoredFile::Config,
        backup: Some(name.into_owned()),
    };
    assert_eq!(loaded.notice, Some(expected));
    assert_eq!(fs::read_to_string(&copies[0]).expect("copy"), newer);
    let saved = storage.save_config(storage.ticket(), &AppState::new().to_persisted());
    saved.expect("the file can be saved again");
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn no_copy_is_made_when_the_config_file_says_so() {
    let dir = folder("no-copies");
    let raw = toml::to_string_pretty(&AppState::new().to_persisted()).expect("config");
    let raw = raw.replace("backup_days = 30", "backup_days = 0");
    fs::write(dir.join("config.toml"), raw.replace("Azure", "Plaid")).expect("config.toml");
    let old = older_lines();
    fs::write(dir.join("lines.toml"), &old).expect("lines.toml");

    let storage = Storage::new(Some(dir.clone()));
    assert!(matches!(storage.load_lines_and_passwords(), Ok(Some(_))));
    let loaded = storage.load_config().expect("readable").expect("there");
    let expected = Notice::ValuesReset {
        file: StoredFile::Config,
        backup: None,
    };
    assert_eq!(loaded.notice, Some(expected));
    assert_eq!(loaded.data.prefs.backup_days, 0);
    for file in ["config.toml", "lines.toml"] {
        assert!(backups(&dir, file).is_empty());
    }
    let lines = fs::read_to_string(dir.join("lines.toml")).expect("lines.toml");
    assert!(lines.contains(&this_version()), "upgraded all the same");
    let config = fs::read_to_string(dir.join("config.toml")).expect("config.toml");
    assert!(config.starts_with("# ") && config.contains("#   backup_days = 0"));
    assert!(config.contains("\nbackup_days = 0"), "the choice stays");
    fs::remove_dir_all(dir).expect("cleanup");
}

#[cfg(unix)]
#[test]
fn without_a_copy_the_old_file_stays_and_the_lines_still_work() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("read-only");
    let old = older_lines();
    fs::write(dir.join("lines.toml"), &old).expect("lines.toml");
    let allow = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode));
    allow(0o500).expect("read-only folder");

    let storage = Storage::new(Some(dir.clone()));
    let loaded = storage.load_lines_and_passwords();
    allow(0o700).expect("writable folder");
    let loaded = loaded.expect("readable").expect("there");
    assert_eq!(loaded.data.lines.len(), 2);
    assert!(matches!(loaded.notice, Some(Notice::Failed { .. })));
    let save = storage.save_lines_and_passwords(storage.ticket(), &loaded.data, Vec::new());
    assert!(matches!(save, Err(AppError::OverwriteBlocked(_))));
    let kept = fs::read_to_string(dir.join("lines.toml")).expect("lines.toml");
    assert_eq!(kept, old);
    fs::remove_dir_all(dir).expect("cleanup");
}
