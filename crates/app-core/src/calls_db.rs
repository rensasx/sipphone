//! SQLite (`calls.db`) persistent call detail record (CDR) storage with WAL and schema migrations.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use tracing::warn;

use crate::private_file;
use crate::{AppError, AppResult};
use crate::{CallDirection, CallLogEntry, CallsDbStats, LineId, now_epoch_secs};

const SCHEMA_VERSION: i64 = 4;

/// The call log of one data folder, opened by its first use.
pub(crate) struct CallsDb {
    path: Option<PathBuf>,
    conn: Mutex<Option<Connection>>,
}

impl CallsDb {
    pub(crate) fn new(data_dir: Option<&Path>) -> Self {
        Self {
            path: data_dir.map(|dir| dir.join("calls.db")),
            conn: Mutex::new(None),
        }
    }

    fn open(&self) -> AppResult<Connection> {
        let path = self.path.as_deref().ok_or(AppError::NoDataDir)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        // SQLite gives its `-wal` and `-shm` files the rights of the database.
        private_file::claim(path)?;
        let conn = Connection::open(path)?;
        run_migrations(&conn)?;
        Ok(conn)
    }

    fn with<T>(&self, work: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let mut slot = self.conn.lock().map_err(|_| AppError::DbLock)?;
        let conn = match &mut *slot {
            Some(conn) => conn,
            closed => closed.insert(self.open()?),
        };
        work(conn)
    }

    /// Initializes `calls.db` (if needed) and loads up to the latest 500 detailed call records.
    pub(crate) fn load(&self) -> AppResult<Vec<CallLogEntry>> {
        self.with(load_with_conn)
    }

    /// Inserts a single detailed call record into `calls.db` and returns its assigned ID.
    pub(crate) fn insert(&self, entry: &CallLogEntry) -> AppResult<u64> {
        self.with(|conn| insert_with_conn(conn, entry))
    }

    /// Attaches a saved recording file path to an existing call history row.
    pub(crate) fn set_recording(&self, id: u64, path: &str) -> AppResult<()> {
        self.with(|conn| {
            conn.execute(
                "UPDATE calls SET recorded = 1, recording_path = ?2 WHERE id = ?1",
                params![id as i64, path],
            )?;
            Ok(())
        })
    }

    /// Deletes a single call record by ID from `calls.db`.
    pub(crate) fn delete(&self, id: u64) -> AppResult<()> {
        self.with(|conn| delete_with_conn(conn, id))
    }

    /// Clears all call records from `calls.db`.
    pub(crate) fn clear(&self) -> AppResult<()> {
        self.with(|conn| {
            conn.execute("DELETE FROM calls", [])?;
            Ok(())
        })
    }

    /// Deletes call records older than `days` days from `calls.db` and returns deleted count.
    pub(crate) fn prune_older_than(&self, days: u64) -> AppResult<usize> {
        if days == 0 {
            return Err(AppError::InvalidRetention(days));
        }
        self.with(|conn| {
            let cutoff = now_epoch_secs().saturating_sub(days.saturating_mul(86_400)) as i64;
            prune_with_conn(conn, cutoff)
        })
    }

    /// Returns total stored call count and `calls.db` file size in bytes.
    pub(crate) fn stats(&self) -> CallsDbStats {
        let db_size_bytes = self
            .path
            .as_deref()
            .and_then(|path| fs::metadata(path).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let total_calls = self
            .with(|conn| {
                let count: i64 = conn.query_row("SELECT COUNT(*) FROM calls", [], |r| r.get(0))?;
                Ok(count.max(0) as u64)
            })
            .unwrap_or_else(|err| {
                warn!(%err, "failed to query calls.db count");
                0
            });
        CallsDbStats {
            total_calls,
            db_size_bytes,
        }
    }
}

fn run_migrations(conn: &Connection) -> AppResult<()> {
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
    // Take the write lock before reading the version: another process may open
    // the database at the same time, and only one of them may migrate it.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    if version < 1 {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS calls (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                created_epoch   INTEGER NOT NULL,
                timestamp_label TEXT NOT NULL,
                direction       TEXT NOT NULL,
                name_or_number  TEXT NOT NULL,
                remote_uri      TEXT NOT NULL,
                duration_secs   INTEGER NOT NULL,
                line_id         INTEGER,
                line_label      TEXT NOT NULL,
                sip_server      TEXT NOT NULL,
                transport       TEXT NOT NULL,
                srtp_used       TEXT NOT NULL,
                codec           TEXT NOT NULL,
                sip_status_code INTEGER NOT NULL,
                hangup_reason   TEXT NOT NULL,
                jitter_ms       REAL NOT NULL,
                packet_loss_pct REAL NOT NULL,
                rtt_ms          REAL NOT NULL,
                recorded        INTEGER NOT NULL,
                note            TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_calls_created ON calls(created_epoch DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_calls_direction ON calls(direction);",
        )?;
    }
    if version < 2 {
        // v1 stored a constant "Just now" label and placeholder RTP/codec values
        // that were never measured; the call time already lives in `created_epoch`.
        conn.execute_batch(
            "ALTER TABLE calls DROP COLUMN timestamp_label;
            UPDATE calls SET codec = '', jitter_ms = 0, packet_loss_pct = 0, rtt_ms = 0;",
        )?;
    }
    if version < 3 {
        conn.execute_batch("ALTER TABLE calls ADD COLUMN recording_path TEXT;")?;
    }
    if version < 4 {
        // Lines are identified by UUID; the old line numbers mean nothing any more.
        conn.execute_batch(
            "ALTER TABLE calls DROP COLUMN line_id;
            ALTER TABLE calls ADD COLUMN line_id TEXT;",
        )?;
    }
    if version < SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

fn direction_to_str(dir: CallDirection) -> &'static str {
    match dir {
        CallDirection::Incoming => "Incoming",
        CallDirection::Outgoing => "Outgoing",
        CallDirection::Missed => "Missed",
    }
}

