//! Embedded SQLite authoritative ledger (`statistics.db`) for `usage-engine`.
//!
//! Architecture:
//! - Vertical partitioning: hot typed columns live in `records` (~110 B/row) for
//!   zero-JSON-parse indexed queries, pagination, session aggregation, and streaming
//!   snapshot projection; verbatim JSON lives in cold `record_payloads` so every
//!   conflict merge, unknown future field, and backup export stays 100% lossless.
//! - Persistent `snapshot_cache` table caches the projected `UsageSnapshotV1` across
//!   cold-tray drops and restarts so reopen + snapshot takes <5 ms and <8 MiB RAM.
//! - Lossless one-time streaming migration from legacy `statistics.json` keeps peak
//!   RAM O(1) even on 60+ MB ledgers and moves the original JSON to `backups/`.
//! - Iron Law #6: transient I/O errors fail read-only (`LOCAL_STORAGE_INVALID`)
//!   without touching bytes; corrupt databases or JSON files are quarantined to
//!   `quarantine/` (failing read-only if quarantine itself fails).

use crate::extended_sources::csv_identity;
use crate::js_json::stringify;
use crate::normalize::{digest, parse_ts_ms, truthy};
use crate::statistics_io::{stream_statistics, StreamedStatistics, DEFAULT_CHUNK_SIZE};
use crate::store_io::{quarantine_file, Recovery};
use crate::time::{iso_from_ms, now_ms};
use crate::usage_math::{local_day, local_day_range_ms};
use crate::usage_snapshot::{keep_identity, select_usage_snapshot, CONFLICT};
use indexmap::IndexMap;
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub const DB_FILE: &str = "statistics.db";
pub const LEGACY_JSON_FILE: &str = "statistics.json";
const SCHEMA_VERSION: &str = "1";
const SCHEMA_VERSION_NUM: i64 = 1;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS records (
    id TEXT PRIMARY KEY,
    seq_order INTEGER NOT NULL,
    timestamp TEXT NOT NULL,
    ts_ms INTEGER,
    agent TEXT NOT NULL,
    entry TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    session_key TEXT,
    accounting_kind TEXT,
    shared_key TEXT,
    csv_identity TEXT,
    quality TEXT NOT NULL,
    measurement_quality TEXT,
    usage_conflict INTEGER NOT NULL DEFAULT 0,
    total_tokens REAL NOT NULL DEFAULT 0,
    input_uncached REAL,
    output REAL,
    cache_read REAL,
    cache_write REAL,
    reasoning REAL,
    duration_ms REAL,
    first_token_ms REAL,
    request_input_tokens REAL,
    cache_write_1h INTEGER,
    service_tier TEXT,
    is_duplicate INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS record_payloads (
    id TEXT PRIMARY KEY,
    raw_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS duplicate_ids (
    id TEXT PRIMARY KEY,
    owner_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    session_key TEXT PRIMARY KEY,
    agent TEXT NOT NULL,
    session_id TEXT,
    cwd TEXT,
    title TEXT,
    at TEXT,
    raw_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS statuses (
    agent TEXT PRIMARY KEY,
    raw_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS custom_sources (
    id TEXT PRIMARY KEY,
    raw_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshot_cache (
    cache_key TEXT PRIMARY KEY,
    sequence INTEGER NOT NULL,
    timezone TEXT NOT NULL,
    today TEXT NOT NULL,
    price_hash TEXT NOT NULL,
    snapshot_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_records_active_ts
    ON records(is_duplicate, timestamp DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_records_active_tsms
    ON records(is_duplicate, ts_ms DESC, seq_order DESC);
CREATE INDEX IF NOT EXISTS idx_records_active_agent_tsms
    ON records(is_duplicate, agent, ts_ms DESC);
CREATE INDEX IF NOT EXISTS idx_records_shared_key
    ON records(shared_key) WHERE shared_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_records_csv_identity
    ON records(csv_identity) WHERE csv_identity IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_records_session_span
    ON records(is_duplicate, session_key, seq_order, agent, timestamp) WHERE session_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_records_agent_kind
    ON records(agent, accounting_kind);
CREATE INDEX IF NOT EXISTS idx_records_provider_model
    ON records(is_duplicate, provider, model);
CREATE INDEX IF NOT EXISTS idx_records_active_tsms_facets
    ON records(is_duplicate, ts_ms, agent, provider, model);
CREATE INDEX IF NOT EXISTS idx_records_active_tsms_ts_id
    ON records(is_duplicate, ts_ms DESC, timestamp DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_sessions_at
    ON sessions(at DESC) WHERE at IS NOT NULL AND at != '';
CREATE INDEX IF NOT EXISTS idx_records_seq_order
    ON records(seq_order);
"#;

/// Compact typed record read directly from the hot `records` B-tree without JSON parsing.
#[derive(Clone, Debug)]
pub struct CompactRecord {
    pub id: String,
    pub seq_order: i64,
    pub timestamp: String,
    pub ts_ms: i64,
    pub agent: String,
    pub entry: String,
    pub provider: String,
    pub model: String,
    pub session_key: Option<String>,
    pub accounting_kind: Option<String>,
    pub quality: String,
    pub measurement_quality: Option<String>,
    pub usage_conflict: bool,
    pub total_tokens: f64,
    pub input_uncached: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub reasoning: Option<f64>,
    pub duration_ms: Option<f64>,
    pub first_token_ms: Option<f64>,
    pub request_input_tokens: Option<f64>,
    pub cache_write_1h: Option<i64>,
    pub service_tier: Option<String>,
}

const COMPACT_SELECT_COLS: &str = "r.id, r.seq_order, r.timestamp, r.ts_ms, r.agent, r.entry, r.provider, r.model, \
    r.session_key, r.accounting_kind, r.quality, r.measurement_quality, r.usage_conflict, \
    r.total_tokens, r.input_uncached, r.output, r.cache_read, r.cache_write, r.reasoning, \
    r.duration_ms, r.first_token_ms, r.request_input_tokens, r.cache_write_1h, r.service_tier";

impl CompactRecord {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            seq_order: row.get(1)?,
            timestamp: row.get(2)?,
            ts_ms: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
            agent: row.get(4)?,
            entry: row.get(5)?,
            provider: row.get(6)?,
            model: row.get(7)?,
            session_key: row.get(8)?,
            accounting_kind: row.get(9)?,
            quality: row.get(10)?,
            measurement_quality: row.get(11)?,
            usage_conflict: row.get::<_, i64>(12)? != 0,
            total_tokens: row.get(13)?,
            input_uncached: row.get(14)?,
            output: row.get(15)?,
            cache_read: row.get(16)?,
            cache_write: row.get(17)?,
            reasoning: row.get(18)?,
            duration_ms: row.get(19)?,
            first_token_ms: row.get(20)?,
            request_input_tokens: row.get(21)?,
            cache_write_1h: row.get(22)?,
            service_tier: row.get(23)?,
        })
    }
}

pub struct LedgerMeta {
    pub state: Value,
    pub next_seq_order: i64,
}

pub struct RequestLogQueryRow {
    pub record: CompactRecord,
    pub session_title: Option<String>,
    pub session_cwd: Option<String>,
}

pub struct RequestLogSqlResult {
    pub total: usize,
    pub providers: usize,
    pub models: usize,
    pub agent_counts: BTreeMap<String, usize>,
    pub rows: Vec<RequestLogQueryRow>,
}

pub struct SessionGroupSpan {
    pub session_key: String,
    pub agent: String,
    pub start: String,
    pub end: String,
}

pub struct LedgerDb {
    conn: Connection,
    path: PathBuf,
}

fn configure_wal_pragmas(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    let desired = crate::fs_safe::sqlite_journal_mode_for_path(path);
    let current_mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if !current_mode.eq_ignore_ascii_case(desired) {
        let pragma = if desired == "DELETE" {
            "PRAGMA journal_mode = DELETE"
        } else {
            "PRAGMA journal_mode = WAL"
        };
        let _ = conn.query_row(pragma, [], |r| r.get::<_, String>(0));
    }
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -32000;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 0;
         PRAGMA wal_autocheckpoint = 2000;
         PRAGMA journal_size_limit = 33554432;",
    )
}

fn configure_temp_build_pragmas(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = MEMORY;
         PRAGMA synchronous = OFF;
         PRAGMA cache_size = -8000;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 0;",
    )
}

fn finalize_temp_db_for_rename(conn: Connection) -> Result<(), String> {
    conn.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;")
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    conn.close().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
}

fn corrupt_err(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
        Some(message.into()),
    )
}

fn schema_newer_err() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISMATCH),
        Some("LEDGER_SCHEMA_NEWER".to_owned()),
    )
}

fn is_schema_newer_err(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, Some(msg))
            if e.code == ErrorCode::TypeMismatch && msg == "LEDGER_SCHEMA_NEWER"
    )
}

fn is_sqlite_corruption(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(e, msg) => {
            matches!(
                e.code,
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase | ErrorCode::SchemaChanged
            ) || (e.code == ErrorCode::Unknown
                && msg
                    .as_deref()
                    .is_some_and(|m| m.contains("no such table") || m.contains("no such column")))
        }
        rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::FromSqlConversionFailure(..) => {
            true
        }
        _ => false,
    }
}

fn sqlite_immutable_uri(path: &Path) -> Option<String> {
    let raw = path.to_str()?;
    // Fall back to ordinary read-only open for UNC / network-share paths.
    if raw.starts_with(r"\\?\UNC\") || raw.starts_with(r"\\?\unc\") || raw.starts_with("//") {
        return None;
    }
    let trimmed = if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/')
        {
            rest
        } else {
            return None;
        }
    } else if raw.starts_with(r"\\") {
        return None;
    } else {
        raw
    };
    let normalized = trimmed.replace('\\', "/");
    let b = normalized.as_bytes();
    let is_windows_abs =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/';
    let is_posix_abs = normalized.starts_with('/');
    if !is_windows_abs && !is_posix_abs && normalized.contains(':') {
        // Drive-relative paths like "C:rel/path" are ambiguous in URI syntax; fall back safely.
        return None;
    }
    let mut out = String::from("file:");
    if is_windows_abs {
        out.push_str("///");
    } else if is_posix_abs {
        out.push_str("//");
    }
    // Ordinary relative paths use bare `file:rel/path?immutable=1` per SQLite URI spec.
    for &byte in normalized.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b':' | b'~')
        {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out.push_str("?immutable=1");
    Some(out)
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn quarantine_sqlite_files(db_path: &Path) -> Recovery {
    let dir = db_path.parent().unwrap_or(Path::new("."));
    let rec = quarantine_file(db_path, "INVALID_JSON");
    let Some(db_quarantined_rel) = rec.quarantined.as_deref() else {
        return rec;
    };
    let mut moved_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar_path = PathBuf::from(sidecar);
        if sidecar_path.exists() {
            let side_rec = quarantine_file(&sidecar_path, "INVALID_JSON");
            if let Some(rel) = side_rec.quarantined {
                moved_sidecars.push((sidecar_path, dir.join(rel)));
            } else {
                for (orig, moved) in moved_sidecars.into_iter().rev() {
                    let _ = fs::rename(moved, orig);
                }
                let _ = fs::rename(dir.join(db_quarantined_rel), db_path);
                return Recovery {
                    file: rec.file,
                    quarantined: None,
                    code: "QUARANTINE_FAILED".to_owned(),
                };
            }
        }
    }
    rec
}

