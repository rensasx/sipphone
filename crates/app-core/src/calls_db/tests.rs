use super::*;
use crate::{AppAction, AppState, CallEvent, SipEvent};

/// Makes `state` ring with an incoming call, the way the engine reports one.
fn ring(state: &mut AppState) {
    state.apply(AppAction::SipEvent(SipEvent::Call {
        call_id: 1,
        event: CallEvent::Incoming {
            line_id: LineId::from_u128(1),
            number: String::from("102"),
            name: None,
            diverted_from: None,
        },
    }));
    let status = sip_core::CallStatus {
        call_id: 1,
        held: false,
        muted: false,
        recording: false,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    state.apply(AppAction::SipEvent(SipEvent::Calls(sip_core::CallsState {
        current: Some(1),
        can_join: false,
        calls: vec![status],
    })));
}

#[test]
fn migrations_set_schema_version_and_are_idempotent() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    run_migrations(&conn).expect("first migration");
    run_migrations(&conn).expect("second migration");
    let version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .expect("user_version");
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn v1_rows_migrate_without_placeholder_values() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    conn.execute_batch(
        "CREATE TABLE calls (
            id INTEGER PRIMARY KEY AUTOINCREMENT, created_epoch INTEGER NOT NULL,
            timestamp_label TEXT NOT NULL, direction TEXT NOT NULL,
            name_or_number TEXT NOT NULL, remote_uri TEXT NOT NULL,
            duration_secs INTEGER NOT NULL, line_id INTEGER, line_label TEXT NOT NULL,
            sip_server TEXT NOT NULL, transport TEXT NOT NULL, srtp_used TEXT NOT NULL,
            codec TEXT NOT NULL, sip_status_code INTEGER NOT NULL,
            hangup_reason TEXT NOT NULL, jitter_ms REAL NOT NULL,
            packet_loss_pct REAL NOT NULL, rtt_ms REAL NOT NULL,
            recorded INTEGER NOT NULL, note TEXT
        );
        INSERT INTO calls VALUES (7, 1000, 'Just now', 'Outgoing', 'NOC', '911', 65, 1,
            'Office', 'pbx', 'UDP', 'Disabled', 'PCMA 8kHz', 200, 'Normal Clearing',
            3.4, 0.0, 22.0, 0, 'keep me');
        PRAGMA user_version = 1;",
    )
    .expect("v1 database");

    run_migrations(&conn).expect("migrate v1");

    let calls = load_with_conn(&conn).expect("load");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, 7);
    assert_eq!(calls[0].created_epoch, 1000);
    assert_eq!(calls[0].note.as_deref(), Some("keep me"));
    assert_eq!(calls[0].line_id, None);
    assert_eq!(calls[0].codec, "");
    assert_eq!((calls[0].jitter_ms, calls[0].rtt_ms), (0.0, 0.0));
}

#[test]
fn stored_call_keeps_its_time_and_direction() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    run_migrations(&conn).expect("migrate");
    let mut state = AppState::new();
    ring(&mut state);
    state.apply(AppAction::AcceptCall);
    state.apply(AppAction::SipEvent(SipEvent::Call {
        call_id: 1,
        event: CallEvent::Answered,
    }));
    state.apply(AppAction::HangupCall);
    let mut entry = state.history[0].clone();
    entry.created_epoch = 1234;
    entry.line_id = Some(LineId::now_v7());

    insert_with_conn(&conn, &entry).expect("insert");

    let calls = load_with_conn(&conn).expect("load");
    assert_eq!(calls[0].created_epoch, 1234);
    assert_eq!(calls[0].direction, CallDirection::Incoming);
    assert_eq!(calls[0].line_id, entry.line_id);
}

