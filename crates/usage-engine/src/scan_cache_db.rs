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
const MAX_DECOMPRESSED_ROW: usize = 64 * 1024 * 1024;

pub struct ScanCacheDb {
    conn: Connection,
}

impl ScanCacheDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match Self::open_once(path) {
            Ok(db) => Ok(db),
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
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 3000;
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS file_cache (
                 cache_key TEXT PRIMARY KEY,
                 stamp TEXT NOT NULL,
                 payload BLOB NOT NULL
             );",
        )
        .map_err(|_| "SCAN_CACHE_SCHEMA_FAILED".to_owned())?;
        Ok(Self { conn })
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

    /// Loads all cached file payloads if `version` and `salt` match.
    /// Returns `(entries, committed_sequence, matched)`. When `matched` is false,
    /// the caller must reset `file_cache` before writing new rows so stale rows never leak.
    pub fn load_all(
        &self,
        expected_version: u32,
        expected_salt: &str,
    ) -> Result<(HashMap<String, (String, Vec<u8>)>, Option<i64>, bool), String> {
        let ver_ok = self
            .meta_get("version")
            .and_then(|v| v.parse::<u32>().ok())
            == Some(expected_version);
        let salt_ok = self.meta_get("salt").as_deref() == Some(expected_salt);
        if !ver_ok || !salt_ok {
            return Ok((HashMap::new(), None, false));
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
        let mut out = HashMap::new();
        for row in rows.flatten() {
            let (key, stamp, blob) = row;
            if let Ok(decoded) = zstd::bulk::decompress(&blob, MAX_DECOMPRESSED_ROW) {
                out.insert(key, (stamp, decoded));
            }
        }
        Ok((out, committed_seq, true))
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
        if let Some(seq) = committed_seq {
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('committed_sequence', ?1)",
                [seq.to_string()],
            )
            .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        } else {
            tx.execute("DELETE FROM meta WHERE key = 'committed_sequence'", [])
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
        }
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
        if !upserts.is_empty() {
            let mut ins_stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, ?3)",
                )
                .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            for (key, stamp, raw_json) in upserts {
                let compressed = zstd::bulk::compress(raw_json, 1)
                    .map_err(|_| "SCAN_CACHE_COMPRESS_FAILED".to_owned())?;
                ins_stmt
                    .execute(params![key, stamp, compressed])
                    .map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
            }
        }
        tx.commit().map_err(|_| "SCAN_CACHE_WRITE_FAILED".to_owned())?;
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
}