fn opt_str<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn opt_f64(val: &Value, key: &str) -> Option<f64> {
    val.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn opt_i64(val: &Value, key: &str) -> Option<i64> {
    val.get(key).and_then(Value::as_i64)
}

pub fn upsert_record_tx(
    tx: &Transaction<'_>,
    id: &str,
    seq_order: i64,
    record: &Value,
    is_duplicate: bool,
) -> Result<(), String> {
    let raw_json = stringify(record);
    upsert_record_tx_with_raw(tx, id, seq_order, record, &raw_json, is_duplicate)
}

pub fn upsert_record_tx_with_raw(
    tx: &Transaction<'_>,
    id: &str,
    seq_order: i64,
    record: &Value,
    raw_json: &str,
    is_duplicate: bool,
) -> Result<(), String> {
    let timestamp = record.get("timestamp").and_then(Value::as_str).unwrap_or("");
    let ts_ms: Option<i64> = parse_ts_ms(record.get("timestamp"));
    let agent = record.get("agent").and_then(Value::as_str).unwrap_or("");
    let entry = record.get("entry").and_then(Value::as_str).unwrap_or("");
    let provider = record.get("provider").and_then(Value::as_str).unwrap_or("");
    let model = record.get("model").and_then(Value::as_str).unwrap_or("");
    let session_key = opt_str(record, "sessionKey");
    let accounting_kind = opt_str(record, "accountingKind");
    let shared_key = opt_str(record, "sharedKey");
    let csv_identity = opt_str(record, "csvIdentity");
    let quality = record.get("quality").and_then(Value::as_str).unwrap_or("");
    let measurement_quality = opt_str(record, "measurementQuality");
    let usage_conflict = i64::from(record.get("usageConflict").map(truthy).unwrap_or(false));
    let total_tokens = opt_f64(record, "totalTokens").unwrap_or(0.0);
    let input_uncached = opt_f64(record, "inputUncached");
    let output = opt_f64(record, "output");
    let cache_read = opt_f64(record, "cacheRead");
    let cache_write = opt_f64(record, "cacheWrite");
    let reasoning = opt_f64(record, "reasoning");
    let duration_ms = opt_f64(record, "durationMs");
    let first_token_ms = opt_f64(record, "firstTokenMs");
    let request_input_tokens = opt_f64(record, "requestInputTokens");
    let cache_write_1h = opt_i64(record, "cacheWrite1h");
    let service_tier = opt_str(record, "serviceTier");

    let mut stmt = tx
        .prepare_cached(
            "INSERT INTO records (
                id, seq_order, timestamp, ts_ms, agent, entry, provider, model,
                session_key, accounting_kind, shared_key, csv_identity,
                quality, measurement_quality, usage_conflict,
                total_tokens, input_uncached, output, cache_read, cache_write, reasoning,
                duration_ms, first_token_ms, request_input_tokens, cache_write_1h, service_tier,
                is_duplicate
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12,
                ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21,
                ?22, ?23, ?24, ?25, ?26,
                ?27
             )
             ON CONFLICT(id) DO UPDATE SET
                timestamp = excluded.timestamp,
                ts_ms = excluded.ts_ms,
                agent = excluded.agent,
                entry = excluded.entry,
                provider = excluded.provider,
                model = excluded.model,
                session_key = excluded.session_key,
                accounting_kind = excluded.accounting_kind,
                shared_key = excluded.shared_key,
                csv_identity = excluded.csv_identity,
                quality = excluded.quality,
                measurement_quality = excluded.measurement_quality,
                usage_conflict = excluded.usage_conflict,
                total_tokens = excluded.total_tokens,
                input_uncached = excluded.input_uncached,
                output = excluded.output,
                cache_read = excluded.cache_read,
                cache_write = excluded.cache_write,
                reasoning = excluded.reasoning,
                duration_ms = excluded.duration_ms,
                first_token_ms = excluded.first_token_ms,
                request_input_tokens = excluded.request_input_tokens,
                cache_write_1h = excluded.cache_write_1h,
                service_tier = excluded.service_tier,
                is_duplicate = excluded.is_duplicate",
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    stmt.execute(params![
        id,
        seq_order,
        timestamp,
        ts_ms,
        agent,
        entry,
        provider,
        model,
        session_key,
        accounting_kind,
        shared_key,
        csv_identity,
        quality,
        measurement_quality,
        usage_conflict,
        total_tokens,
        input_uncached,
        output,
        cache_read,
        cache_write,
        reasoning,
        duration_ms,
        first_token_ms,
        request_input_tokens,
        cache_write_1h,
        service_tier,
        i64::from(is_duplicate),
    ])
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;

    let mut p_stmt = tx
        .prepare_cached(
            "INSERT INTO record_payloads(id, raw_json) VALUES(?1, ?2)
             ON CONFLICT(id) DO UPDATE SET raw_json = excluded.raw_json",
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    p_stmt
        .execute(params![id, raw_json])
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn delete_record_tx(tx: &Transaction<'_>, id: &str) -> Result<(), String> {
    tx.prepare_cached("DELETE FROM records WHERE id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    tx.prepare_cached("DELETE FROM record_payloads WHERE id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn set_duplicate_tx(tx: &Transaction<'_>, id: &str, owner: &Value) -> Result<(), String> {
    let owner_json = stringify(owner);
    let is_dup = i64::from(truthy(owner));
    tx.prepare_cached(
        "INSERT INTO duplicate_ids(id, owner_json) VALUES(?1, ?2)
         ON CONFLICT(id) DO UPDATE SET owner_json = excluded.owner_json",
    )
    .and_then(|mut s| s.execute(params![id, owner_json]))
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    tx.prepare_cached("UPDATE records SET is_duplicate = ?2 WHERE id = ?1")
        .and_then(|mut s| s.execute(params![id, is_dup]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn remove_duplicate_tx(tx: &Transaction<'_>, id: &str) -> Result<(), String> {
    tx.prepare_cached("DELETE FROM duplicate_ids WHERE id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    tx.prepare_cached("UPDATE records SET is_duplicate = 0 WHERE id = ?1")
        .and_then(|mut s| s.execute([id]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn upsert_session_tx(tx: &Transaction<'_>, key: &str, meta: &Value) -> Result<(), String> {
    let agent = meta.get("agent").and_then(Value::as_str).unwrap_or("");
    let session_id = opt_str(meta, "id");
    let cwd = opt_str(meta, "cwd");
    let title = opt_str(meta, "title");
    let at = opt_str(meta, "at");
    let raw_json = stringify(meta);
    tx.prepare_cached(
        "INSERT INTO sessions(session_key, agent, session_id, cwd, title, at, raw_json)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(session_key) DO UPDATE SET
            agent = excluded.agent,
            session_id = excluded.session_id,
            cwd = excluded.cwd,
            title = excluded.title,
            at = excluded.at,
            raw_json = excluded.raw_json",
    )
    .and_then(|mut s| s.execute(params![key, agent, session_id, cwd, title, at, raw_json]))
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn upsert_status_tx(tx: &Transaction<'_>, agent: &str, status: &Value) -> Result<(), String> {
    let raw_json = stringify(status);
    tx.prepare_cached(
        "INSERT INTO statuses(agent, raw_json) VALUES(?1, ?2)
         ON CONFLICT(agent) DO UPDATE SET raw_json = excluded.raw_json",
    )
    .and_then(|mut s| s.execute(params![agent, raw_json]))
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn upsert_custom_source_tx(tx: &Transaction<'_>, id: &str, source: &Value) -> Result<(), String> {
    let raw_json = stringify(source);
    tx.prepare_cached(
        "INSERT INTO custom_sources(id, raw_json) VALUES(?1, ?2)
         ON CONFLICT(id) DO UPDATE SET raw_json = excluded.raw_json",
    )
    .and_then(|mut s| s.execute(params![id, raw_json]))
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

pub fn set_meta_tx(tx: &Transaction<'_>, key: &str, value: &Value) -> Result<(), String> {
    let encoded = stringify(value);
    tx.prepare_cached(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .and_then(|mut s| s.execute(params![key, encoded]))
    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    Ok(())
}

fn write_meta_tables_tx(tx: &Transaction<'_>, state: &Value) -> Result<(), String> {
    set_meta_tx(tx, "schemaVersion", &json!(SCHEMA_VERSION))?;
    let mut extras = Map::new();
    if let Some(obj) = state.as_object() {
        for (k, v) in obj {
            match k.as_str() {
                "version" | "deviceId" | "salt" | "sequence" | "updatedAt" => {
                    set_meta_tx(tx, k, v)?;
                }
                "records" | "duplicateIds" | "sessions" | "statuses" | "customSources" => {}
                _ => {
                    extras.insert(k.clone(), v.clone());
                }
            }
        }
    }
    if !extras.is_empty() {
        set_meta_tx(tx, "extraRoot", &Value::Object(extras))?;
    }
    if let Some(statuses) = state.get("statuses").and_then(Value::as_object) {
        for (agent, status) in statuses {
            upsert_status_tx(tx, agent, status)?;
        }
    }
    if let Some(custom) = state.get("customSources").and_then(Value::as_object) {
        for (id, source) in custom {
            upsert_custom_source_tx(tx, id, source)?;
        }
    }
    if let Some(sessions) = state.get("sessions").and_then(Value::as_object) {
        for (key, meta) in sessions {
            upsert_session_tx(tx, key, meta)?;
        }
    }
    if let Some(dups) = state.get("duplicateIds").and_then(Value::as_object) {
        for (id, owner) in dups {
            set_duplicate_tx(tx, id, owner)?;
        }
    }
    Ok(())
}

fn read_meta_from_conn(conn: &Connection) -> Result<LedgerMeta, rusqlite::Error> {
    let mut meta_map: HashMap<String, Value> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT key, value FROM meta")?;
        let rows = stmt.query_map([], |row| {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            Ok((k, v))
        })?;
        for row in rows {
            let (k, raw) = row?;
            let parsed: Value = serde_json::from_str(&raw).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid meta json",
                    )),
                )
            })?;
            meta_map.insert(k, parsed);
        }
    }

    let schema_raw = meta_map.get("schemaVersion").and_then(Value::as_str);
    let schema_num = schema_raw
        .and_then(|raw_ver| raw_ver.parse::<i64>().ok())
        .or_else(|| meta_map.get("schemaVersion").and_then(Value::as_i64));
    if schema_num.is_some_and(|ver| ver > SCHEMA_VERSION_NUM)
        || meta_map
            .get("version")
            .and_then(Value::as_i64)
            .is_some_and(|ver| ver > SCHEMA_VERSION_NUM)
    {
        return Err(schema_newer_err());
    }
    let schema_ok = schema_raw == Some(SCHEMA_VERSION);
    let version_ok = meta_map.get("version").and_then(Value::as_i64) == Some(1);
    let device_ok = meta_map
        .get("deviceId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let salt_ok = meta_map.get("salt").is_some_and(Value::is_string);
    let seq_ok = meta_map
        .get("sequence")
        .and_then(Value::as_i64)
        .is_some_and(|s| s.abs() <= 9_007_199_254_740_991);
    if !schema_ok || !version_ok || !device_ok || !salt_ok || !seq_ok {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid ledger metadata",
            )),
        ));
    }

    let mut statuses = Map::new();
    {
        let mut stmt = conn.prepare("SELECT agent, raw_json FROM statuses")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        for row in rows {
            let (agent, raw) = row?;
            let val: Value = serde_json::from_str(&raw).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid status json",
                    )),
                )
            })?;
            statuses.insert(agent, val);
        }
    }

    let mut custom_sources = Map::new();
    {
        let mut stmt = conn.prepare("SELECT id, raw_json FROM custom_sources")?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, raw) = row?;
            let val: Value = serde_json::from_str(&raw).map_err(|_| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "invalid custom source json",
                    )),
                )
            })?;
            custom_sources.insert(id, val);
        }
    }

    let max_seq_order: i64 = conn
        .query_row("SELECT COALESCE(MAX(seq_order), -1) FROM records", [], |r| r.get(0))?;

    let mut state = Map::new();
    state.insert("version".into(), meta_map.remove("version").unwrap_or(json!(1)));
    state.insert("deviceId".into(), meta_map.remove("deviceId").unwrap_or(Value::Null));
    state.insert("salt".into(), meta_map.remove("salt").unwrap_or(Value::Null));
    state.insert("sequence".into(), meta_map.remove("sequence").unwrap_or(json!(0)));
    state.insert("updatedAt".into(), meta_map.remove("updatedAt").unwrap_or(Value::Null));
    state.insert("records".into(), json!({}));
    state.insert("duplicateIds".into(), json!({}));
    state.insert("sessions".into(), json!({}));
    state.insert("statuses".into(), Value::Object(statuses));
    if !custom_sources.is_empty() {
        let cs_val = Value::Object(custom_sources);
        if !crate::jsonl_adapter::valid_saved(Some(&cs_val)) {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid customSources shape",
                )),
            ));
        }
        state.insert("customSources".into(), cs_val);
    }
    if let Some(Value::Object(extras)) = meta_map.remove("extraRoot") {
        for (k, v) in extras {
            state.entry(k).or_insert(v);
        }
    }

    Ok(LedgerMeta {
        state: Value::Object(state),
        next_seq_order: max_seq_order + 1,
    })
}

