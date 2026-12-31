//! Saves that finish in another order than they were made.

use std::fs;
use std::path::PathBuf;

use sip_core::{LineId, SipLine};

use super::*;
use crate::AppState;
use crate::storage::secrets_of;

/// An empty data folder whose files count as loaded.
fn jobs(test: &str) -> (PathBuf, Jobs) {
    let dir = std::env::temp_dir().join(format!("sipphone-jobs-{test}-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let storage = Storage::new(Some(dir.clone()));
    assert!(matches!(storage.load_config(), Ok(None)));
    assert!(matches!(storage.load_contacts(), Ok(None)));
    (dir, Jobs::new(storage))
}

/// Runs the jobs one after another and expects no complaint.
fn run(jobs: impl IntoIterator<Item = Job>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    for job in jobs {
        assert!(runtime.block_on(job).is_empty());
    }
}

fn config(max_calls: u32) -> PersistedConfig {
    let mut config = AppState::new().to_persisted();
    config.prefs.max_calls = max_calls;
    config
}

#[test]
fn a_late_older_save_does_not_undo_a_newer_one() {
    let (dir, jobs) = jobs("order");
    let older = jobs.store_config(config(3));
    let newer = jobs.store_config(config(4));
    run([newer, older]);
    let saved = jobs.storage.load_config().expect("config").expect("saved");
    assert_eq!(saved.data.prefs.max_calls, 4);

    run([jobs.store_config(config(5))]);
    let saved = jobs.storage.load_config().expect("config").expect("saved");
    assert_eq!(
        saved.data.prefs.max_calls, 5,
        "the next save is not held back"
    );
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_late_older_save_does_not_bring_an_old_password_back() {
    let (dir, jobs) = jobs("password");
    let id = LineId::from_u128(7);
    let mut state = AppState::new();
    state.lines.push(SipLine::new_template(id, 1));
    // A password that is already in the file stays there, so the test never meets the Keychain.
    let text = toml::to_string_pretty(&state.to_persisted_lines()).expect("lines");
    let text = text.replacen("[[lines]]", "[[lines]]\npassword = \"first\"", 1);
    fs::write(dir.join("lines.toml"), text).expect("lines.toml");
    assert!(matches!(
        jobs.storage.load_lines_and_passwords(),
        Ok(Some(_))
    ));

    let save = |password: &str| {
        let mut lines = state.lines.clone();
        lines[0].password = String::from(password);
        jobs.store_lines(state.to_persisted_lines(), secrets_of(&lines))
    };
    let older = save("older");
    let newer = save("newer");
    run([newer, older]);
    let saved = fs::read_to_string(dir.join("lines.toml")).expect("lines.toml");
    assert!(saved.contains("\"newer\"") && !saved.contains("\"older\""));
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn saves_at_the_same_time_leave_the_newest_whole_file() {
    const SAVES: u32 = 32;
    let (dir, jobs) = jobs("parallel");
    let storage = &jobs.storage;
    let tickets: Vec<_> = (1..=SAVES).map(|n| (n, storage.ticket())).collect();
    std::thread::scope(|scope| {
        for (n, ticket) in tickets {
            scope.spawn(move || storage.save_config(ticket, &config(n)).expect("save"));
        }
    });
    let saved = storage.load_config().expect("whole file").expect("saved");
    assert_eq!(saved.data.prefs.max_calls, SAVES);
    assert!(!dir.join("config.toml.tmp").exists());
    fs::remove_dir_all(dir).expect("cleanup");
}
