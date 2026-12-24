//! Per-file SQLite WAL cache for `ScanCache` (`scan-cache-v2.db`).
//!
//! Replaces monolithic `scan-cache-v1.zst` full re-serialization/recompression
//! so modifying 1 active session log writes 1 compressed SQLite row (~0.3 ms)
//! instead of cloning and recompressing tens of megabytes of cached history.

use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub const SCAN_CACHE_DB_FILE: &str = "scan-cache-v2.db";
const SCAN_CACHE_SCHEMA_VERSION: i64 = 1;
pub const MAX_DECOMPRESSED_ROW: usize = 64 * 1024 * 1024;
const SCRATCH_INITIAL_CAP: usize = 64 * 1024;
const SCRATCH_SHRINK_THRESHOLD: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanCacheLoadOutcome {
    pub committed_sequence: Option<i64>,
    pub matched: bool,
    pub dropped_rows: usize,
}

pub struct ScanCacheDb {
    conn: Connection,
    dctx: std::sync::Mutex<zstd::zstd_safe::DCtx<'static>>,
}

impl ScanCacheDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match Self::open_once(path) {
            Ok(db) => Ok(db),
            Err(code) if code == "SCAN_CACHE_SCHEMA_NEWER" => Err(code),
            Err(_) => {
                // Self-heal a corrupt cache database by removing it and its WAL/SHM sidecars once.
                Self::remove_db_files(path);
                Self::open_once(path)
            }
        }
    }

    pub fn remove_db_files(path: &Path) {
        let _ = fs::remove_file(path);
        let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
        let shm = std::path::PathBuf::from(format!("{}-shm", path.display()));
        let _ = fs::remove_file(&wal);
        let _ = fs::remove_file(&shm);
    }

    fn open_once(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|_| "SCAN_CACHE_OPEN_FAILED".to_owned())?;
        conn.execute_batch("PRAGMA busy_timeout = 3000;")
            .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
        // Verify schema_version read-only before running any DDL so a newer DB is never mutated.
        let has_meta: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
                [],
                |_| Ok(true),
            )
            .optional()
            .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?
            .unwrap_or(false);
        if has_meta {
            let existing_schema: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
            if let Some(ref raw) = existing_schema {
                if let Ok(ver) = raw.parse::<i64>() {
                    if ver > SCAN_CACHE_SCHEMA_VERSION {
                        return Err("SCAN_CACHE_SCHEMA_NEWER".to_owned());
                    }
                }
            }
        }
        let journal_mode = crate::fs_safe::sqlite_journal_mode_for_path(path);
        conn.execute_batch(&format!(
            "PRAGMA journal_mode = {journal_mode};
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA journal_size_limit = 16777216;
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS file_cache (
                 cache_key TEXT PRIMARY KEY,
                 stamp TEXT NOT NULL,
                 payload BLOB NOT NULL,
                 light_payload BLOB
             );"
        ))
        .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
        // Backfill `light_payload` column idempotently on pre-Wave-1B databases.
        let has_light_col: bool = conn
            .prepare("PRAGMA table_info(file_cache)")
            .and_then(|mut s| {
                let names = s
                    .query_map([], |r| r.get::<_, String>(1))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(names.iter().any(|n| n == "light_payload"))
            })
            .unwrap_or(false);
        if !has_light_col {
            conn.execute("ALTER TABLE file_cache ADD COLUMN light_payload BLOB", [])
                .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO meta(key, value) VALUES('schema_version', ?1)",
            [SCAN_CACHE_SCHEMA_VERSION.to_string()],
        )
        .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
        Ok(Self {
            conn,
            dctx: std::sync::Mutex::new(zstd::zstd_safe::DCtx::create()),
        })
    }

    fn meta_get(&self, key: &str) -> Option<String> {
        self.conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")
            .ok()?
            .query_row([key], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
    }

    /// Streams all cached file payloads one row at a time through a single reusable `DCtx` and
    /// scratch buffer so loading hundreds of cached files never accumulates raw uncompressed JSON
    /// or over-allocated `Vec` capacities in memory.
    ///
    /// Any SQLite iteration error aborts immediately with `Err("SCAN_CACHE_READ_FAILED")`.
    /// Any per-row decompression failure, oversize rejection, or visitor rejection increments
    /// `dropped_rows` so the caller never treats an incomplete cache as synced to `committed_sequence`.
    pub fn load_each<F>(
        &self,
        expected_version: u32,
        expected_salt: &str,
        mut visit: F,
    ) -> Result<ScanCacheLoadOutcome, String>
    where
        F: FnMut(String, String, &[u8]) -> bool,
    {
        let ver_ok = self
            .meta_get("version")
            .and_then(|v| v.parse::<u32>().ok())
            == Some(expected_version);
        let salt_ok = self.meta_get("salt").as_deref() == Some(expected_salt);
        if !ver_ok || !salt_ok {
            return Ok(ScanCacheLoadOutcome {
                committed_sequence: None,
                matched: false,
                dropped_rows: 0,
            });
        }
        let committed_seq = self
            .meta_get("committed_sequence")
            .and_then(|v| v.parse::<i64>().ok());
        let mut stmt = self
            .conn
            .prepare_cached("SELECT cache_key, stamp, payload FROM file_cache")
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let mut dctx = zstd::zstd_safe::DCtx::create();
        let mut scratch = Vec::with_capacity(SCRATCH_INITIAL_CAP);
        let mut dropped_rows = 0usize;
        for row_res in rows {
            let (key, stamp, blob) = row_res.map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
            if crate::zstd_frame::decompress_bounded_with_dctx(
                &blob,
                MAX_DECOMPRESSED_ROW,
                &mut dctx,
                &mut scratch,
            )
            .is_ok()
            {
                if !visit(key, stamp, &scratch) {
                    dropped_rows += 1;
                }
            } else {
                dropped_rows += 1;
            }
            if scratch.capacity() > SCRATCH_SHRINK_THRESHOLD {
                scratch = Vec::with_capacity(SCRATCH_INITIAL_CAP);
            }
        }
        Ok(ScanCacheLoadOutcome {
            committed_sequence: committed_seq,
            matched: true,
            dropped_rows,
        })
    }

    /// Streams lightweight metadata (`light_payload`) for fast cold start and minimal steady-state
    /// RAM, falling back to `payload` only for legacy rows that have not yet stored `light_payload`.
    /// The visitor receives `(key, stamp, decoded_bytes, from_light_column)`.
    pub fn load_each_light<F>(
        &self,
        expected_version: u32,
        expected_salt: &str,
        mut visit: F,
    ) -> Result<ScanCacheLoadOutcome, String>
    where
        F: FnMut(String, String, &[u8], bool) -> bool,
    {
        let ver_ok = self
            .meta_get("version")
            .and_then(|v| v.parse::<u32>().ok())
            == Some(expected_version);
        let salt_ok = self.meta_get("salt").as_deref() == Some(expected_salt);
        if !ver_ok || !salt_ok {
            return Ok(ScanCacheLoadOutcome {
                committed_sequence: None,
                matched: false,
                dropped_rows: 0,
            });
        }
        let committed_seq = self
            .meta_get("committed_sequence")
            .and_then(|v| v.parse::<i64>().ok());
        // Avoid reading multi-megabyte `payload` overflow pages when `light_payload` is present.
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT cache_key, stamp, light_payload,
                        CASE WHEN light_payload IS NULL THEN payload ELSE NULL END
                 FROM file_cache",
            )
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                ))
            })
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let mut dctx = zstd::zstd_safe::DCtx::create();
        let mut scratch = Vec::with_capacity(SCRATCH_INITIAL_CAP);
        let mut dropped_rows = 0usize;
        for row_res in rows {
            let (key, stamp, light_blob, full_blob) =
                row_res.map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
            let (blob, is_light) = match (light_blob, full_blob) {
                (Some(lb), _) => (lb, true),
                (None, Some(fb)) => (fb, false),
                (None, None) => {
                    dropped_rows += 1;
                    continue;
                }
            };
            if crate::zstd_frame::decompress_bounded_with_dctx(
                &blob,
                MAX_DECOMPRESSED_ROW,
                &mut dctx,
                &mut scratch,
            )
            .is_ok()
            {
                if !visit(key, stamp, &scratch, is_light) {
                    dropped_rows += 1;
                }
            } else {
                dropped_rows += 1;
            }
            if scratch.capacity() > SCRATCH_SHRINK_THRESHOLD {
                scratch = Vec::with_capacity(SCRATCH_INITIAL_CAP);
            }
        }
        Ok(ScanCacheLoadOutcome {
            committed_sequence: committed_seq,
            matched: true,
            dropped_rows,
        })
    }

    /// On-demand single-row fetch of the full compressed `payload` (used on rare tail-resume
    /// or full-agent fold without pinning all historical records in heap RAM).
    pub fn get_payload_row(&self, key: &str) -> Result<Option<(String, Vec<u8>)>, String> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT stamp, payload FROM file_cache WHERE cache_key = ?1")
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let row: Option<(String, Vec<u8>)> = stmt
            .query_row([key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .optional()
            .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        let Some((stamp, blob)) = row else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(SCRATCH_INITIAL_CAP);
        let mut dctx_guard = self
            .dctx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        crate::zstd_frame::decompress_bounded_with_dctx(
            &blob,
            MAX_DECOMPRESSED_ROW,
            &mut dctx_guard,
            &mut out,
        )
        .map_err(|_| "SCAN_CACHE_READ_FAILED".to_owned())?;
        Ok(Some((stamp, out)))
    }

    /// Loads all cached file payloads if `version` and `salt` match.
    /// Returns `(entries, committed_sequence, matched)`. When `matched` is false,
    /// the caller must reset `file_cache` before writing new rows so stale rows never leak.
    /// If any row fails decompression, `committed_sequence` is cleared to `None`.
    pub fn load_all(
        &self,
        expected_version: u32,
        expected_salt: &str,
    ) -> Result<(HashMap<String, (String, Vec<u8>)>, Option<i64>, bool), String> {
        let mut out = HashMap::new();
        let outcome = self.load_each(expected_version, expected_salt, |key, stamp, decoded| {
            out.insert(key, (stamp, decoded.to_vec()));
            true
        })?;
        let effective_seq = if outcome.dropped_rows > 0 {
            None
        } else {
            outcome.committed_sequence
        };
        Ok((out, effective_seq, outcome.matched))
    }

    /// Streams serialization and compression one row at a time using reusable scratch buffers so
    /// full-cache rebuilds (`reset = true`) never materialize every row's JSON simultaneously.
    /// Returns the list of keys skipped due to serialization failure or exceeding `MAX_DECOMPRESSED_ROW`
    /// (empty means all requested keys persisted cleanly; when non-empty, `committed_sequence` is
    /// cleared in SQLite so the next startup reconciles safely).
    #[allow(clippy::too_many_arguments)]
    pub fn flush_changes_stream<F>(
        &mut self,
        version: u32,
        salt: &str,
        committed_seq: Option<i64>,
        keys: &[String],
        deletes: &[String],
        reset: bool,
        encode_row: F,
    ) -> Result<Vec<String>, String>
    where
        F: FnMut(&str, &mut Vec<u8>) -> Option<Result<String, ()>>,
    {
        self.flush_changes_stream_with_limit(
            version,
            salt,
            committed_seq,
            keys,
            deletes,
            reset,
            MAX_DECOMPRESSED_ROW,
            encode_row,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flush_changes_stream_with_limit<F>(
        &mut self,
        version: u32,
        salt: &str,
        committed_seq: Option<i64>,
        keys: &[String],
        deletes: &[String],
        reset: bool,
        max_row_bytes: usize,
        mut encode_row: F,
    ) -> Result<Vec<String>, String>
    where
        F: FnMut(&str, &mut Vec<u8>) -> Option<Result<String, ()>>,
    {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        if reset {
            tx.execute("DELETE FROM file_cache", [])
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('version', ?1)",
            [version.to_string()],
        )
        .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('salt', ?1)",
            [salt],
        )
        .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        if !deletes.is_empty() {
            let mut del_stmt = tx
                .prepare_cached("DELETE FROM file_cache WHERE cache_key = ?1")
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            for key in deletes {
                del_stmt
                    .execute([key])
                    .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            }
        }
        let mut skipped_keys: Vec<String> = Vec::new();
        if !keys.is_empty() {
            let mut compressor = zstd::bulk::Compressor::new(1)
                .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
            let mut ins_stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, ?3)",
                )
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            let mut del_stmt = tx
                .prepare_cached("DELETE FROM file_cache WHERE cache_key = ?1")
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            let mut json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
            let mut comp_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
            for key in keys {
                json_buf.clear();
                let Some(encoded) = encode_row(key, &mut json_buf) else {
                    continue;
                };
                let Ok(stamp) = encoded else {
                    skipped_keys.push(key.clone());
                    if !reset {
                        del_stmt
                            .execute([key])
                            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                    }
                    continue;
                };
                if json_buf.len() > max_row_bytes {
                    skipped_keys.push(key.clone());
                    if !reset {
                        del_stmt
                            .execute([key])
                            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                    }
                    if json_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                        json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                    }
                    continue;
                }
                let bound = zstd::zstd_safe::compress_bound(json_buf.len());
                comp_buf.clear();
                if comp_buf.capacity() < bound {
                    comp_buf.reserve_exact(bound - comp_buf.len());
                }
                compressor
                    .compress_to_buffer(&json_buf, &mut comp_buf)
                    .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
                ins_stmt
                    .execute(params![key, stamp, comp_buf.as_slice()])
                    .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                if json_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                    json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                }
                if comp_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                    comp_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                }
            }
        }
        let effective_seq = if skipped_keys.is_empty() { committed_seq } else { None };
        if let Some(seq) = effective_seq {
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('committed_sequence', ?1)",
                [seq.to_string()],
            )
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        } else {
            tx.execute("DELETE FROM meta WHERE key = 'committed_sequence'", [])
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        }
        tx.commit().map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        Ok(skipped_keys)
    }

    /// Dual-column variant of `flush_changes_stream_with_limit` that writes both full `payload`
    /// and compact metadata-only `light_payload` (so cold startup only reads `light_payload`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flush_changes_stream_dual_with_limit<F>(
        &mut self,
        version: u32,
        salt: &str,
        committed_seq: Option<i64>,
        keys: &[String],
        deletes: &[String],
        reset: bool,
        max_row_bytes: usize,
        mut encode_row: F,
    ) -> Result<Vec<String>, String>
    where
        F: FnMut(&str, &mut Vec<u8>, &mut Vec<u8>) -> Option<Result<String, ()>>,
    {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        if reset {
            tx.execute("DELETE FROM file_cache", [])
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('version', ?1)",
            [version.to_string()],
        )
        .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('salt', ?1)",
            [salt],
        )
        .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        if !deletes.is_empty() {
            let mut del_stmt = tx
                .prepare_cached("DELETE FROM file_cache WHERE cache_key = ?1")
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            for key in deletes {
                del_stmt
                    .execute([key])
                    .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            }
        }
        let mut skipped_keys: Vec<String> = Vec::new();
        if !keys.is_empty() {
            let mut ins_stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO file_cache(cache_key, stamp, payload, light_payload) VALUES(?1, ?2, ?3, ?4)",
                )
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            let mut del_stmt = tx
                .prepare_cached("DELETE FROM file_cache WHERE cache_key = ?1")
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;

            // Batch-encode and compress in parallel across cores when flushing >= 16 keys,
            // bounded by both row count (64) and raw byte budget (12 MiB) to cap peak RAM & allocator arenas.
            const CHUNK: usize = 64;
            const MAX_BATCH_RAW_BYTES: usize = 12 * 1024 * 1024;
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(2, 4);
            if keys.len() >= 16 {
                let mut raw_batch: Vec<(String, String, Vec<u8>, Vec<u8>)> = Vec::with_capacity(CHUNK);
                let mut batch_bytes: usize = 0;
                let flush_raw_batch = |raw_batch: &mut Vec<(String, String, Vec<u8>, Vec<u8>)>,
                                       ins_stmt: &mut rusqlite::CachedStatement<'_>|
                 -> Result<(), String> {
                    if raw_batch.is_empty() {
                        return Ok(());
                    }
                    use std::sync::atomic::{AtomicUsize, Ordering};
                    let cursor = AtomicUsize::new(0);
                    let slots: Vec<std::sync::Mutex<Option<Result<(String, String, Vec<u8>, Option<Vec<u8>>), String>>>> =
                        (0..raw_batch.len()).map(|_| std::sync::Mutex::new(None)).collect();
                    let active_workers = workers.min(raw_batch.len());
                    std::thread::scope(|scope| {
                        for _ in 0..active_workers {
                            let cursor = &cursor;
                            let batch_ref = raw_batch.as_slice();
                            let slots = &slots;
                            scope.spawn(move || {
                                let mut compressor = match zstd::bulk::Compressor::new(1) {
                                    Ok(c) => c,
                                    Err(_) => return,
                                };
                                loop {
                                    let idx = cursor.fetch_add(1, Ordering::Relaxed);
                                    if idx >= batch_ref.len() {
                                        break;
                                    }
                                    let (ref key, ref stamp, ref json_buf, ref light_buf) = batch_ref[idx];
                                    let comp_res = compressor.compress(json_buf).and_then(|comp_full| {
                                        let comp_light = if !light_buf.is_empty() {
                                            Some(compressor.compress(light_buf)?)
                                        } else {
                                            None
                                        };
                                        Ok((key.clone(), stamp.clone(), comp_full, comp_light))
                                    }).map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned());
                                    if let Ok(mut slot) = slots[idx].lock() {
                                        *slot = Some(comp_res);
                                    }
                                }
                            });
                        }
                    });
                    raw_batch.clear();
                    for slot in slots {
                        let entry = slot
                            .into_inner()
                            .ok()
                            .flatten()
                            .ok_or_else(|| "SCAN_CACHE_COMPRESS_FAILED".to_owned())??;
                        let (key, stamp, comp_buf, comp_light) = entry;
                        ins_stmt
                            .execute(params![key, stamp, comp_buf.as_slice(), comp_light.as_deref()])
                            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                    }
                    Ok(())
                };
                for key in keys {
                    let mut json_buf = Vec::with_capacity(4096);
                    let mut light_buf = Vec::with_capacity(1024);
                    let Some(encoded) = encode_row(key, &mut json_buf, &mut light_buf) else {
                        continue;
                    };
                    let Ok(stamp) = encoded else {
                        skipped_keys.push(key.clone());
                        if !reset {
                            del_stmt
                                .execute([key])
                                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                        }
                        continue;
                    };
                    if json_buf.len() > max_row_bytes {
                        skipped_keys.push(key.clone());
                        if !reset {
                            del_stmt
                                .execute([key])
                                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                        }
                        continue;
                    }
                    let row_bytes = json_buf.len().saturating_add(light_buf.len());
                    if !raw_batch.is_empty() && (raw_batch.len() >= CHUNK || batch_bytes.saturating_add(row_bytes) > MAX_BATCH_RAW_BYTES) {
                        flush_raw_batch(&mut raw_batch, &mut ins_stmt)?;
                        batch_bytes = 0;
                    }
                    batch_bytes = batch_bytes.saturating_add(row_bytes);
                    raw_batch.push((key.clone(), stamp, json_buf, light_buf));
                }
                flush_raw_batch(&mut raw_batch, &mut ins_stmt)?;
            } else {
                let mut compressor = zstd::bulk::Compressor::new(1)
                    .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
                let mut json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                let mut light_buf = Vec::with_capacity(4096);
                let mut comp_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                let mut comp_light_buf = Vec::with_capacity(4096);
                for key in keys {
                    json_buf.clear();
                    light_buf.clear();
                    let Some(encoded) = encode_row(key, &mut json_buf, &mut light_buf) else {
                        continue;
                    };
                    let Ok(stamp) = encoded else {
                        skipped_keys.push(key.clone());
                        if !reset {
                            del_stmt
                                .execute([key])
                                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                        }
                        continue;
                    };
                    if json_buf.len() > max_row_bytes {
                        skipped_keys.push(key.clone());
                        if !reset {
                            del_stmt
                                .execute([key])
                                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                        }
                        if json_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                            json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                        }
                        continue;
                    }
                    let bound = zstd::zstd_safe::compress_bound(json_buf.len());
                    comp_buf.clear();
                    if comp_buf.capacity() < bound {
                        comp_buf.reserve_exact(bound - comp_buf.len());
                    }
                    compressor
                        .compress_to_buffer(&json_buf, &mut comp_buf)
                        .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
                    let light_param: Option<&[u8]> = if !light_buf.is_empty() {
                        let lbound = zstd::zstd_safe::compress_bound(light_buf.len());
                        comp_light_buf.clear();
                        if comp_light_buf.capacity() < lbound {
                            comp_light_buf.reserve_exact(lbound - comp_light_buf.len());
                        }
                        compressor
                            .compress_to_buffer(&light_buf, &mut comp_light_buf)
                            .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
                        Some(comp_light_buf.as_slice())
                    } else {
                        None
                    };
                    ins_stmt
                        .execute(params![key, stamp, comp_buf.as_slice(), light_param])
                        .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
                    if json_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                        json_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                    }
                    if comp_buf.capacity() > SCRATCH_SHRINK_THRESHOLD {
                        comp_buf = Vec::with_capacity(SCRATCH_INITIAL_CAP);
                    }
                }
            }
        }
        let effective_seq = if skipped_keys.is_empty() { committed_seq } else { None };
        if let Some(seq) = effective_seq {
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('committed_sequence', ?1)",
                [seq.to_string()],
            )
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        } else {
            tx.execute("DELETE FROM meta WHERE key = 'committed_sequence'", [])
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        }
        tx.commit().map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        Ok(skipped_keys)
    }

    pub fn flush_changes(
        &mut self,
        version: u32,
        salt: &str,
        committed_seq: Option<i64>,
        upserts: &[(String, String, Vec<u8>)],
        deletes: &[String],
        reset: bool,
    ) -> Result<(), String> {
        let keys: Vec<String> = upserts.iter().map(|(k, _, _)| k.clone()).collect();
        let mut idx = 0usize;
        self.flush_changes_stream(
            version,
            salt,
            committed_seq,
            &keys,
            deletes,
            reset,
            |_key, out| {
                let (_, stamp, raw) = &upserts[idx];
                idx += 1;
                out.extend_from_slice(raw);
                Some(Ok(stamp.clone()))
            },
        )?;
        Ok(())
    }

    pub fn set_committed_seq(&self, seq: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('committed_sequence', ?1)",
                [seq.to_string()],
            )
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn per_file_sqlite_cache_roundtrips_upserts_and_deletes() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_DB_FILE);
        let mut db = ScanCacheDb::open(&db_path).unwrap();
        db.flush_changes(
            10,
            "salt-1",
            Some(42),
            &[
                ("codex\0a.jsonl".to_owned(), "10:100".to_owned(), b"{\"ok\":1}".to_vec()),
                ("claude\0b.jsonl".to_owned(), "20:200".to_owned(), b"{\"ok\":2}".to_vec()),
            ],
            &[],
            false,
        )
        .unwrap();

        let (loaded, seq, matched) = db.load_all(10, "salt-1").unwrap();
        assert!(matched);
        assert_eq!(seq, Some(42));
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded["codex\0a.jsonl"].0, "10:100");
        assert_eq!(loaded["codex\0a.jsonl"].1, b"{\"ok\":1}");

        // Flushing with committed_seq = None must clear stored committed_sequence so uncommitted entries
        // can never be treated as already committed after a restart.
        db.flush_changes(
            10,
            "salt-1",
            None,
            &[("codex\0a.jsonl".to_owned(), "15:150".to_owned(), b"{\"ok\":3}".to_vec())],
            &["claude\0b.jsonl".to_owned()],
            false,
        )
        .unwrap();

        let (loaded2, seq2, matched2) = db.load_all(10, "salt-1").unwrap();
        assert!(matched2);
        assert_eq!(seq2, None);
        assert_eq!(loaded2.len(), 1);
        assert_eq!(loaded2["codex\0a.jsonl"].1, b"{\"ok\":3}");

        let (mismatch_rows, mismatch_seq, matched_wrong) = db.load_all(11, "salt-1").unwrap();
        assert!(!matched_wrong);
        assert!(mismatch_rows.is_empty());
        assert_eq!(mismatch_seq, None);

        // Corrupt database file self-heals on open.
        drop(db);
        fs::write(&db_path, b"corrupt-not-sqlite").unwrap();
        let healed = ScanCacheDb::open(&db_path).unwrap();
        let (rows, seq_h, matched_h) = healed.load_all(11, "salt-1").unwrap();
        assert!(!matched_h);
        assert!(rows.is_empty());
        assert_eq!(seq_h, None);
    }

    #[test]
    fn refuses_newer_schema_version_without_deleting_database() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_DB_FILE);
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta(key, value) VALUES('schema_version', '99');",
            )
            .unwrap();
        }
        let err = ScanCacheDb::open(&db_path).err().expect("newer schema must fail");
        assert_eq!(err, "SCAN_CACHE_SCHEMA_NEWER");
        assert!(db_path.exists(), "newer schema DB must not be self-heal deleted");
    }

    #[test]
    fn load_all_and_load_each_never_overallocate_64mib_per_row() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_DB_FILE);
        let mut db = ScanCacheDb::open(&db_path).unwrap();
        let upserts: Vec<(String, String, Vec<u8>)> = (0..120)
            .map(|i| {
                (
                    format!("codex\0session-{i}.jsonl"),
                    format!("10:{i}"),
                    format!("{{\"ok\":{i},\"records\":[]}}").into_bytes(),
                )
            })
            .collect();
        db.flush_changes(11, "salt-cap", Some(7), &upserts, &[], false)
            .unwrap();

        let (loaded, seq, matched) = db.load_all(11, "salt-cap").unwrap();
        assert!(matched);
        assert_eq!(seq, Some(7));
        assert_eq!(loaded.len(), 120);
        let total_cap: usize = loaded.values().map(|(_, buf)| buf.capacity()).sum();
        assert!(
            total_cap < 4 * 1024 * 1024,
            "120 tiny cached rows must stay far below 4 MiB total capacity (got {total_cap} bytes; regression of 64 MiB/row zstd::bulk::decompress over-allocation)"
        );

        let mut streamed_count = 0usize;
        let outcome = db
            .load_each(11, "salt-cap", |_key, _stamp, bytes| {
                assert!(bytes.starts_with(b"{\"ok\":"));
                streamed_count += 1;
                true
            })
            .unwrap();
        assert!(outcome.matched);
        assert_eq!(outcome.committed_sequence, Some(7));
        assert_eq!(outcome.dropped_rows, 0);
        assert_eq!(streamed_count, 120);

        // Bounded helper also rejects payloads exceeding max_bytes.
        let big = vec![b'x'; 2048];
        let compressed = zstd::bulk::compress(&big, 1).unwrap();
        assert_eq!(
            crate::zstd_frame::decompress_bounded(&compressed, 1024).unwrap_err(),
            "ZSTD_PAYLOAD_TOO_LARGE"
        );
    }

    #[test]
    fn load_each_reports_dropped_rows_and_propagates_sqlite_errors() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_DB_FILE);
        let mut db = ScanCacheDb::open(&db_path).unwrap();
        db.flush_changes(
            11,
            "salt-err",
            Some(99),
            &[("codex\0good.jsonl".to_owned(), "1:1".to_owned(), b"{\"ok\":1}".to_vec())],
            &[],
            false,
        )
        .unwrap();

        // Inject a corrupt zstd blob row directly into file_cache.
        db.conn
            .execute(
                "INSERT INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, ?3)",
                params!["codex\0bad-zstd.jsonl", "1:2", b"not-a-zstd-frame".as_slice()],
            )
            .unwrap();
        // Inject a valid zstd row whose JSON is rejected by the visitor.
        let bad_json = zstd::bulk::compress(b"{broken-json", 1).unwrap();
        db.conn
            .execute(
                "INSERT INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, ?3)",
                params!["codex\0bad-json.jsonl", "1:3", bad_json.as_slice()],
            )
            .unwrap();

        let mut accepted = Vec::new();
        let outcome = db
            .load_each(11, "salt-err", |key, _stamp, raw| {
                if serde_json::from_slice::<serde_json::Value>(raw).is_ok() {
                    accepted.push(key);
                    true
                } else {
                    false
                }
            })
            .unwrap();
        assert!(outcome.matched);
        assert_eq!(accepted, vec!["codex\0good.jsonl"]);
        assert_eq!(outcome.dropped_rows, 2);

        // load_all clears committed_sequence when any row fails decompression.
        let (rows_all, seq_all, matched_all) = db.load_all(11, "salt-err").unwrap();
        assert!(matched_all);
        assert_eq!(seq_all, None);
        assert_eq!(rows_all.len(), 2);

        // Inject a SQLite column type mismatch (INTEGER in BLOB column) so r.get::<_, Vec<u8>>(2) fails mid-scan.
        db.conn
            .execute(
                "INSERT INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, 12345)",
                params!["codex\0bad-type.jsonl", "1:4"],
            )
            .unwrap();
        let err = db
            .load_each(11, "salt-err", |_k, _s, _b| true)
            .expect_err("SQLite iteration error must not be swallowed");
        assert_eq!(err, "SCAN_CACHE_READ_FAILED");
    }

    #[test]
    fn flush_changes_stream_skips_oversized_rows_and_clears_committed_sequence() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(SCAN_CACHE_DB_FILE);
        let mut db = ScanCacheDb::open(&db_path).unwrap();
        let keys = vec![
            "codex\0small.jsonl".to_owned(),
            "codex\0oversized.jsonl".to_owned(),
        ];
        let skipped = db
            .flush_changes_stream_with_limit(
                11,
                "salt-lim",
                Some(55),
                &keys,
                &[],
                true,
                64,
                |key, buf| {
                    if key.contains("small") {
                        buf.extend_from_slice(b"{\"ok\":1}");
                        Some(Ok("1:1".to_owned()))
                    } else {
                        buf.extend_from_slice(&vec![b'a'; 128]);
                        Some(Ok("1:2".to_owned()))
                    }
                },
            )
            .unwrap();
        assert_eq!(skipped, vec!["codex\0oversized.jsonl".to_owned()]);

        let (loaded, seq, matched) = db.load_all(11, "salt-lim").unwrap();
        assert!(matched);
        assert_eq!(seq, None, "committed_sequence must be cleared when any row was skipped");
        assert_eq!(loaded.len(), 1);
        assert!(loaded.contains_key("codex\0small.jsonl"));
        assert!(!loaded.contains_key("codex\0oversized.jsonl"));
    }
}