/// Runs startup reconciliation (sharedKey dedupe, workbuddy/codex session-aggregate
/// superseding, codex TUR superseding, and Cursor CSV identity backfill) inside an
/// open migration transaction with bounded RAM.
fn reconcile_migrated_db(
    tx: &Transaction<'_>,
    meta_root: &mut Map<String, Value>,
    labels: &Value,
    before_change: &mut dyn FnMut() -> Result<(), String>,
) -> Result<bool, String> {
    let mut changed = false;
    let mut ensure_backup = |changed: &mut bool| -> Result<(), String> {
        if !*changed {
            before_change()?;
            *changed = true;
        }
        Ok(())
    };

    // 1. Reconcile sharedKey records in seq_order ASC (matches ledger_view::reconcile).
    let shared_rows: Vec<(String, String)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id, shared_key FROM records
                 WHERE shared_key IS NOT NULL
                 ORDER BY seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?);
        }
        out
    };
    let mut shared_owner: HashMap<String, String> = HashMap::new();
    for (id, shared_key) in shared_rows {
        if let Some(owner_id) = shared_owner.get(&shared_key).cloned() {
            let owner_raw: Option<String> = tx
                .prepare_cached("SELECT raw_json FROM record_payloads WHERE id = ?1")
                .and_then(|mut s| s.query_row([&owner_id], |r| r.get(0)).optional())
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let rec_raw: Option<String> = tx
                .prepare_cached("SELECT raw_json FROM record_payloads WHERE id = ?1")
                .and_then(|mut s| s.query_row([&id], |r| r.get(0)).optional())
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let (Some(owner_raw), Some(rec_raw)) = (owner_raw, rec_raw) else {
                continue;
            };
            let owner: Value = serde_json::from_str(&owner_raw).unwrap_or(Value::Null);
            let record: Value = serde_json::from_str(&rec_raw).unwrap_or(Value::Null);
            let choice = select_usage_snapshot(Some(&owner), &record);
            let existing_dup: Option<String> = tx
                .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                .and_then(|mut s| s.query_row([&id], |r| r.get(0)).optional())
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let duplicate_matches = existing_dup
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .as_deref()
                == Some(owner_id.as_str());
            if !duplicate_matches || stringify(&choice.record) != stringify(&owner) {
                ensure_backup(&mut changed)?;
                set_duplicate_tx(tx, &id, &json!(owner_id))?;
                let updated_owner = keep_identity(&owner, &choice.record);
                let owner_seq: i64 = tx
                    .prepare_cached("SELECT seq_order FROM records WHERE id = ?1")
                    .and_then(|mut s| s.query_row([&owner_id], |r| r.get(0)))
                    .unwrap_or(0);
                let owner_is_dup: bool = tx
                    .prepare_cached("SELECT is_duplicate FROM records WHERE id = ?1")
                    .and_then(|mut s| s.query_row([&owner_id], |r| r.get::<_, i64>(0)))
                    .map(|v| v != 0)
                    .unwrap_or(false);
                upsert_record_tx(tx, &owner_id, owner_seq, &updated_owner, owner_is_dup)?;
            }
            if choice.issue == Some(CONFLICT) {
                let statuses = meta_root
                    .entry("statuses")
                    .or_insert_with(|| json!({}));
                for agent in [
                    owner.get("agent").and_then(Value::as_str).unwrap_or(""),
                    record.get("agent").and_then(Value::as_str).unwrap_or(""),
                ] {
                    let status = statuses.get(agent).cloned().unwrap_or_else(|| {
                        json!({"agent": agent, "label": labels.get(agent).cloned().unwrap_or(Value::Null), "lastSuccess": null})
                    });
                    let mut next = status;
                    if next.get("status").and_then(Value::as_str) != Some("not-detected") {
                        next["status"] = json!("partial");
                    }
                    let mut errors: Vec<Value> = next
                        .get("errors")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if !errors.iter().any(|e| e.as_str() == Some(CONFLICT)) {
                        errors.push(json!(CONFLICT));
                    }
                    next["errors"] = Value::Array(errors);
                    upsert_status_tx(tx, agent, &next)?;
                    statuses[agent] = next;
                }
            }
        } else {
            let existing_dup: Option<String> = tx
                .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                .and_then(|mut s| s.query_row([&id], |r| r.get(0)).optional())
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            if let Some(dup_owner) = existing_dup
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
            {
                let dup_sk: Option<String> = tx
                    .prepare_cached("SELECT shared_key FROM records WHERE id = ?1")
                    .and_then(|mut s| s.query_row([&dup_owner], |r| r.get::<_, Option<String>>(0)).optional())
                    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
                    .flatten();
                if dup_sk.as_deref() == Some(shared_key.as_str()) {
                    ensure_backup(&mut changed)?;
                    remove_duplicate_tx(tx, &id)?;
                }
            }
            shared_owner.insert(shared_key, id);
        }
    }

    // 2. Remove workbuddy/codex session-aggregate rows when detailed records exist for the same session.
    let stale_aggs: Vec<String> = {
        let mut stmt = tx
            .prepare(
                "SELECT a.id FROM records a
                 WHERE a.is_duplicate = 0
                   AND a.agent IN ('workbuddy', 'codex')
                   AND a.accounting_kind = 'session-aggregate'
                   AND a.session_key IS NOT NULL
                   AND EXISTS (
                       SELECT 1 FROM records d
                       WHERE d.is_duplicate = 0
                         AND d.agent = a.agent
                         AND d.session_key = a.session_key
                         AND COALESCE(d.accounting_kind, '') != 'session-aggregate'
                   )",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
    };
    for id in stale_aggs {
        ensure_backup(&mut changed)?;
        delete_record_tx(tx, &id)?;
    }

    // 3. Remove codex non-TUR records superseded by token-usage-record rows in the same session.
    let superseded_tur: Vec<String> = {
        let mut stmt = tx
            .prepare(
                "SELECT r.id FROM records r
                 JOIN (
                     SELECT session_key, MIN(ts_ms) AS min_ts
                     FROM records
                     WHERE is_duplicate = 0
                       AND agent = 'codex'
                       AND accounting_kind = 'token-usage-record'
                       AND session_key IS NOT NULL
                       AND session_key != ''
                       AND ts_ms IS NOT NULL
                     GROUP BY session_key
                 ) t ON t.session_key = r.session_key
                 WHERE r.is_duplicate = 0
                   AND r.agent = 'codex'
                   AND COALESCE(r.accounting_kind, '') != 'token-usage-record'
                   AND r.ts_ms IS NOT NULL
                   AND r.ts_ms >= t.min_ts - 10000",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
    };
    if !superseded_tur.is_empty() {
        ensure_backup(&mut changed)?;
        let removed_set: HashSet<String> = superseded_tur.iter().cloned().collect();
        for id in &superseded_tur {
            delete_record_tx(tx, id)?;
            remove_duplicate_tx(tx, id)?;
        }
        // Clean duplicate_ids pointing to any removed owner.
        let orphan_dups: Vec<(String, String)> = {
            let mut stmt = tx
                .prepare("SELECT id, owner_json FROM duplicate_ids")
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
        };
        for (dup_id, owner_json) in orphan_dups {
            let owner_str = serde_json::from_str::<Value>(&owner_json)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned));
            if owner_str.is_some_and(|o| removed_set.contains(&o)) {
                remove_duplicate_tx(tx, &dup_id)?;
            }
        }
    }

    // 4. Backfill missing csvIdentity for cursor export records (matches Store::new lines 248-264).
    let cursor_exports: Vec<(String, i64, bool, String)> = {
        let mut stmt = tx
            .prepare(
                "SELECT r.id, r.seq_order, r.is_duplicate, p.raw_json
                 FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.agent = 'cursor' AND r.entry = 'export' AND r.csv_identity IS NULL
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
    };
    if !cursor_exports.is_empty() {
        let salt = meta_root
            .get("salt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut counts: HashMap<String, i64> = HashMap::new();
        for (id, seq_order, is_dup, raw_json) in cursor_exports {
            let mut rec: Value = serde_json::from_str(&raw_json).unwrap_or(Value::Null);
            if rec.get("csvIdentity").is_none() {
                ensure_backup(&mut changed)?;
                let sig = csv_identity(&rec);
                let occ = counts.get(&sig).copied().unwrap_or(0);
                counts.insert(sig.clone(), occ + 1);
                rec["csvIdentity"] = json!(digest(&salt, &format!("cursor-export/2:{sig}:{occ}")));
                upsert_record_tx(tx, &id, seq_order, &rec, is_dup)?;
            }
        }
    }

    Ok(changed)
}

fn valid_root_meta(meta: &Map<String, Value>, records_was_object: bool) -> bool {
    meta.get("version").and_then(Value::as_i64) == Some(1)
        && meta.get("deviceId").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
        && meta.get("salt").is_some_and(Value::is_string)
        && meta
            .get("sequence")
            .and_then(Value::as_i64)
            .is_some_and(|s| s.abs() <= 9_007_199_254_740_991)
        && records_was_object
        && meta.get("statuses").is_some_and(Value::is_object)
        && crate::jsonl_adapter::valid_saved(meta.get("customSources"))
}

fn archive_legacy_json(dir: &Path, json_path: &Path, sequence: i64) {
    if !json_path.exists() {
        return;
    }
    let backups = dir.join("backups");
    if fs::create_dir_all(&backups).is_err() {
        return;
    }
    let mut target = backups.join(format!("statistics-migrated-v1-{sequence}.json"));
    if target.exists() {
        let suffix: String = rand::random::<[u8; 4]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        target = backups.join(format!("statistics-migrated-v1-{sequence}-{suffix}.json"));
    }
    let _ = fs::rename(json_path, target);
}

impl LedgerDb {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Attempts to open an existing `statistics.db`.
    /// - Returns `Ok(None)` if `statistics.db` does not exist, OR if it was corrupt and
    ///   successfully quarantined (caller will then migrate legacy JSON or create fresh DB).
    /// - Returns `Err("LOCAL_STORAGE_INVALID")` on transient I/O errors or failed quarantine
    ///   without modifying any on-disk bytes.
    pub fn open_existing(
        dir: &Path,
        recovered: &mut Vec<Recovery>,
    ) -> Result<Option<(Self, LedgerMeta)>, String> {
        let db_path = dir.join(DB_FILE);
        let db_len = match fs::symlink_metadata(&db_path) {
            Ok(meta) => {
                if !meta.is_file() || is_reparse_or_symlink(&meta) {
                    return Err("LOCAL_STORAGE_INVALID".to_owned());
                }
                meta.len()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("LOCAL_STORAGE_INVALID".to_owned()),
        };

        let quarantine_or_fail =
            |recovered: &mut Vec<Recovery>| -> Result<Option<(Self, LedgerMeta)>, String> {
                let rec = quarantine_sqlite_files(&db_path);
                let quarantined = rec.quarantined.is_some();
                recovered.push(rec);
                if !quarantined {
                    return Err("LOCAL_STORAGE_INVALID".to_owned());
                }
                Ok(None)
            };

        if db_len < 100 {
            return quarantine_or_fail(recovered);
        }
        let mut header = [0u8; 100];
        match fs::File::open(&db_path).and_then(|mut f| f.read_exact(&mut header)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return quarantine_or_fail(recovered);
            }
            Err(_) => return Err("LOCAL_STORAGE_INVALID".to_owned()),
        }
        if &header[..16] != b"SQLite format 3\0" {
            return quarantine_or_fail(recovered);
        }
        // Validate the main DB file's own header page count against physical `db_len`.
        // Unlike `PRAGMA page_count`, header bytes [28..32] count only main-file pages and
        // never include uncheckpointed `-wal` growth, so healthy WAL databases with active
        // `-wal` frames are never falsely flagged as truncated.
        let page_size_raw = u16::from_be_bytes([header[16], header[17]]) as u64;
        let hdr_page_size = if page_size_raw == 1 {
            65_536
        } else {
            page_size_raw
        };
        let change_cnt = u32::from_be_bytes([header[24], header[25], header[26], header[27]]);
        let ver_for = u32::from_be_bytes([header[92], header[93], header[94], header[95]]);
        let hdr_pages = u32::from_be_bytes([header[28], header[29], header[30], header[31]]) as u64;
        if hdr_page_size >= 512 && change_cnt == ver_for && hdr_pages > 0 {
            let main_expected = hdr_pages.saturating_mul(hdr_page_size);
            if main_expected > db_len {
                return quarantine_or_fail(recovered);
            }
        }

        let header_is_wal = header[18] == 2 && header[19] == 2;
        let mut wal_os = db_path.as_os_str().to_os_string();
        wal_os.push("-wal");
        let wal_has_data = fs::metadata(PathBuf::from(wal_os))
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false);

        let verify_res = (|| -> Result<LedgerMeta, rusqlite::Error> {
            // When no active `-wal` frames exist, open with `immutable=1` so SQLite never
            // spawns empty `-wal`/`-shm` sidecars while inspecting a potentially corrupt DB.
            let verify_conn = if !wal_has_data {
                if let Some(uri) = sqlite_immutable_uri(&db_path) {
                    Connection::open_with_flags(
                        uri,
                        OpenFlags::SQLITE_OPEN_READ_ONLY
                            | OpenFlags::SQLITE_OPEN_URI
                            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    )?
                } else {
                    Connection::open_with_flags(
                        &db_path,
                        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    )?
                }
            } else {
                let ro_flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                match Connection::open_with_flags(&db_path, ro_flags) {
                    Ok(c) => c,
                    Err(rusqlite::Error::SqliteFailure(e, _))
                        if header_is_wal
                            && matches!(e.code, ErrorCode::CannotOpen | ErrorCode::ReadOnly) =>
                    {
                        Connection::open_with_flags(
                            &db_path,
                            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                        )?
                    }
                    Err(err) => return Err(err),
                }
            };
            verify_conn.execute_batch("PRAGMA busy_timeout = 5000;")?;

            const REQUIRED_TABLES: [&str; 8] = [
                "meta",
                "records",
                "record_payloads",
                "duplicate_ids",
                "sessions",
                "statuses",
                "custom_sources",
                "snapshot_cache",
            ];
            let mut present: HashSet<String> = HashSet::new();
            {
                let mut stmt = verify_conn
                    .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                for row in rows {
                    present.insert(row?);
                }
            }
            // Check schemaVersion BEFORE probing v1-specific tables/columns so a newer schema
            // (which may have renamed or replaced v1 tables) is refused read-only without quarantine.
            let verified_meta = if present.contains("meta") {
                Some(read_meta_from_conn(&verify_conn)?)
            } else {
                None
            };
            if !REQUIRED_TABLES.iter().all(|t| present.contains(*t)) {
                return Err(corrupt_err("missing required ledger table"));
            }

            if db_len <= 1024 * 1024 {
                let check: String =
                    verify_conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
                if check != "ok" {
                    return Err(corrupt_err(check));
                }
            } else {
                if !wal_has_data {
                    let page_count: i64 =
                        verify_conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
                    let page_size: i64 =
                        verify_conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
                    let expected_bytes = page_count.checked_mul(page_size).unwrap_or(0);
                    if expected_bytes <= 0 || (expected_bytes as u64) > db_len {
                        return Err(corrupt_err("truncated database file"));
                    }
                }
                let _: Option<String> = verify_conn
                    .query_row(
                        "SELECT id FROM records ORDER BY id ASC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                let _: Option<String> = verify_conn
                    .query_row(
                        "SELECT id FROM records ORDER BY id DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                let _: Option<i64> = verify_conn
                    .query_row(
                        "SELECT seq_order FROM records ORDER BY seq_order DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                let _: Option<String> = verify_conn
                    .query_row(
                        "SELECT id FROM record_payloads ORDER BY id ASC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                let _: Option<String> = verify_conn
                    .query_row(
                        "SELECT id FROM record_payloads ORDER BY id DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
            }
            match verified_meta {
                Some(meta) => Ok(meta),
                None => read_meta_from_conn(&verify_conn),
            }
        })();

        let meta = match verify_res {
            Ok(meta) => meta,
            Err(err) if is_schema_newer_err(&err) => {
                return Err("LEDGER_SCHEMA_NEWER".to_owned());
            }
            Err(err) if is_sqlite_corruption(&err) => {
                return quarantine_or_fail(recovered);
            }
            Err(_) => return Err("LOCAL_STORAGE_INVALID".to_owned()),
        };

        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .and_then(|c| {
            configure_wal_pragmas(&c, &db_path)?;
            let _ = c.execute_batch(
                "CREATE INDEX IF NOT EXISTS idx_records_active_tsms_facets
                    ON records(is_duplicate, ts_ms, agent, provider, model);
                 CREATE INDEX IF NOT EXISTS idx_records_active_tsms_ts_id
                    ON records(is_duplicate, ts_ms DESC, timestamp DESC, id DESC);
                 CREATE INDEX IF NOT EXISTS idx_sessions_at
                    ON sessions(at DESC) WHERE at IS NOT NULL AND at != '';",
            );
            Ok(c)
        })
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;

        let migrated: bool = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'migratedFromJson'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .is_some_and(|v| v == "true");
        let json_path = dir.join(LEGACY_JSON_FILE);
        if migrated && json_path.exists() {
            let seq = meta.state["sequence"].as_i64().unwrap_or(0);
            archive_legacy_json(dir, &json_path, seq);
        }
        Ok(Some((Self { conn, path: db_path }, meta)))
    }

    /// Streams a legacy `statistics.json` directly into a temporary SQLite DB, runs
    /// startup reconciliation, atomically renames it to `statistics.db`, and moves
    /// `statistics.json` into `backups/` as a lossless safety copy.
    ///
    /// Returns `Ok(None)` if `statistics.json` does not exist or was corrupt and quarantined.
    pub fn migrate_from_json(
        dir: &Path,
        recovered: &mut Vec<Recovery>,
    ) -> Result<Option<(Self, LedgerMeta)>, String> {
        let json_path = dir.join(LEGACY_JSON_FILE);
        match fs::symlink_metadata(&json_path) {
            Ok(meta) => {
                if !meta.is_file() || is_reparse_or_symlink(&meta) {
                    return Err("LOCAL_STORAGE_INVALID".to_owned());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("LOCAL_STORAGE_INVALID".to_owned()),
        }

        fs::create_dir_all(dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let suffix: String = rand::random::<[u8; 6]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let tmp_db = dir.join(format!("{DB_FILE}.tmp-{suffix}"));

        let build_result = (|| -> Result<i64, String> {
            let mut conn = Connection::open(&tmp_db).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            configure_temp_build_pragmas(&conn).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            conn.execute_batch(SCHEMA_SQL)
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let tx = conn.transaction().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;

            let mut seq_order: i64 = 0;
            let streamed = stream_statistics(&json_path, DEFAULT_CHUNK_SIZE, |id, record| {
                let order = seq_order;
                seq_order += 1;
                upsert_record_tx(&tx, &id, order, &record, false)
            });

            let mut meta_root = match streamed {
                Ok(StreamedStatistics::Object {
                    meta,
                    records_was_object,
                }) => {
                    if !valid_root_meta(&meta, records_was_object) {
                        return Err("INVALID_LEDGER_SHAPE".to_owned());
                    }
                    meta
                }
                Ok(StreamedStatistics::NonObject(_)) => {
                    return Err("INVALID_LEDGER_SHAPE".to_owned());
                }
                Err(code) if code == "ENOENT" => return Err("ENOENT".to_owned()),
                Err(code) if code == "INVALID_SAVED_JSON" => {
                    return Err("INVALID_SAVED_JSON".to_owned());
                }
                Err(_) => return Err("IO_FAILURE".to_owned()),
            };

            if meta_root
                .get("duplicateIds")
                .map(Value::is_null)
                .unwrap_or(true)
            {
                meta_root.insert("duplicateIds".into(), json!({}));
            }
            if meta_root
                .get("sessions")
                .map(Value::is_null)
                .unwrap_or(true)
            {
                meta_root.insert("sessions".into(), json!({}));
            }

            let root_val = Value::Object(meta_root.clone());
            write_meta_tables_tx(&tx, &root_val)?;

            let seq = meta_root
                .get("sequence")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let mut backup_copied = false;
            let mut backup_fn = || -> Result<(), String> {
                if !backup_copied {
                    let backups = dir.join("backups");
                    let _ = fs::create_dir_all(&backups);
                    let target = backups.join(format!("statistics-before-dedupe-{seq}.json"));
                    let _ = fs::copy(&json_path, target);
                    backup_copied = true;
                }
                Ok(())
            };
            let _ = reconcile_migrated_db(&tx, &mut meta_root, &crate::policy::labels(), &mut backup_fn)?;
            set_meta_tx(&tx, "migratedFromJson", &json!(true))?;
            tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            finalize_temp_db_for_rename(conn)?;
            Ok(seq)
        })();

        match build_result {
            Ok(seq) => {
                let db_path = dir.join(DB_FILE);
                if fs::rename(&tmp_db, &db_path).is_err() {
                    let _ = fs::remove_file(&tmp_db);
                    return Err("LOCAL_STORAGE_INVALID".to_owned());
                }
                archive_legacy_json(dir, &json_path, seq);
                let conn = Connection::open(&db_path).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                configure_wal_pragmas(&conn, &db_path).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                let meta = read_meta_from_conn(&conn).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                Ok(Some((Self { conn, path: db_path }, meta)))
            }
            Err(code) => {
                let _ = fs::remove_file(&tmp_db);
                if code == "ENOENT" {
                    return Ok(None);
                }
                if code == "INVALID_SAVED_JSON" || code == "INVALID_LEDGER_SHAPE" {
                    let rec_code = if code == "INVALID_SAVED_JSON" {
                        "INVALID_JSON"
                    } else {
                        "LOCAL_STORAGE_INVALID"
                    };
                    let rec = quarantine_file(&json_path, rec_code);
                    let quarantined = rec.quarantined.is_some();
                    recovered.push(rec);
                    if !quarantined {
                        return Err("LOCAL_STORAGE_INVALID".to_owned());
                    }
                    return Ok(None);
                }
                Err("LOCAL_STORAGE_INVALID".to_owned())
            }
        }
    }

    /// Creates a brand-new `statistics.db` atomically from an initial state object.
    pub fn create_fresh(dir: &Path, initial_state: &Value) -> Result<(Self, LedgerMeta), String> {
        fs::create_dir_all(dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let suffix: String = rand::random::<[u8; 6]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let tmp_db = dir.join(format!("{DB_FILE}.tmp-{suffix}"));

        let build = (|| -> Result<(), String> {
            let mut conn = Connection::open(&tmp_db).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            configure_temp_build_pragmas(&conn).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            conn.execute_batch(SCHEMA_SQL)
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let tx = conn.transaction().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            if let Some(records) = initial_state.get("records").and_then(Value::as_object) {
                for (seq_order, (id, record)) in records.iter().enumerate() {
                    upsert_record_tx(&tx, id, seq_order as i64, record, false)?;
                }
            }
            write_meta_tables_tx(&tx, initial_state)?;
            tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            finalize_temp_db_for_rename(conn)
        })();
        if let Err(err) = build {
            let _ = fs::remove_file(&tmp_db);
            return Err(err);
        }

        let db_path = dir.join(DB_FILE);
        if fs::rename(&tmp_db, &db_path).is_err() {
            let _ = fs::remove_file(&tmp_db);
            return Err("LOCAL_STORAGE_INVALID".to_owned());
        }
        let conn = Connection::open(&db_path).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        configure_wal_pragmas(&conn, &db_path).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let meta = read_meta_from_conn(&conn).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok((Self { conn, path: db_path }, meta))
    }

    pub fn reload_meta(&self) -> Result<LedgerMeta, String> {
        read_meta_from_conn(&self.conn).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    // -------------------------------------------------------------------------
    // Snapshot Cache (persisted across restarts & cold-tray drops)
    // -------------------------------------------------------------------------

    const MAX_CACHED_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

    pub fn get_cached_snapshot(
        &self,
        sequence: i64,
        timezone: &str,
        today: &str,
        price_hash: &str,
    ) -> Option<Value> {
        let key = format!("{sequence}\0{timezone}\0{today}\0{price_hash}");
        let raw_val: rusqlite::types::Value = self
            .conn
            .prepare_cached("SELECT snapshot_json FROM snapshot_cache WHERE cache_key = ?1")
            .ok()?
            .query_row([&key], |r| r.get(0))
            .optional()
            .ok()??;
        match raw_val {
            rusqlite::types::Value::Blob(bytes) => {
                let decoded =
                    crate::zstd_frame::decompress_bounded(&bytes, Self::MAX_CACHED_SNAPSHOT_BYTES)
                        .ok()?;
                serde_json::from_slice(&decoded).ok()
            }
            rusqlite::types::Value::Text(text) => {
                if text.len() > Self::MAX_CACHED_SNAPSHOT_BYTES {
                    return None;
                }
                serde_json::from_str(&text).ok()
            }
            _ => None,
        }
    }

    pub fn put_cached_snapshot(
        &self,
        sequence: i64,
        timezone: &str,
        today: &str,
        price_hash: &str,
        snapshot: &Value,
    ) {
        self.put_cached_snapshot_with_limit(
            sequence,
            timezone,
            today,
            price_hash,
            snapshot,
            Self::MAX_CACHED_SNAPSHOT_BYTES,
        );
    }

    fn put_cached_snapshot_with_limit(
        &self,
        sequence: i64,
        timezone: &str,
        today: &str,
        price_hash: &str,
        snapshot: &Value,
        max_bytes: usize,
    ) {
        let key = format!("{sequence}\0{timezone}\0{today}\0{price_hash}");
        let Ok(encoded) = serde_json::to_vec(snapshot) else {
            return;
        };
        if encoded.len() > max_bytes {
            if self.conn.execute_batch("BEGIN IMMEDIATE;").is_ok() {
                if self.conn.execute("DELETE FROM snapshot_cache", []).is_ok() {
                    let _ = self.conn.execute_batch("COMMIT;");
                } else {
                    let _ = self.conn.execute_batch("ROLLBACK;");
                }
            }
            return;
        }
        let compressed = zstd::bulk::compress(&encoded, 1).ok();
        if self.conn.execute_batch("BEGIN IMMEDIATE;").is_err() {
            return;
        }
        let write_ok = self.conn.execute("DELETE FROM snapshot_cache", []).is_ok()
            && if let Some(blob) = compressed {
                self.conn
                    .execute(
                        "INSERT INTO snapshot_cache(cache_key, sequence, timezone, today, price_hash, snapshot_json)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                        params![key, sequence, timezone, today, price_hash, blob],
                    )
                    .is_ok()
            } else if let Ok(text) = String::from_utf8(encoded) {
                self.conn
                    .execute(
                        "INSERT INTO snapshot_cache(cache_key, sequence, timezone, today, price_hash, snapshot_json)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                        params![key, sequence, timezone, today, price_hash, text],
                    )
                    .is_ok()
            } else {
                false
            };
        let _ = self
            .conn
            .execute_batch(if write_ok { "COMMIT;" } else { "ROLLBACK;" });
    }

    pub fn has_any_shared_key(&self) -> bool {
        self.conn
            .prepare_cached("SELECT 1 FROM records WHERE shared_key IS NOT NULL LIMIT 1")
            .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn clear_snapshot_cache(&self) {
        let _ = self.conn.execute("DELETE FROM snapshot_cache", []);
    }

    // -------------------------------------------------------------------------
    // Fast Indexed Queries
    // -------------------------------------------------------------------------

    pub fn distinct_pricing_tuples(
        &self,
    ) -> Result<Vec<(String, String, String, bool, bool)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT agent, provider, model,
                        CASE WHEN COALESCE(cache_read, 0) > 0 THEN 1 ELSE 0 END AS has_cr,
                        CASE WHEN COALESCE(cache_write, 0) > 0 THEN 1 ELSE 0 END AS has_cw
                 FROM records
                 WHERE is_duplicate = 0
                 GROUP BY agent, provider, model, has_cr, has_cw
                 ORDER BY MAX(seq_order) ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, i64>(4)? != 0,
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    pub fn active_session_latest_timestamps(&self) -> Result<Vec<(String, String, String)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "WITH spans AS (
                     SELECT session_key,
                            MIN(seq_order) AS min_seq,
                            MAX(timestamp) AS max_ts
                     FROM records
                     WHERE is_duplicate = 0 AND session_key IS NOT NULL AND session_key != ''
                     GROUP BY session_key
                 )
                 SELECT s.session_key, r.agent, s.max_ts
                 FROM spans s
                 JOIN records r ON r.seq_order = s.min_seq AND r.is_duplicate = 0 AND r.session_key = s.session_key
                 ORDER BY s.min_seq ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    pub fn active_record_count(&self) -> usize {
        self.conn
            .prepare_cached("SELECT COUNT(*) FROM records WHERE is_duplicate = 0")
            .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    pub fn session_count(&self) -> usize {
        self.conn
            .prepare_cached("SELECT COUNT(*) FROM sessions")
            .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    pub fn distinct_session_count(&self) -> usize {
        self.conn
            .prepare_cached(
                "SELECT COUNT(*) FROM (
                     SELECT session_key FROM sessions
                     UNION
                     SELECT session_key FROM records
                     WHERE is_duplicate = 0 AND session_key IS NOT NULL AND session_key != ''
                 )",
            )
            .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
            .map(|n| n.max(0) as usize)
            .unwrap_or(0)
    }

    pub fn get_session(&self, key: &str) -> Option<Value> {
        let raw: String = self
            .conn
            .prepare_cached("SELECT raw_json FROM sessions WHERE session_key = ?1")
            .ok()?
            .query_row([key], |r| r.get(0))
            .optional()
            .ok()??;
        serde_json::from_str(&raw).ok()
    }

    pub fn has_session(&self, key: &str) -> bool {
        self.conn
            .prepare_cached("SELECT 1 FROM sessions WHERE session_key = ?1 LIMIT 1")
            .and_then(|mut s| s.query_row([key], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn all_sessions(&self) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT session_key, raw_json FROM sessions")
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for row in rows {
            let (key, raw) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.insert(key, val);
        }
        Ok(out)
    }

    /// Lightweight `(agent, cwd)` map directly from indexed columns without JSON parsing `raw_json`.
    pub fn session_cwd_map(&self) -> Result<HashMap<String, (String, Option<String>)>, String> {
        let mut out = HashMap::new();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT session_key, agent, cwd FROM sessions")
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for row in rows {
            let (key, agent, cwd) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.insert(key, (agent, cwd));
        }
        Ok(out)
    }

    /// Fetch only the requested session keys (plus their `parentKey` ancestors up to depth 8)
    /// so `recent` and `mini` session lists never deserialize the entire `sessions` table.
    pub fn get_sessions_by_keys(&self, keys: &[String]) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        if keys.is_empty() {
            return Ok(out);
        }
        let mut stmt = self
            .conn
            .prepare_cached("SELECT raw_json FROM sessions WHERE session_key = ?1")
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let mut pending: Vec<String> = keys.to_vec();
        let mut seen: HashSet<String> = HashSet::with_capacity(keys.len() * 2);
        for _depth in 0..9 {
            if pending.is_empty() {
                break;
            }
            let batch = std::mem::take(&mut pending);
            for key in batch {
                if key.is_empty() || !seen.insert(key.clone()) {
                    continue;
                }
                let raw: Option<String> = stmt
                    .query_row([key.as_str()], |r| r.get(0))
                    .optional()
                    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                if let Some(raw) = raw {
                    let val: Value = serde_json::from_str(&raw)
                        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                    if let Some(pk) = val
                        .get("parentKey")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty() && !seen.contains(*s))
                    {
                        pending.push(pk.to_owned());
                    }
                    out.insert(key, val);
                }
            }
        }
        Ok(out)
    }

    /// Top-N metadata-only session candidates sorted by `at DESC` using `idx_sessions_at`.
    pub fn query_recent_meta_sessions(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, String, String)>, String> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT session_key, agent, at FROM sessions
                 WHERE at IS NOT NULL AND at != ''
                 ORDER BY at DESC
                 LIMIT ?1",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    /// Lightweight SQL aggregation of distinct session working directories with latest activity timestamp.
    pub fn query_project_session_cwds(&self) -> Result<Vec<(String, String)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT s.cwd, MAX(COALESCE(r.timestamp, s.at, '')) AS latest_ts
                 FROM sessions s
                 LEFT JOIN records r ON r.session_key = s.session_key AND r.is_duplicate = 0
                 WHERE s.cwd IS NOT NULL AND s.cwd != ''
                 GROUP BY s.cwd
                 ORDER BY latest_ts DESC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    /// Read-only query of distinct session working directories from `statistics.db`.
    /// Safe for external/headless readers (such as `helm --mcp-server`) running concurrently
    /// with an active desktop WAL writer without taking write locks or quarantining files.
    pub fn query_project_session_cwds_readonly(dir: &Path) -> Vec<(String, String)> {
        let db_path = dir.join(DB_FILE);
        let Ok(meta) = fs::symlink_metadata(&db_path) else {
            return Vec::new();
        };
        if !meta.is_file() || is_reparse_or_symlink(&meta) || meta.len() < 100 {
            return Vec::new();
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let Ok(conn) = Connection::open_with_flags(&db_path, flags) else {
            return Vec::new();
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));
        let _ = conn.execute_batch("PRAGMA query_only = ON;");
        let Ok(mut stmt) = conn.prepare(
            "SELECT s.cwd, MAX(COALESCE(r.timestamp, s.at, '')) AS latest_ts
             FROM sessions s
             LEFT JOIN records r ON r.session_key = s.session_key AND r.is_duplicate = 0
             WHERE s.cwd IS NOT NULL AND s.cwd != ''
             GROUP BY s.cwd
             ORDER BY latest_ts DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// Read-only lightweight summary of recent sessions and 24h/7d token activity from `statistics.db`.
    /// Safe for concurrent headless CLI / MCP / Custom View readers without taking write locks.
    pub fn query_recent_usage_summary_readonly(
        dir: &Path,
        limit: usize,
    ) -> (Vec<(String, String, String, String, String, f64, i64)>, f64, i64, f64, i64) {
        let db_path = dir.join(DB_FILE);
        let Ok(meta) = fs::symlink_metadata(&db_path) else {
            return (Vec::new(), 0.0, 0, 0.0, 0);
        };
        if !meta.is_file() || is_reparse_or_symlink(&meta) || meta.len() < 100 {
            return (Vec::new(), 0.0, 0, 0.0, 0);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let Ok(conn) = Connection::open_with_flags(&db_path, flags) else {
            return (Vec::new(), 0.0, 0, 0.0, 0);
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));
        let _ = conn.execute_batch("PRAGMA query_only = ON;");

        let now = now_ms();
        let day_ms = now.saturating_sub(24 * 60 * 60 * 1000);
        let week_ms = now.saturating_sub(7 * 24 * 60 * 60 * 1000);

        let (tok_24h, rec_24h): (f64, i64) = conn
            .query_row(
                "SELECT COALESCE(SUM(total_tokens), 0.0), COUNT(*) FROM records WHERE is_duplicate = 0 AND ts_ms >= ?1",
                [day_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0.0, 0));
        let (tok_7d, rec_7d): (f64, i64) = conn
            .query_row(
                "SELECT COALESCE(SUM(total_tokens), 0.0), COUNT(*) FROM records WHERE is_duplicate = 0 AND ts_ms >= ?1",
                [week_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0.0, 0));

        let capped = limit.clamp(1, 30) as i64;
        let sessions = conn
            .prepare(
                "SELECT s.session_key, s.agent, COALESCE(s.title, ''), COALESCE(s.cwd, ''),
                        MAX(COALESCE(r.timestamp, s.at, '')) AS latest_ts,
                        COALESCE(SUM(r.total_tokens), 0.0) AS tokens,
                        COUNT(r.id) AS turns
                 FROM sessions s
                 LEFT JOIN records r ON r.session_key = s.session_key AND r.is_duplicate = 0
                 GROUP BY s.session_key
                 ORDER BY latest_ts DESC
                 LIMIT ?1",
            )
            .ok()
            .and_then(|mut stmt| {
                stmt.query_map([capped], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, f64>(5)?,
                        r.get::<_, i64>(6)?,
                    ))
                })
                .ok()
                .map(|rows| rows.flatten().collect::<Vec<_>>())
            })
            .unwrap_or_default();

        (sessions, tok_24h, rec_24h, tok_7d, rec_7d)
    }

    fn open_readonly_conn(dir: &Path) -> Option<Connection> {
        let db_path = dir.join(DB_FILE);
        let meta = fs::symlink_metadata(&db_path).ok()?;
        if !meta.is_file() || is_reparse_or_symlink(&meta) || meta.len() < 100 {
            return None;
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&db_path, flags).ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));
        let _ = conn.execute_batch("PRAGMA query_only = ON;");
        Some(conn)
    }

    /// Lock-free read-only usage & cost summary for MCP/CLI (`today`, `7d`, `30d`, `all`).
    /// Never fabricates unknown USD prices or cache hit rates (emits `null` when unavailable).
    pub fn query_usage_stats_readonly(dir: &Path, range: &str) -> Value {
        let Some(conn) = Self::open_readonly_conn(dir) else {
            return serde_json::json!({
                "available": false,
                "range": range,
                "totalTokens": 0.0,
                "recordCount": 0,
                "byAgent": [],
                "byModel": [],
                "dailyTrend": []
            });
        };

        let now = now_ms();
        let cutoff_ms: Option<i64> = match range {
            "today" | "24h" => Some(now.saturating_sub(24 * 60 * 60 * 1000)),
            "7d" => Some(now.saturating_sub(7 * 24 * 60 * 60 * 1000)),
            "30d" => Some(now.saturating_sub(30 * 24 * 60 * 60 * 1000)),
            _ => None,
        };
        let where_clause = if cutoff_ms.is_some() {
            "is_duplicate = 0 AND ts_ms >= ?1"
        } else {
            "is_duplicate = 0"
        };

        let summary_sql = format!(
            "SELECT COALESCE(SUM(total_tokens), 0.0),
                    COALESCE(SUM(COALESCE(input_uncached, 0.0)), 0.0),
                    COALESCE(SUM(COALESCE(output, 0.0)), 0.0),
                    COALESCE(SUM(COALESCE(cache_read, 0.0)), 0.0),
                    COALESCE(SUM(COALESCE(cache_write, 0.0)), 0.0),
                    COALESCE(SUM(COALESCE(reasoning, 0.0)), 0.0),
                    COUNT(*)
             FROM records WHERE {where_clause}"
        );
        let (total_tok, input_uncached, output_tok, cache_read, cache_write, reasoning, rec_count): (
            f64,
            f64,
            f64,
            f64,
            f64,
            f64,
            i64,
        ) = if let Some(c) = cutoff_ms {
            conn.query_row(&summary_sql, [c], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0))
        } else {
            conn.query_row(&summary_sql, [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .unwrap_or((0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0))
        };

        let cache_denom = cache_read + input_uncached;
        let cache_hit_rate = if cache_denom > 0.0 {
            Some(((cache_read / cache_denom) * 1000.0).round() / 10.0)
        } else {
            None
        };

        let agent_sql = format!(
            "SELECT agent, COALESCE(SUM(total_tokens), 0.0) AS tok, COUNT(*) AS cnt
             FROM records WHERE {where_clause}
             GROUP BY agent ORDER BY tok DESC LIMIT 12"
        );
        let by_agent: Vec<Value> = conn
            .prepare(&agent_sql)
            .ok()
            .and_then(|mut st| {
                let mapper = |r: &rusqlite::Row<'_>| {
                    Ok(serde_json::json!({
                        "agent": r.get::<_, String>(0)?,
                        "totalTokens": r.get::<_, f64>(1)?,
                        "records": r.get::<_, i64>(2)?,
                    }))
                };
                if let Some(c) = cutoff_ms {
                    st.query_map([c], mapper).ok().map(|rows| rows.flatten().collect())
                } else {
                    st.query_map([], mapper).ok().map(|rows| rows.flatten().collect())
                }
            })
            .unwrap_or_default();

        let model_sql = format!(
            "SELECT model, COALESCE(SUM(total_tokens), 0.0) AS tok, COUNT(*) AS cnt
             FROM records WHERE {where_clause}
             GROUP BY model ORDER BY tok DESC LIMIT 12"
        );
        let by_model: Vec<Value> = conn
            .prepare(&model_sql)
            .ok()
            .and_then(|mut st| {
                let mapper = |r: &rusqlite::Row<'_>| {
                    Ok(serde_json::json!({
                        "model": r.get::<_, String>(0)?,
                        "totalTokens": r.get::<_, f64>(1)?,
                        "records": r.get::<_, i64>(2)?,
                    }))
                };
                if let Some(c) = cutoff_ms {
                    st.query_map([c], mapper).ok().map(|rows| rows.flatten().collect())
                } else {
                    st.query_map([], mapper).ok().map(|rows| rows.flatten().collect())
                }
            })
            .unwrap_or_default();

        let trend_sql = format!(
            "SELECT substr(timestamp, 1, 10) AS day, COALESCE(SUM(total_tokens), 0.0) AS tok, COUNT(*) AS cnt
             FROM records WHERE {where_clause} AND length(timestamp) >= 10
             GROUP BY day ORDER BY day DESC LIMIT 30"
        );
        let mut daily_trend: Vec<Value> = conn
            .prepare(&trend_sql)
            .ok()
            .and_then(|mut st| {
                let mapper = |r: &rusqlite::Row<'_>| {
                    Ok(serde_json::json!({
                        "day": r.get::<_, String>(0)?,
                        "totalTokens": r.get::<_, f64>(1)?,
                        "records": r.get::<_, i64>(2)?,
                    }))
                };
                if let Some(c) = cutoff_ms {
                    st.query_map([c], mapper).ok().map(|rows| rows.flatten().collect())
                } else {
                    st.query_map([], mapper).ok().map(|rows| rows.flatten().collect())
                }
            })
            .unwrap_or_default();
        daily_trend.reverse();

        // 24h vs 7d daily average spike signal
        let day_ms = now.saturating_sub(24 * 60 * 60 * 1000);
        let week_ms = now.saturating_sub(7 * 24 * 60 * 60 * 1000);
        let tok_24h: f64 = conn
            .query_row(
                "SELECT COALESCE(SUM(total_tokens), 0.0) FROM records WHERE is_duplicate = 0 AND ts_ms >= ?1",
                [day_ms],
                |r| r.get(0),
            )
            .unwrap_or(0.0);
        let tok_7d: f64 = conn
            .query_row(
                "SELECT COALESCE(SUM(total_tokens), 0.0) FROM records WHERE is_duplicate = 0 AND ts_ms >= ?1",
                [week_ms],
                |r| r.get(0),
            )
            .unwrap_or(0.0);
        let avg_daily_7d = tok_7d / 7.0;
        let spike_ratio = if avg_daily_7d > 10_000.0 {
            Some(((tok_24h / avg_daily_7d) * 100.0).round() / 100.0)
        } else {
            None
        };
        let is_token_spike = spike_ratio.is_some_and(|r| r >= 2.5) && tok_24h >= 5_000_000.0;

        // Read cached priced totals from `snapshot_cache` (zstd Blob or Text `UsageSnapshotV1`, never fabricate cost).
        let cached_costs: Value = conn
            .query_row(
                "SELECT snapshot_json FROM snapshot_cache ORDER BY sequence DESC LIMIT 1",
                [],
                |r| r.get::<_, rusqlite::types::Value>(0),
            )
            .ok()
            .and_then(|raw_val| match raw_val {
                rusqlite::types::Value::Blob(bytes) => {
                    let decoded = crate::zstd_frame::decompress_bounded(
                        &bytes,
                        Self::MAX_CACHED_SNAPSHOT_BYTES,
                    )
                    .ok()?;
                    serde_json::from_slice::<Value>(&decoded).ok()
                }
                rusqlite::types::Value::Text(text) => {
                    if text.len() > Self::MAX_CACHED_SNAPSHOT_BYTES {
                        return None;
                    }
                    serde_json::from_str::<Value>(&text).ok()
                }
                _ => None,
            })
            .map(|snap| {
                let today_str = snap.get("today").and_then(Value::as_str).unwrap_or("");
                let base_day_ms = if crate::time::is_iso_date(today_str) {
                    crate::time::parse_iso_in(today_str, "UTC").unwrap_or(now)
                } else {
                    now
                };
                let cutoff_7d = crate::time::iso_from_ms(base_day_ms.saturating_sub(6 * 86_400_000))
                    .chars()
                    .take(10)
                    .collect::<String>();
                let cutoff_30d = crate::time::iso_from_ms(base_day_ms.saturating_sub(29 * 86_400_000))
                    .chars()
                    .take(10)
                    .collect::<String>();
                let mut sum_today: Option<f64> = None;
                let mut sum_7d: Option<f64> = None;
                let mut sum_30d: Option<f64> = None;
                let mut sum_all: Option<f64> = None;
                if let Some(daily) = snap.get("daily").and_then(Value::as_array) {
                    for row in daily {
                        let Some(cost) = row.get("estimatedCostUsd").and_then(Value::as_f64).filter(|v| v.is_finite()) else {
                            continue;
                        };
                        let d = row.get("date").and_then(Value::as_str).unwrap_or("");
                        sum_all = Some(sum_all.unwrap_or(0.0) + cost);
                        if !today_str.is_empty() && d == today_str {
                            sum_today = Some(sum_today.unwrap_or(0.0) + cost);
                        }
                        if !d.is_empty() && d >= cutoff_7d.as_str() {
                            sum_7d = Some(sum_7d.unwrap_or(0.0) + cost);
                        }
                        if !d.is_empty() && d >= cutoff_30d.as_str() {
                            sum_30d = Some(sum_30d.unwrap_or(0.0) + cost);
                        }
                    }
                }
                let round4 = |v: Option<f64>| v.map(|n| (n * 10_000.0).round() / 10_000.0);
                serde_json::json!({
                    "todayCostUsd": round4(sum_today),
                    "last7dCostUsd": round4(sum_7d),
                    "last30dCostUsd": round4(sum_30d),
                    "totalCostUsd": round4(sum_all),
                })
            })
            .unwrap_or(Value::Null);

        serde_json::json!({
            "available": true,
            "range": range,
            "totalTokens": total_tok,
            "inputUncachedTokens": input_uncached,
            "outputTokens": output_tok,
            "cacheReadTokens": cache_read,
            "cacheWriteTokens": cache_write,
            "reasoningTokens": reasoning,
            "cacheHitRatePct": cache_hit_rate,
            "recordCount": rec_count,
            "tokens24h": tok_24h,
            "avgDailyTokens7d": avg_daily_7d,
            "spikeRatio24hVs7d": spike_ratio,
            "isTokenSpike": is_token_spike,
            "cachedCosts": cached_costs,
            "byAgent": by_agent,
            "byModel": by_model,
            "dailyTrend": daily_trend
        })
    }

    /// Lock-free read-only source collector health & diagnostics from `statuses` table.
    pub fn query_sources_health_readonly(dir: &Path) -> Value {
        let Some(conn) = Self::open_readonly_conn(dir) else {
            return serde_json::json!({
                "available": false,
                "sourceCount": 0,
                "healthyCount": 0,
                "errorCount": 0,
                "sources": [],
                "errors": []
            });
        };
        let mut sources = Vec::new();
        let mut errors = Vec::new();
        let mut healthy = 0usize;

        if let Ok(mut stmt) = conn.prepare("SELECT agent, raw_json FROM statuses ORDER BY agent ASC") {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for (agent, raw) in rows.flatten() {
                    let parsed: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                    let status = parsed.get("status").and_then(Value::as_str).unwrap_or("unknown");
                    let mut read_errors: Vec<String> = Vec::new();
                    let mut notices: Vec<String> = Vec::new();
                    if let Some(arr) = parsed.get("errors").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(code) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                if crate::collection_diagnostic::is_source_read_error(code) {
                                    read_errors.push(code.to_owned());
                                } else {
                                    notices.push(code.to_owned());
                                }
                            }
                        }
                    }
                    let legacy_err = parsed
                        .get("error")
                        .and_then(Value::as_str)
                        .or_else(|| parsed.pointer("/diagnostic/message").and_then(Value::as_str))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let diag_code = parsed
                        .pointer("/diagnostic/code")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                        .or_else(|| read_errors.first().cloned());
                    let err_msg = legacy_err.or_else(|| {
                        if read_errors.is_empty() {
                            None
                        } else {
                            Some(read_errors.join(", "))
                        }
                    });
                    let last_attempt = parsed
                        .get("lastAttempt")
                        .or_else(|| parsed.get("updatedAt"))
                        .or_else(|| parsed.get("lastUpdated"))
                        .and_then(Value::as_str);
                    let last_success = parsed.get("lastSuccess").and_then(Value::as_str);
                    let records = parsed
                        .get("observedRecords")
                        .or_else(|| parsed.get("records"))
                        .or_else(|| parsed.get("count"))
                        .and_then(Value::as_u64);
                    let file_count = parsed.get("fileCount").and_then(Value::as_u64);
                    let malformed_lines = parsed.get("malformedLines").and_then(Value::as_u64);
                    let has_err = !read_errors.is_empty()
                        || err_msg.is_some()
                        || status.eq_ignore_ascii_case("error")
                        || status.eq_ignore_ascii_case("failed");
                    if has_err {
                        errors.push(serde_json::json!({
                            "agent": agent,
                            "status": status,
                            "code": diag_code,
                            "error": err_msg.as_deref().unwrap_or("collector_error"),
                            "updatedAt": last_attempt
                        }));
                    } else {
                        healthy += 1;
                    }
                    sources.push(serde_json::json!({
                        "agent": agent,
                        "status": status,
                        "records": records,
                        "fileCount": file_count,
                        "malformedLines": malformed_lines,
                        "lastAttempt": last_attempt,
                        "lastSuccess": last_success,
                        "updatedAt": last_attempt,
                        "error": err_msg,
                        "notices": notices,
                        "diagnosticCode": diag_code
                    }));
                }
            }
        }

        serde_json::json!({
            "available": true,
            "sourceCount": sources.len(),
            "healthyCount": healthy,
            "errorCount": errors.len(),
            "sources": sources,
            "errors": errors
        })
    }

    /// Lock-free read-only session search across all local agents.
    pub fn search_sessions_readonly(
        dir: &Path,
        query: Option<&str>,
        agent: Option<&str>,
        cwd_contains: Option<&str>,
        min_tokens: Option<f64>,
        limit: usize,
    ) -> Value {
        let Some(conn) = Self::open_readonly_conn(dir) else {
            return serde_json::json!({ "available": false, "count": 0, "sessions": [] });
        };
        let q_low = query.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let a_low = agent.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
        let cwd_low = cwd_contains.map(|s| s.trim().replace('\\', "/").to_ascii_lowercase()).filter(|s| !s.is_empty());
        let min_tok = min_tokens.unwrap_or(0.0);
        let capped = limit.clamp(1, 50);

        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT s.session_key, s.agent, COALESCE(s.title, ''), COALESCE(s.cwd, ''),
                    MAX(COALESCE(r.timestamp, s.at, '')) AS latest_ts,
                    COALESCE(SUM(r.total_tokens), 0.0) AS tokens,
                    COUNT(r.id) AS turns
             FROM sessions s
             LEFT JOIN records r ON r.session_key = s.session_key AND r.is_duplicate = 0
             GROUP BY s.session_key
             ORDER BY latest_ts DESC
             LIMIT 300",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, f64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            }) {
                for (key, ag, title, cwd, latest_ts, tokens, turns) in rows.flatten() {
                    if tokens < min_tok {
                        continue;
                    }
                    if let Some(ref af) = a_low {
                        if ag.to_ascii_lowercase() != *af {
                            continue;
                        }
                    }
                    if let Some(ref cf) = cwd_low {
                        if !cwd.replace('\\', "/").to_ascii_lowercase().contains(cf) {
                            continue;
                        }
                    }
                    if let Some(ref qf) = q_low {
                        let hay = format!("{key} {ag} {title} {cwd}").to_ascii_lowercase();
                        if !hay.contains(qf) {
                            continue;
                        }
                    }
                    out.push(serde_json::json!({
                        "sessionKey": key,
                        "agent": ag,
                        "title": title,
                        "cwd": cwd,
                        "latestAt": latest_ts,
                        "totalTokens": tokens,
                        "turns": turns
                    }));
                    if out.len() >= capped {
                        break;
                    }
                }
            }
        }
        serde_json::json!({
            "available": true,
            "count": out.len(),
            "sessions": out
        })
    }

    /// Lock-free read-only single session breakdown (models + recent turns).
    pub fn get_session_detail_readonly(dir: &Path, session_key: &str) -> Value {
        let Some(conn) = Self::open_readonly_conn(dir) else {
            return serde_json::json!({ "available": false, "found": false });
        };
        let meta = conn
            .query_row(
                "SELECT session_key, agent, COALESCE(title, ''), COALESCE(cwd, ''), COALESCE(at, '')
                 FROM sessions WHERE session_key = ?1",
                [session_key],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .ok();
        let Some((key, agent, title, cwd, created_at)) = meta else {
            return serde_json::json!({ "available": true, "found": false, "sessionKey": session_key });
        };

        let models: Vec<Value> = conn
            .prepare(
                "SELECT model, COALESCE(SUM(total_tokens), 0.0) AS tok, COUNT(*) AS cnt
                 FROM records WHERE is_duplicate = 0 AND session_key = ?1
                 GROUP BY model ORDER BY tok DESC LIMIT 10",
            )
            .ok()
            .and_then(|mut st| {
                st.query_map([session_key], |r| {
                    Ok(serde_json::json!({
                        "model": r.get::<_, String>(0)?,
                        "totalTokens": r.get::<_, f64>(1)?,
                        "turns": r.get::<_, i64>(2)?
                    }))
                })
                .ok()
                .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();

        let recent_turns: Vec<Value> = conn
            .prepare(
                "SELECT timestamp, model, total_tokens, input_uncached, output, cache_read, duration_ms
                 FROM records WHERE is_duplicate = 0 AND session_key = ?1
                 ORDER BY ts_ms DESC, seq_order DESC LIMIT 20",
            )
            .ok()
            .and_then(|mut st| {
                st.query_map([session_key], |r| {
                    Ok(serde_json::json!({
                        "timestamp": r.get::<_, String>(0)?,
                        "model": r.get::<_, String>(1)?,
                        "totalTokens": r.get::<_, f64>(2)?,
                        "inputUncached": r.get::<_, Option<f64>>(3)?,
                        "output": r.get::<_, Option<f64>>(4)?,
                        "cacheRead": r.get::<_, Option<f64>>(5)?,
                        "durationMs": r.get::<_, Option<f64>>(6)?
                    }))
                })
                .ok()
                .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();

        let total_tokens: f64 = models
            .iter()
            .filter_map(|m| m.get("totalTokens").and_then(Value::as_f64))
            .sum();

        serde_json::json!({
            "available": true,
            "found": true,
            "sessionKey": key,
            "agent": agent,
            "title": title,
            "cwd": cwd,
            "createdAt": created_at,
            "totalTokens": total_tokens,
            "models": models,
            "recentTurns": recent_turns
        })
    }

    pub fn get_record_payload(&self, id: &str) -> Option<Value> {
        let raw: String = self
            .conn
            .prepare_cached("SELECT raw_json FROM record_payloads WHERE id = ?1")
            .ok()?
            .query_row([id], |r| r.get(0))
            .optional()
            .ok()??;
        serde_json::from_str(&raw).ok()
    }

    pub fn get_record_seq_order(&self, id: &str) -> Option<i64> {
        self.conn
            .prepare_cached("SELECT seq_order FROM records WHERE id = ?1")
            .ok()?
            .query_row([id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn get_record_is_duplicate(&self, id: &str) -> bool {
        self.conn
            .prepare_cached("SELECT is_duplicate FROM records WHERE id = ?1")
            .and_then(|mut s| s.query_row([id], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some_and(|v| v != 0)
    }

    pub fn stream_active_compact<F>(&self, mut on_row: F) -> Result<(), String>
    where
        F: FnMut(CompactRecord),
    {
        let sql = format!(
            "SELECT {COMPACT_SELECT_COLS} FROM records r
             WHERE r.is_duplicate = 0
             ORDER BY r.seq_order ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], CompactRecord::from_row)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for row in rows {
            on_row(row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?);
        }
        Ok(())
    }

    pub fn stream_active_compact_in_range<F>(
        &self,
        start_ms: i64,
        end_ms: i64,
        mut on_row: F,
    ) -> Result<(), String>
    where
        F: FnMut(CompactRecord),
    {
        let sql = format!(
            "SELECT {COMPACT_SELECT_COLS} FROM records r
             WHERE r.is_duplicate = 0 AND r.ts_ms >= ?1 AND r.ts_ms < ?2
             ORDER BY r.seq_order ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map(params![start_ms, end_ms], CompactRecord::from_row)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for row in rows {
            on_row(row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?);
        }
        Ok(())
    }

    pub fn all_active_record_values(&self) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT p.raw_json FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.is_duplicate = 0
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for raw in rows {
            let raw = raw.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.push(val);
        }
        Ok(out)
    }

    pub fn active_record_values_by_provider_model(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT p.raw_json FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.is_duplicate = 0 AND r.provider = ?1 AND r.model = ?2
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map(params![provider, model], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for raw in rows {
            let raw = raw.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.push(val);
        }
        Ok(out)
    }

    pub fn active_record_values_by_agent(&self, agent: &str) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT p.raw_json FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.is_duplicate = 0 AND r.agent = ?1
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([agent], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for raw in rows {
            let raw = raw.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.push(val);
        }
        Ok(out)
    }

    pub fn all_record_values_by_agent(&self, agent: &str) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT p.raw_json FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.agent = ?1
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([agent], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for raw in rows {
            let raw = raw.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.push(val);
        }
        Ok(out)
    }

    pub fn active_copilot_cli_records(&self) -> Result<Vec<Value>, String> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT p.raw_json FROM records r
                 JOIN record_payloads p ON p.id = r.id
                 WHERE r.is_duplicate = 0 AND r.agent = 'copilot' AND r.entry = 'cli'
                 ORDER BY r.seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for raw in rows {
            let raw = raw.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            out.push(val);
        }
        Ok(out)
    }

    pub fn has_agent_records(&self, agent: &str) -> bool {
        self.conn
            .prepare_cached("SELECT 1 FROM records WHERE agent = ?1 LIMIT 1")
            .and_then(|mut s| s.query_row([agent], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn has_workbuddy_stale_conflict(&self) -> bool {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM records
                 WHERE agent = 'workbuddy'
                   AND (usage_conflict = 1 OR quality = 'invalid-reasoning')
                 LIMIT 1",
            )
            .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn distinct_entries_for_agent(&self, agent: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let Ok(mut stmt) = self
            .conn
            .prepare_cached("SELECT DISTINCT entry FROM records WHERE agent = ?1 AND entry != ''")
        else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([agent], |r| r.get::<_, String>(0)) {
            for e in rows.flatten() {
                out.insert(e);
            }
        }
        out
    }

    pub fn find_duplicate_owner(&self, id: &str) -> Option<String> {
        let raw: String = self
            .conn
            .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
            .ok()?
            .query_row([id], |r| r.get(0))
            .optional()
            .ok()??;
        serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
    }

    pub fn is_truthy_duplicate(&self, id: &str) -> bool {
        let raw: Option<String> = self
            .conn
            .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
            .ok()
            .and_then(|mut s| s.query_row([id], |r| r.get(0)).optional().ok().flatten());
        raw.as_deref()
            .and_then(|r| serde_json::from_str::<Value>(r).ok())
            .is_some_and(|v| truthy(&v))
    }

    pub fn find_by_csv_identity(&self, csv_id: &str) -> Option<String> {
        self.conn
            .prepare_cached(
                "SELECT id FROM records
                 WHERE is_duplicate = 0 AND csv_identity = ?1
                 ORDER BY seq_order ASC
                 LIMIT 1",
            )
            .ok()?
            .query_row([csv_id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn find_by_shared_key(&self, shared_key: &str) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id, seq_order FROM records
             WHERE shared_key = ?1
             ORDER BY seq_order ASC",
        ) else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([shared_key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    pub fn find_existing_ids_ordered(&self, ids: &[String]) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self
            .conn
            .prepare_cached("SELECT id, seq_order FROM records WHERE id = ?1")
        else {
            return out;
        };
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.as_str()) {
                continue;
            }
            if let Ok(Some(row)) = stmt
                .query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .optional()
            {
                out.push(row);
            }
        }
        out.sort_by_key(|(_, seq)| *seq);
        out
    }

    pub fn find_session_aggregates(&self, agents: &[&str]) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id, agent, session_key FROM records
             WHERE agent = ?1 AND accounting_kind = 'session-aggregate' AND session_key IS NOT NULL",
        ) else {
            return out;
        };
        for agent in agents {
            if let Ok(rows) = stmt.query_map([agent], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for r in rows.flatten() {
                    out.push(r);
                }
            }
        }
        out
    }

    pub fn has_detailed_session(&self, agent: &str, session_key: &str) -> bool {
        self.conn
            .prepare_cached(
                "SELECT 1 FROM records
                 WHERE is_duplicate = 0
                   AND agent = ?1
                   AND session_key = ?2
                   AND COALESCE(accounting_kind, '') != 'session-aggregate'
                 LIMIT 1",
            )
            .and_then(|mut s| {
                s.query_row(params![agent, session_key], |r| r.get::<_, i64>(0))
                    .optional()
            })
            .ok()
            .flatten()
            .is_some()
    }

    pub fn codex_tur_min_ts_for_sessions(&self, session_keys: &HashSet<String>) -> HashMap<String, i64> {
        let mut out = HashMap::new();
        if session_keys.is_empty() {
            return out;
        }
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT MIN(ts_ms) FROM records
             WHERE is_duplicate = 0
               AND agent = 'codex'
               AND accounting_kind = 'token-usage-record'
               AND session_key = ?1
               AND ts_ms IS NOT NULL",
        ) else {
            return out;
        };
        for sk in session_keys {
            if let Ok(Some(min_ts)) = stmt
                .query_row([sk], |r| r.get::<_, Option<i64>>(0))
                .optional()
                .map(Option::flatten)
            {
                out.insert(sk.clone(), min_ts);
            }
        }
        out
    }

    pub fn find_codex_non_tur_to_supersede(&self, min_ts_by_session: &HashMap<String, i64>) -> Vec<String> {
        let mut out = Vec::new();
        if min_ts_by_session.is_empty() {
            return out;
        }
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id FROM records
             WHERE agent = 'codex'
               AND session_key = ?1
               AND COALESCE(accounting_kind, '') != 'token-usage-record'
               AND ts_ms IS NOT NULL
               AND ts_ms >= ?2",
        ) else {
            return out;
        };
        for (sk, &min_ts) in min_ts_by_session {
            let cutoff = min_ts.saturating_sub(10_000);
            if let Ok(rows) = stmt.query_map(params![sk, cutoff], |r| r.get::<_, String>(0)) {
                for id in rows.flatten() {
                    out.push(id);
                }
            }
        }
        out
    }

    /// Indexed SQL query for `Store::request_logs`.
    /// When the local date range has no DST boundary ambiguity, executes 100% in SQLite
    /// touching only `page_size` rows for the page slice. When a DST boundary falls inside
    /// the date edge, uses the SQL superset window and filters exact local dates cleanly.
    #[allow(clippy::too_many_arguments)]
    pub fn query_request_logs(
        &self,
        timezone: &str,
        today: &str,
        day_filter: Option<&str>,
        min_day: Option<&str>,
        agent_filter: Option<&str>,
        model_filter: Option<&str>,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> Result<RequestLogSqlResult, String> {
        let page = page.max(1);
        let page_size = page_size.max(1);
        let has_date_filter = day_filter.is_some() || min_day.is_some();
        let range = if let Some(d) = day_filter {
            local_day_range_ms(timezone, d, d)
        } else if let Some(from) = min_day {
            local_day_range_ms(timezone, from, today)
        } else {
            None
        };
        if has_date_filter && range.is_none() {
            return Ok(RequestLogSqlResult {
                total: 0,
                providers: 0,
                models: 0,
                agent_counts: BTreeMap::new(),
                rows: Vec::new(),
            });
        }

        // Fast exact SQL path (true for all non-DST zones and 99.9% of dates in DST zones).
        if range.is_none_or(|(_, _, exact)| exact) {
            return self.query_request_logs_sql_exact(
                range.map(|(s, e, _)| (s, e)),
                agent_filter,
                model_filter,
                search,
                page,
                page_size,
            );
        }

        // DST boundary fallback: scan only the narrow SQL superset window and verify exact local_day.
        let (start_ms, end_ms, _) = range.unwrap();
        self.query_request_logs_dst_verified(
            timezone,
            today,
            day_filter,
            min_day,
            start_ms,
            end_ms,
            agent_filter,
            model_filter,
            search,
            page,
            page_size,
        )
    }

    fn query_request_logs_sql_exact(
        &self,
        ts_range: Option<(i64, i64)>,
        agent_filter: Option<&str>,
        model_filter: Option<&str>,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> Result<RequestLogSqlResult, String> {
        let mut date_where = String::from("r.is_duplicate = 0");
        let mut date_params: Vec<rusqlite::types::Value> = Vec::new();
        if let Some((start_ms, end_ms)) = ts_range {
            date_where.push_str(" AND r.ts_ms >= ? AND r.ts_ms < ?");
            date_params.push(rusqlite::types::Value::Integer(start_ms));
            date_params.push(rusqlite::types::Value::Integer(end_ms));
        }

        // 1. Agent facet counts (after date filter, before agent/model/search filters).
        let mut agent_counts: BTreeMap<String, usize> = BTreeMap::new();
        {
            let sql = format!(
                "SELECT CASE WHEN r.agent = '' THEN 'unknown' ELSE r.agent END AS ag, COUNT(*)
                 FROM records r
                 WHERE {date_where}
                 GROUP BY ag"
            );
            let mut stmt = self
                .conn
                .prepare_cached(&sql)
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(date_params.iter()), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            for row in rows {
                let (ag, count) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                agent_counts.insert(ag, count.max(0) as usize);
            }
        }

        // 2. Full filter clause.
        let mut full_where = date_where;
        let mut full_params = date_params;
        if let Some(ag) = agent_filter {
            if ag == "unknown" {
                full_where.push_str(" AND (r.agent = '' OR r.agent = 'unknown')");
            } else {
                full_where.push_str(" AND r.agent = ?");
                full_params.push(rusqlite::types::Value::Text(ag.to_owned()));
            }
        }
        if let Some(m) = model_filter {
            full_where.push_str(" AND INSTR(LOWER(CASE WHEN r.model = '' THEN 'unknown' ELSE r.model END), ?) > 0");
            full_params.push(rusqlite::types::Value::Text(m.to_owned()));
        }
        if let Some(q) = search {
            full_where.push_str(
                " AND (INSTR(LOWER(CASE WHEN r.model = '' THEN 'unknown' ELSE r.model END), ?) > 0
                    OR INSTR(LOWER(CASE WHEN r.provider = '' THEN 'unknown' ELSE r.provider END), ?) > 0
                    OR INSTR(LOWER(CASE WHEN r.agent = '' THEN 'unknown' ELSE r.agent END), ?) > 0)",
            );
            full_params.push(rusqlite::types::Value::Text(q.to_owned()));
            full_params.push(rusqlite::types::Value::Text(q.to_owned()));
            full_params.push(rusqlite::types::Value::Text(q.to_owned()));
        }

        // 3. Total + distinct providers & models.
        let (total, providers, models): (usize, usize, usize) = {
            let sql = format!(
                "SELECT COUNT(*),
                        COUNT(DISTINCT CASE WHEN r.provider = '' THEN 'unknown' ELSE r.provider END),
                        COUNT(DISTINCT CASE WHEN r.model = '' THEN 'unknown' ELSE r.model END)
                 FROM records r
                 WHERE {full_where}"
            );
            self.conn
                .prepare_cached(&sql)
                .and_then(|mut s| {
                    s.query_row(rusqlite::params_from_iter(full_params.iter()), |r| {
                        Ok((
                            r.get::<_, i64>(0)?.max(0) as usize,
                            r.get::<_, i64>(1)?.max(0) as usize,
                            r.get::<_, i64>(2)?.max(0) as usize,
                        ))
                    })
                })
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
        };

        let total_pages = total.div_ceil(page_size).max(1);
        let safe_page = page.min(total_pages);
        let offset = (safe_page - 1) * page_size;

        // 4. Page rows joined with sessions metadata.
        let mut page_params = full_params;
        page_params.push(rusqlite::types::Value::Integer(page_size as i64));
        page_params.push(rusqlite::types::Value::Integer(offset as i64));
        let sql = format!(
            "SELECT {COMPACT_SELECT_COLS}, s.title, s.cwd
             FROM records r
             LEFT JOIN sessions s ON s.session_key = r.session_key
             WHERE {full_where}
             ORDER BY r.timestamp DESC, r.id DESC
             LIMIT ? OFFSET ?"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let mut rows = Vec::with_capacity(page_size);
        let mapped = stmt
            .query_map(rusqlite::params_from_iter(page_params.iter()), |r| {
                let record = CompactRecord::from_row(r)?;
                let session_title: Option<String> = r.get(24)?;
                let session_cwd: Option<String> = r.get(25)?;
                Ok(RequestLogQueryRow {
                    record,
                    session_title,
                    session_cwd,
                })
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for item in mapped {
            rows.push(item.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?);
        }

        Ok(RequestLogSqlResult {
            total,
            providers,
            models,
            agent_counts,
            rows,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn query_request_logs_dst_verified(
        &self,
        timezone: &str,
        today: &str,
        day_filter: Option<&str>,
        min_day: Option<&str>,
        start_ms: i64,
        end_ms: i64,
        agent_filter: Option<&str>,
        model_filter: Option<&str>,
        search: Option<&str>,
        page: usize,
        page_size: usize,
    ) -> Result<RequestLogSqlResult, String> {
        let sql = format!(
            "SELECT {COMPACT_SELECT_COLS}, s.title, s.cwd
             FROM records r
             LEFT JOIN sessions s ON s.session_key = r.session_key
             WHERE r.is_duplicate = 0 AND r.ts_ms >= ?1 AND r.ts_ms < ?2
             ORDER BY r.timestamp DESC, r.id DESC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let mapped = stmt
            .query_map(params![start_ms, end_ms], |r| {
                Ok(RequestLogQueryRow {
                    record: CompactRecord::from_row(r)?,
                    session_title: r.get(24)?,
                    session_cwd: r.get(25)?,
                })
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;

        let mut agent_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut providers: HashSet<String> = HashSet::new();
        let mut models: HashSet<String> = HashSet::new();
        let mut matched: Vec<RequestLogQueryRow> = Vec::new();
        for item in mapped {
            let row = item.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let day = local_day(timezone, row.record.ts_ms);
            if let Some(target_day) = day_filter {
                if day != target_day {
                    continue;
                }
            } else if let Some(from_day) = min_day {
                if day.as_str() < from_day || day.as_str() > today {
                    continue;
                }
            }
            let rec_agent = if row.record.agent.is_empty() { "unknown" } else { row.record.agent.as_str() };
            *agent_counts.entry(rec_agent.to_owned()).or_insert(0) += 1;
            if let Some(wanted) = agent_filter {
                if rec_agent != wanted {
                    continue;
                }
            }
            let rec_model = if row.record.model.is_empty() { "unknown" } else { row.record.model.as_str() };
            let rec_provider = if row.record.provider.is_empty() { "unknown" } else { row.record.provider.as_str() };
            if let Some(wanted_model) = model_filter {
                if !rec_model.to_ascii_lowercase().contains(wanted_model) {
                    continue;
                }
            }
            if let Some(q) = search {
                if !rec_model.to_ascii_lowercase().contains(q)
                    && !rec_provider.to_ascii_lowercase().contains(q)
                    && !rec_agent.to_ascii_lowercase().contains(q)
                {
                    continue;
                }
            }
            providers.insert(rec_provider.to_owned());
            models.insert(rec_model.to_owned());
            matched.push(row);
        }
        let total = matched.len();
        let total_pages = total.div_ceil(page_size).max(1);
        let safe_page = page.min(total_pages);
        let start = (safe_page - 1) * page_size;
        let end = (start + page_size).min(total);
        let page_rows = matched.into_iter().skip(start).take(end - start).collect();
        Ok(RequestLogSqlResult {
            total,
            providers: providers.len(),
            models: models.len(),
            agent_counts,
            rows: page_rows,
        })
    }

    /// Indexed SQL query for `Store::session_summary`.
    pub fn query_session_summary(
        &self,
        timezone: &str,
        date: &str,
        selected_agent: &str,
        model: &str,
    ) -> Result<IndexMap<String, usize>, String> {
        let Some((start_ms, end_ms, exact)) = local_day_range_ms(timezone, date, date) else {
            return Ok(IndexMap::new());
        };
        let mut sessions: IndexMap<String, String> = IndexMap::new();
        if model == "all" {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT session_key, agent, ts_ms FROM records
                     WHERE is_duplicate = 0
                       AND session_key IS NOT NULL
                       AND session_key != ''
                       AND ts_ms >= ?1 AND ts_ms < ?2
                     ORDER BY seq_order ASC",
                )
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let rows = stmt
                .query_map(params![start_ms, end_ms], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            for row in rows {
                let (sk, ag, ts_ms) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                if exact || local_day(timezone, ts_ms) == date {
                    sessions.insert(sk, ag);
                }
            }
        } else {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT r.session_key, r.agent, r.ts_ms FROM records r
                     WHERE r.is_duplicate = 0
                       AND r.session_key IS NOT NULL
                       AND r.session_key != ''
                       AND r.ts_ms >= ?1 AND r.ts_ms < ?2
                       AND EXISTS (
                           SELECT 1 FROM records m
                           WHERE m.is_duplicate = 0
                             AND m.session_key = r.session_key
                             AND m.model = ?3
                       )
                     ORDER BY r.seq_order ASC",
                )
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            let rows = stmt
                .query_map(params![start_ms, end_ms, model], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            for row in rows {
                let (sk, ag, ts_ms) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                if exact || local_day(timezone, ts_ms) == date {
                    sessions.insert(sk, ag);
                }
            }
        }
        let mut by_agent: IndexMap<String, usize> = IndexMap::new();
        for ag in sessions
            .into_values()
            .filter(|ag| selected_agent == "all" || ag == selected_agent)
        {
            *by_agent.entry(ag).or_default() += 1;
        }
        Ok(by_agent)
    }

    /// Returns `(session_key, first_agent, min_timestamp, max_timestamp)` for all active sessions.
    pub fn query_session_spans(&self) -> Result<Vec<SessionGroupSpan>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "WITH spans AS (
                     SELECT session_key,
                            MIN(seq_order) AS min_seq,
                            MIN(timestamp) AS min_ts,
                            MAX(timestamp) AS max_ts
                     FROM records
                     WHERE is_duplicate = 0 AND session_key IS NOT NULL AND session_key != ''
                     GROUP BY session_key
                 )
                 SELECT s.session_key, r.agent, s.min_ts, s.max_ts
                 FROM spans s
                 JOIN records r ON r.seq_order = s.min_seq AND r.is_duplicate = 0 AND r.session_key = s.session_key
                 ORDER BY s.min_seq ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SessionGroupSpan {
                    session_key: r.get(0)?,
                    agent: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    start: r.get(2)?,
                    end: r.get(3)?,
                })
            })
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())
    }

    /// Streams compact records for a specific set of session keys (used for `recent: true`
    /// session_list so only ~25–50 recent sessions are scanned instead of the whole ledger!).
    pub fn stream_active_compact_for_sessions<F>(
        &self,
        session_keys: &[String],
        mut on_row: F,
    ) -> Result<(), String>
    where
        F: FnMut(CompactRecord),
    {
        if session_keys.is_empty() {
            return Ok(());
        }
        let sql = format!(
            "SELECT {COMPACT_SELECT_COLS} FROM records r
             WHERE r.is_duplicate = 0 AND r.session_key = ?1
             ORDER BY r.seq_order ASC"
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for sk in session_keys {
            let rows = stmt
                .query_map([sk], CompactRecord::from_row)
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            for row in rows {
                on_row(row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?);
            }
        }
        Ok(())
    }

    /// Streams unattributed active records (no `session_key`) for session_list header counts.
    pub fn stream_unattributed_timestamps<F>(&self, mut on_row: F) -> Result<(), String>
    where
        F: FnMut(String, i64),
    {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT agent, COALESCE(ts_ms, 0) FROM records
                 WHERE is_duplicate = 0 AND (session_key IS NULL OR session_key = '')
                 ORDER BY seq_order ASC",
            )
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for row in rows {
            let (ag, ts_ms) = row.map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            on_row(ag, ts_ms);
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Streaming Backup / Export Writer (O(1) RAM!)
    // -------------------------------------------------------------------------

    /// Streams a complete legacy-compatible `statistics.json` snapshot straight from SQLite
    /// to `file` atomically with a 64 KB `BufWriter` (zero full-ledger RAM spike).
    pub fn write_full_json_backup(&self, file: &Path, meta_state: &Value) -> Result<(), String> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        }
        let suffix: String = rand::random::<[u8; 6]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut temp = file.as_os_str().to_os_string();
        temp.push(format!(".tmp-{suffix}"));
        let temp = PathBuf::from(temp);

        let write_res = (|| -> std::io::Result<()> {
            let handle = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            let mut w = BufWriter::with_capacity(65_536, handle);
            w.write_all(b"{")?;
            let mut first_top = true;
            let write_key = |w: &mut BufWriter<fs::File>, key: &str, first: &mut bool| -> std::io::Result<()> {
                if !*first {
                    w.write_all(b",")?;
                }
                *first = false;
                w.write_all(stringify(&json!(key)).as_bytes())?;
                w.write_all(b":")
            };
            let sql_err = |e: rusqlite::Error| std::io::Error::other(e.to_string());
            if let Some(obj) = meta_state.as_object() {
                for (k, v) in obj {
                    match k.as_str() {
                        "records" => {
                            write_key(&mut w, "records", &mut first_top)?;
                            w.write_all(b"{")?;
                            let mut stmt = self
                                .conn
                                .prepare_cached(
                                    "SELECT r.id, p.raw_json FROM records r
                                     JOIN record_payloads p ON p.id = r.id
                                     ORDER BY r.seq_order ASC",
                                )
                                .map_err(sql_err)?;
                            let rows = stmt
                                .query_map([], |r| {
                                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                                })
                                .map_err(sql_err)?;
                            let mut first_rec = true;
                            for row in rows {
                                let row = row.map_err(sql_err)?;
                                if !first_rec {
                                    w.write_all(b",")?;
                                }
                                first_rec = false;
                                w.write_all(stringify(&json!(row.0)).as_bytes())?;
                                w.write_all(b":")?;
                                w.write_all(row.1.as_bytes())?;
                            }
                            w.write_all(b"}")?;
                        }
                        "duplicateIds" => {
                            write_key(&mut w, "duplicateIds", &mut first_top)?;
                            w.write_all(b"{")?;
                            let mut stmt = self
                                .conn
                                .prepare_cached("SELECT id, owner_json FROM duplicate_ids")
                                .map_err(sql_err)?;
                            let rows = stmt
                                .query_map([], |r| {
                                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                                })
                                .map_err(sql_err)?;
                            let mut first_dup = true;
                            for row in rows {
                                let row = row.map_err(sql_err)?;
                                if !first_dup {
                                    w.write_all(b",")?;
                                }
                                first_dup = false;
                                w.write_all(stringify(&json!(row.0)).as_bytes())?;
                                w.write_all(b":")?;
                                w.write_all(row.1.as_bytes())?;
                            }
                            w.write_all(b"}")?;
                        }
                        "sessions" => {
                            write_key(&mut w, "sessions", &mut first_top)?;
                            w.write_all(b"{")?;
                            let mut stmt = self
                                .conn
                                .prepare_cached("SELECT session_key, raw_json FROM sessions")
                                .map_err(sql_err)?;
                            let rows = stmt
                                .query_map([], |r| {
                                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                                })
                                .map_err(sql_err)?;
                            let mut first_sess = true;
                            for row in rows {
                                let row = row.map_err(sql_err)?;
                                if !first_sess {
                                    w.write_all(b",")?;
                                }
                                first_sess = false;
                                w.write_all(stringify(&json!(row.0)).as_bytes())?;
                                w.write_all(b":")?;
                                w.write_all(row.1.as_bytes())?;
                            }
                            w.write_all(b"}")?;
                        }
                        _ => {
                            write_key(&mut w, k, &mut first_top)?;
                            w.write_all(stringify(v).as_bytes())?;
                        }
                    }
                }
            }
            w.write_all(b"}")?;
            w.flush()?;
            let file_handle = w.into_inner().map_err(|e| e.into_error())?;
            file_handle.sync_all()?;
            drop(file_handle);
            fs::rename(&temp, file)
        })();

        if write_res.is_err() {
            let _ = fs::remove_file(&temp);
            return Err("LOCAL_STORAGE_INVALID".to_owned());
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Bulk Transactional Operations
    // -------------------------------------------------------------------------

    pub fn replace_all_from_state(&mut self, state: &Value) -> Result<i64, String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.execute_batch(
            "DELETE FROM records;
             DELETE FROM record_payloads;
             DELETE FROM duplicate_ids;
             DELETE FROM sessions;
             DELETE FROM statuses;
             DELETE FROM custom_sources;
             DELETE FROM meta;
             DELETE FROM snapshot_cache;",
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let mut next_seq: i64 = 0;
        if let Some(records) = state.get("records").and_then(Value::as_object) {
            for (id, rec) in records {
                upsert_record_tx(&tx, id, next_seq, rec, false)?;
                next_seq += 1;
            }
        }
        write_meta_tables_tx(&tx, state)?;
        tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(next_seq)
    }

    pub fn clear_ledger_data(
        &mut self,
        next_sequence: i64,
        cleared_custom: Option<&Map<String, Value>>,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.execute_batch(
            "DELETE FROM records;
             DELETE FROM record_payloads;
             DELETE FROM duplicate_ids;
             DELETE FROM sessions;
             DELETE FROM statuses;
             DELETE FROM snapshot_cache;",
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        set_meta_tx(&tx, "sequence", &json!(next_sequence))?;
        set_meta_tx(&tx, "updatedAt", &Value::Null)?;
        if let Some(custom) = cleared_custom {
            tx.execute("DELETE FROM custom_sources", [])
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            for (id, src) in custom {
                upsert_custom_source_tx(&tx, id, src)?;
            }
        }
        tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(())
    }

    pub fn commit_custom_source(
        &mut self,
        source_id: &str,
        source: &Value,
        records: &[Value],
        status: &Value,
        next_sequence: i64,
        updated_at: &str,
        next_seq_order: &mut i64,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.prepare_cached(
            "DELETE FROM record_payloads WHERE id IN (SELECT id FROM records WHERE agent = ?1)",
        )
        .and_then(|mut s| s.execute([source_id]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.prepare_cached("DELETE FROM records WHERE agent = ?1")
            .and_then(|mut s| s.execute([source_id]))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for rec in records {
            let id = rec.get("id").and_then(Value::as_str).unwrap_or("");
            let is_dup = tx
                .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                .ok()
                .and_then(|mut s| s.query_row([id], |r| r.get::<_, String>(0)).optional().ok().flatten())
                .as_deref()
                .and_then(|r| serde_json::from_str::<Value>(r).ok())
                .is_some_and(|v| truthy(&v));
            let order = *next_seq_order;
            *next_seq_order += 1;
            upsert_record_tx(&tx, id, order, rec, is_dup)?;
        }
        upsert_custom_source_tx(&tx, source_id, source)?;
        upsert_status_tx(&tx, source_id, status)?;
        set_meta_tx(&tx, "sequence", &json!(next_sequence))?;
        set_meta_tx(&tx, "updatedAt", &json!(updated_at))?;
        tx.execute("DELETE FROM snapshot_cache", [])
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(())
    }

    pub fn replace_agent_records_for_maintenance(
        &mut self,
        agent: &str,
        retained: &[Value],
        rebuilt: &[Value],
        status: &Value,
        next_sequence: i64,
        updated_at: &str,
        next_seq_order: &mut i64,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.prepare_cached(
            "DELETE FROM record_payloads WHERE id IN (SELECT id FROM records WHERE agent = ?1)",
        )
        .and_then(|mut s| s.execute([agent]))
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.prepare_cached("DELETE FROM records WHERE agent = ?1")
            .and_then(|mut s| s.execute([agent]))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        for rec in retained.iter().chain(rebuilt.iter()) {
            let id = rec
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "MAINTENANCE_INCOMPLETE".to_owned())?;
            let is_dup = tx
                .prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                .ok()
                .and_then(|mut s| s.query_row([id], |r| r.get::<_, String>(0)).optional().ok().flatten())
                .as_deref()
                .and_then(|r| serde_json::from_str::<Value>(r).ok())
                .is_some_and(|v| truthy(&v));
            let order = *next_seq_order;
            *next_seq_order += 1;
            upsert_record_tx(&tx, id, order, rec, is_dup)?;
        }
        upsert_status_tx(&tx, agent, status)?;
        set_meta_tx(&tx, "sequence", &json!(next_sequence))?;
        set_meta_tx(&tx, "updatedAt", &json!(updated_at))?;
        tx.execute("DELETE FROM snapshot_cache", [])
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(())
    }

    /// Exports the complete ledger state as a `serde_json::Value` (only for rare legacy
    /// import/merge paths; never called on hot paths).
    pub fn export_full_state_value(&self, meta_state: &Value) -> Value {
        let mut out = meta_state.as_object().cloned().unwrap_or_default();
        let mut records = Map::new();
        if let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT r.id, p.raw_json FROM records r
             JOIN record_payloads p ON p.id = r.id
             ORDER BY r.seq_order ASC",
        ) {
            if let Ok(rows) =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                for (id, raw) in rows.flatten() {
                    if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                        records.insert(id, val);
                    }
                }
            }
        }
        let mut dups = Map::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare_cached("SELECT id, owner_json FROM duplicate_ids")
        {
            if let Ok(rows) =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            {
                for (id, raw) in rows.flatten() {
                    if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                        dups.insert(id, val);
                    }
                }
            }
        }
        out.insert("records".into(), Value::Object(records));
        out.insert("duplicateIds".into(), Value::Object(dups));
        out.insert(
            "sessions".into(),
            Value::Object(self.all_sessions().unwrap_or_default()),
        );
        Value::Object(out)
    }

    pub fn stamp_now_iso() -> String {
        iso_from_ms(now_ms())
    }
}

#[cfg(test)]
mod uri_tests {
    use super::sqlite_immutable_uri;
    use std::path::Path;

    #[test]
    fn sqlite_immutable_uri_handles_windows_posix_relative_and_unc_paths() {
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"C:\data\sub #1\中文\statistics.db")).as_deref(),
            Some("file:///C:/data/sub%20%231/%E4%B8%AD%E6%96%87/statistics.db?immutable=1")
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"\\?\C:\data\statistics.db")).as_deref(),
            Some("file:///C:/data/statistics.db?immutable=1")
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new("/var/tmp/sub #1/statistics.db")).as_deref(),
            Some("file:///var/tmp/sub%20%231/statistics.db?immutable=1")
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"sub dir #1\中文\statistics.db")).as_deref(),
            Some("file:sub%20dir%20%231/%E4%B8%AD%E6%96%87/statistics.db?immutable=1")
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"\\?\UNC\server\share\statistics.db")),
            None
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"\\server\share\statistics.db")),
            None
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new("//server/share/statistics.db")),
            None
        );
        assert_eq!(
            sqlite_immutable_uri(Path::new(r"C:rel\statistics.db")),
            None
        );
    }

    #[test]
    fn refuses_newer_schema_version_without_quarantining_database() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("statistics.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta(key, value) VALUES('schemaVersion', '\"99\"');",
            )
            .unwrap();
        }
        let mut recovered = Vec::new();
        let err = super::LedgerDb::open_existing(dir.path(), &mut recovered)
            .err()
            .expect("v99 ledger must fail read-only");
        assert_eq!(err, "LEDGER_SCHEMA_NEWER");
        assert!(recovered.is_empty(), "must not emit quarantine recovery on schema downgrade");
        assert!(db_path.exists(), "newer schema DB must not be quarantined");
        assert!(
            !dir.path().join("quarantine").exists(),
            "quarantine directory must not be created on schema downgrade"
        );
    }

    #[test]
    fn cached_snapshot_roundtrips_zstd_blob_and_rejects_corrupt_or_oversized_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let initial = serde_json::json!({
            "version": 1,
            "deviceId": "dev-snap-test",
            "salt": "salt-snap-test",
            "sequence": 0,
            "updatedAt": null,
            "records": {},
            "duplicateIds": {},
            "sessions": {},
            "statuses": {},
        });
        let (db, _meta) = super::LedgerDb::create_fresh(dir.path(), &initial).unwrap();
        let snap = serde_json::json!({ "ok": true, "tokens": 123456, "rows": ["a", "b"] });

        db.put_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1", &snap);
        let got = db.get_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1");
        assert_eq!(got, Some(snap.clone()));

        // Write-side symmetry: oversized payload must clear stale snapshot_cache and skip write.
        db.put_cached_snapshot_with_limit(7, "Asia/Shanghai", "2026-12-13", "ph-1", &snap, 8);
        assert_eq!(
            db.get_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1"),
            None,
            "oversized snapshot write must purge stale cached row and skip writing"
        );

        // Re-populate so subsequent read-side corruption/bomb checks update an existing row.
        db.put_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1", &snap);

        // Corrupt zstd blob must return None cleanly.
        let key = "7\0Asia/Shanghai\02026-12-13\0ph-1";
        db.conn
            .execute(
                "UPDATE snapshot_cache SET snapshot_json = ?1 WHERE cache_key = ?2",
                rusqlite::params![b"not-valid-zstd".as_slice(), key],
            )
            .unwrap();
        assert_eq!(
            db.get_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1"),
            None
        );

        // Oversized (>64 MiB) compressed zero-bomb blob must be rejected cleanly without OOM.
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
        let zeros = vec![0u8; 1024 * 1024];
        for _ in 0..65 {
            std::io::Write::write_all(&mut encoder, &zeros).unwrap();
        }
        let bomb = encoder.finish().unwrap();
        assert!(bomb.len() < 128 * 1024, "zero bomb must compress tightly");
        db.conn
            .execute(
                "UPDATE snapshot_cache SET snapshot_json = ?1 WHERE cache_key = ?2",
                rusqlite::params![bomb.as_slice(), key],
            )
            .unwrap();
        assert_eq!(
            db.get_cached_snapshot(7, "Asia/Shanghai", "2026-12-13", "ph-1"),
            None
        );
    }

    #[test]
    fn readonly_stats_and_sources_health_parse_real_zstd_snapshot_and_source_capability() {
        let dir = tempfile::tempdir().unwrap();
        let today = crate::time::iso_from_ms(crate::time::now_ms())
            .chars()
            .take(10)
            .collect::<String>();
        let initial = serde_json::json!({
            "version": 1,
            "deviceId": "dev-ro-test",
            "salt": "salt-ro-test",
            "sequence": 1,
            "updatedAt": "2026-12-26T10:00:00Z",
            "records": {},
            "duplicateIds": {},
            "sessions": {},
            "statuses": {
                "codex": {
                    "schemaVersion": "SourceCapability",
                    "agent": "codex",
                    "observedRecords": 120,
                    "fileCount": 4,
                    "malformedLines": 0,
                    "status": "ok",
                    "lastAttempt": "2026-12-26T10:00:00Z",
                    "lastSuccess": "2026-12-26T10:00:00Z",
                    "errors": ["USAGE_UNREPORTED"]
                },
                "claude": {
                    "schemaVersion": "SourceCapability",
                    "agent": "claude",
                    "observedRecords": 5,
                    "fileCount": 1,
                    "malformedLines": 2,
                    "status": "partial",
                    "lastAttempt": "2026-12-26T10:01:00Z",
                    "lastSuccess": null,
                    "errors": ["SOURCE_UNREADABLE"]
                }
            }
        });
        let (db, _meta) = super::LedgerDb::create_fresh(dir.path(), &initial).unwrap();
        let real_snap = serde_json::json!({
            "schemaVersion": "UsageSnapshotV1",
            "timezone": "UTC",
            "today": today,
            "daily": [
                { "date": today, "agent": "codex", "estimatedCostUsd": 1.25 },
                { "date": today, "agent": "claude", "estimatedCostUsd": null }
            ]
        });
        db.put_cached_snapshot(1, "UTC", &today, "ph-ro", &real_snap);

        let stats = super::LedgerDb::query_usage_stats_readonly(dir.path(), "7d");
        assert_eq!(stats["available"], true);
        assert_eq!(stats["cachedCosts"]["todayCostUsd"], 1.25);
        assert_eq!(stats["cachedCosts"]["totalCostUsd"], 1.25);

        let health = super::LedgerDb::query_sources_health_readonly(dir.path());
        assert_eq!(health["available"], true);
        assert_eq!(health["sourceCount"], 2);
        assert_eq!(health["healthyCount"], 1, "DATA_NOTICES alone must not flag source as error");
        assert_eq!(health["errorCount"], 1, "SOURCE_UNREADABLE in errors[] must flag collector error");
        assert_eq!(health["errors"][0]["agent"], "claude");
        let codex_row = health["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["agent"] == "codex")
            .unwrap();
        assert_eq!(codex_row["records"], 120);
        assert_eq!(codex_row["lastAttempt"], "2026-12-26T10:00:00Z");
    }
}