fn direction_from_str(s: &str) -> CallDirection {
    match s {
        "Incoming" => CallDirection::Incoming,
        "Missed" => CallDirection::Missed,
        _ => CallDirection::Outgoing,
    }
}

fn load_with_conn(conn: &Connection) -> AppResult<Vec<CallLogEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, created_epoch, direction, name_or_number, remote_uri,
                    duration_secs, line_id, line_label, sip_server, transport,
                    srtp_used, codec, sip_status_code, hangup_reason,
                    jitter_ms, packet_loss_pct, rtt_ms, recorded, note, recording_path
             FROM calls
             ORDER BY id DESC
             LIMIT 500",
    )?;

    let rows = stmt.query_map([], |row| {
        let dir_str: String = row.get(2)?;
        let line_id_opt: Option<String> = row.get(6)?;
        let status_code: i64 = row.get(12)?;
        let recorded_int: i64 = row.get(17)?;
        let recording_path: Option<String> = row.get(19)?;
        let recording_exists = recording_path
            .as_deref()
            .is_some_and(|p| Path::new(p).is_file());
        Ok(CallLogEntry {
            id: row.get::<_, i64>(0)? as u64,
            created_epoch: row.get::<_, i64>(1)?.max(0) as u64,
            direction: direction_from_str(&dir_str),
            name_or_number: row.get(3)?,
            number: row.get(4)?,
            duration_secs: row.get::<_, i64>(5)? as u64,
            line_id: line_id_opt.and_then(|v| LineId::parse_str(&v).ok()),
            line_label: row.get(7)?,
            sip_server: row.get(8)?,
            transport: row.get(9)?,
            srtp_used: row.get(10)?,
            codec: row.get(11)?,
            sip_status_code: status_code.clamp(0, u16::MAX as i64) as u16,
            hangup_reason: row.get(13)?,
            jitter_ms: row.get::<_, f64>(14)? as f32,
            packet_loss_pct: row.get::<_, f64>(15)? as f32,
            rtt_ms: row.get::<_, f64>(16)? as f32,
            recorded: recorded_int != 0,
            recording_path,
            recording_exists,
            call_id: None,
            note: row.get(18)?,
        })
    })?;

    Ok(rows.flatten().collect())
}

fn insert_with_conn(conn: &Connection, entry: &CallLogEntry) -> AppResult<u64> {
    conn.execute(
            "INSERT INTO calls (
                created_epoch, direction, name_or_number, remote_uri,
                duration_secs, line_id, line_label, sip_server, transport,
                srtp_used, codec, sip_status_code, hangup_reason,
                jitter_ms, packet_loss_pct, rtt_ms, recorded, note, recording_path
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                entry.created_epoch as i64,
                direction_to_str(entry.direction),
                entry.name_or_number,
                entry.number,
                entry.duration_secs as i64,
                entry.line_id.map(|v| v.to_string()),
                entry.line_label,
                entry.sip_server,
                entry.transport,
                entry.srtp_used,
                entry.codec,
                i64::from(entry.sip_status_code),
                entry.hangup_reason,
                f64::from(entry.jitter_ms),
                f64::from(entry.packet_loss_pct),
                f64::from(entry.rtt_ms),
                i64::from(entry.recorded),
                entry.note,
                entry.recording_path,
            ],
        )?;
    Ok(conn.last_insert_rowid() as u64)
}

fn delete_with_conn(conn: &Connection, id: u64) -> AppResult<()> {
    conn.execute("DELETE FROM calls WHERE id = ?1", params![id as i64])?;
    Ok(())
}

fn prune_with_conn(conn: &Connection, cutoff_epoch: i64) -> AppResult<usize> {
    let deleted = conn.execute(
        "DELETE FROM calls WHERE created_epoch < ?1",
        params![cutoff_epoch],
    )?;
    if deleted > 0
        && let Err(err) = conn.execute_batch("VACUUM;")
    {
        warn!(%err, "failed to VACUUM calls.db after prune");
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests;