#[test]
fn call_made_after_clearing_history_can_be_deleted() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    run_migrations(&conn).expect("migrate");
    let finish_call = |state: &mut AppState| {
        ring(state);
        state.apply(AppAction::HangupCall);
        state.history[0].clone()
    };
    let mut state = AppState::new();
    for _ in 0..3 {
        insert_with_conn(&conn, &finish_call(&mut state)).expect("insert");
    }
    conn.execute("DELETE FROM calls", []).expect("clear");

    // After a restart the provisional ID starts over, but SQLite keeps counting.
    let mut state = AppState::new();
    state.apply(AppAction::HistoryLoaded(
        load_with_conn(&conn).expect("load"),
    ));
    let entry = finish_call(&mut state);
    let stored_id = insert_with_conn(&conn, &entry).expect("insert");
    assert_ne!(entry.id, stored_id);
    state.apply(AppAction::CallStored {
        local_id: entry.id,
        stored_id,
    });
    assert_eq!(state.history[0].id, stored_id);
    assert!(finish_call(&mut state).id > stored_id);

    delete_with_conn(&conn, stored_id).expect("delete");
    assert!(load_with_conn(&conn).expect("load").is_empty());
}

#[test]
fn prune_older_than_removes_only_expired_rows() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    conn.execute_batch(
        "CREATE TABLE calls (id INTEGER PRIMARY KEY AUTOINCREMENT, created_epoch INTEGER NOT NULL);",
    )
    .expect("create table");
    conn.execute("INSERT INTO calls (created_epoch) VALUES (1000)", [])
        .expect("insert old");
    conn.execute("INSERT INTO calls (created_epoch) VALUES (5000)", [])
        .expect("insert recent");

    let deleted = prune_with_conn(&conn, 3000).expect("prune");
    assert_eq!(deleted, 1);

    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM calls", [], |r| r.get(0))
        .expect("count");
    assert_eq!(remaining, 1);
}

#[test]
fn v2_and_v3_databases_migrate_to_current_schema() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    conn.execute_batch(
        "CREATE TABLE calls (
            id INTEGER PRIMARY KEY AUTOINCREMENT, created_epoch INTEGER NOT NULL,
            direction TEXT NOT NULL, name_or_number TEXT NOT NULL, remote_uri TEXT NOT NULL,
            duration_secs INTEGER NOT NULL, line_id INTEGER, line_label TEXT NOT NULL,
            sip_server TEXT NOT NULL, transport TEXT NOT NULL, srtp_used TEXT NOT NULL,
            codec TEXT NOT NULL, sip_status_code INTEGER NOT NULL,
            hangup_reason TEXT NOT NULL, jitter_ms REAL NOT NULL,
            packet_loss_pct REAL NOT NULL, rtt_ms REAL NOT NULL,
            recorded INTEGER NOT NULL, note TEXT
        );
        INSERT INTO calls VALUES (1, 100, 'UnknownDir', 'A', '100', 5, 1, 'L', 's',
            'UDP', '', '', 200, 'ok', 0, 0, 0, 0, NULL);
        PRAGMA user_version = 2;",
    )
    .expect("v2 schema");
    run_migrations(&conn).expect("migrate v2");
    let version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, SCHEMA_VERSION);
    let calls = load_with_conn(&conn).expect("load");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].direction, CallDirection::Outgoing);
    assert_eq!(calls[0].line_id, None);
    assert_eq!(calls[0].recording_path, None);
    assert!(!calls[0].recording_exists);
}

#[test]
fn prune_zero_days_is_rejected() {
    assert!(matches!(
        CallsDb::new(None).prune_older_than(0),
        Err(AppError::InvalidRetention(0))
    ));
}

#[test]
fn recording_exists_reflects_file_on_disk() {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    run_migrations(&conn).expect("migrate");
    let dir = std::env::temp_dir().join(format!("sipphone-db-rec-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let existing = dir.join("exists.wav");
    fs::write(&existing, b"RIFF").expect("write dummy wav");
    let missing = dir.join("missing.wav");

    let mut state = AppState::new();
    ring(&mut state);
    state.apply(AppAction::HangupCall);
    let mut entry = state.history[0].clone();
    entry.recorded = true;
    entry.recording_path = Some(existing.display().to_string());
    insert_with_conn(&conn, &entry).expect("insert existing");
    entry.recording_path = Some(missing.display().to_string());
    insert_with_conn(&conn, &entry).expect("insert missing");

    let loaded = load_with_conn(&conn).expect("load");
    assert_eq!(loaded.len(), 2);
    assert!(!loaded[0].recording_exists);
    assert!(loaded[1].recording_exists);

    fs::remove_dir_all(&dir).expect("cleanup");
}
