//! Lightweight SQLite time-series store (`quota_history.db`) for provider quota
//! window burn-rate sampling (`agent_limit_readings`).
//!
//! Uses a clustered `WITHOUT ROWID` primary key `(account_id, window_id, read_at_ms)`,
//! deduplicates unchanged samples within 60 seconds, enforces a 90-day rolling
//! retention window, bounds WAL growth, and refuses to open newer schemas.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

pub const QUOTA_HISTORY_DB_FILE: &str = "quota_history.db";
const SCHEMA_VERSION: i64 = 1;
const DEDUPE_WINDOW_MS: i64 = 60_000;
const RETENTION_WINDOW_MS: i64 = 90 * 24 * 60 * 60 * 1000;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_limit_readings (
    account_id       TEXT    NOT NULL CHECK (trim(account_id) <> ''),
    provider         TEXT    NOT NULL,
    window_id        TEXT    NOT NULL CHECK (trim(window_id) <> ''),
    label            TEXT    NOT NULL DEFAULT '',
    duration_minutes INTEGER NOT NULL DEFAULT 0,
    used_percent     REAL    NOT NULL,
    resets_at_ms     INTEGER,
    read_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (account_id, window_id, read_at_ms)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_limit_readings_at
    ON agent_limit_readings (read_at_ms);
"#;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaLimitReading {
    pub account_id: String,
    pub provider: String,
    pub window_id: String,
    pub label: String,
    pub duration_minutes: i64,
    pub used_percent: f64,
    pub resets_at_ms: Option<i64>,
    pub read_at_ms: i64,
}

pub struct QuotaHistoryDb {
    conn: Connection,
    last_prune_ms: i64,
}

impl QuotaHistoryDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| "QUOTA_HISTORY_OPEN_FAILED".to_owned())?;
        }
        let conn = Connection::open(path).map_err(|_| "QUOTA_HISTORY_OPEN_FAILED".to_owned())?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")
            .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?;

        // Check schema_version read-only BEFORE running DDL so a newer schema is never altered.
        let has_meta: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
                [],
                |_| Ok(true),
            )
            .optional()
            .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?
            .unwrap_or(false);
        if has_meta {
            let existing_schema: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?;
            if let Some(raw) = existing_schema {
                if let Ok(ver) = raw.parse::<i64>() {
                    if ver > SCHEMA_VERSION {
                        return Err("QUOTA_HISTORY_SCHEMA_NEWER".to_owned());
                    }
                }
            }
        }

        let journal_mode = crate::fs_safe::sqlite_journal_mode_for_path(path);
        conn.execute_batch(&format!(
            "PRAGMA journal_mode = {journal_mode};
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA journal_size_limit = 16777216;"
        ))
        .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?;

        conn.execute_batch(SCHEMA_SQL)
            .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?;

        conn.execute(
            "INSERT OR IGNORE INTO meta(key, value) VALUES('schema_version', ?1)",
            [SCHEMA_VERSION.to_string()],
        )
        .map_err(|_| "QUOTA_HISTORY_SCHEMA_FAILED".to_owned())?;

        Ok(Self {
            conn,
            last_prune_ms: 0,
        })
    }

    /// Records deduplicated quota samples and prunes rows older than 90 days relative to `now_ms`.
    /// Returns the number of rows newly inserted.
    pub fn record_samples(
        &mut self,
        samples: &[QuotaLimitReading],
        now_ms: i64,
    ) -> Result<usize, String> {
        if samples.is_empty() {
            return Ok(0);
        }
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
        let mut inserted = 0usize;
        {
            let mut latest_stmt = tx
                .prepare_cached(
                    "SELECT read_at_ms, used_percent
                     FROM agent_limit_readings
                     WHERE account_id = ?1 AND window_id = ?2
                     ORDER BY read_at_ms DESC
                     LIMIT 1",
                )
                .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
            let mut insert_stmt = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO agent_limit_readings
                     (account_id, provider, window_id, label, duration_minutes, used_percent, resets_at_ms, read_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;

            for sample in samples {
                let account_id = sample.account_id.trim();
                let window_id = sample.window_id.trim();
                if account_id.is_empty() || window_id.is_empty() || !sample.used_percent.is_finite()
                {
                    continue;
                }
                let used = sample.used_percent.clamp(0.0, 100.0);
                let prev: Option<(i64, f64)> = latest_stmt
                    .query_row(params![account_id, window_id], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
                    })
                    .optional()
                    .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
                if let Some((prev_ts, prev_used)) = prev {
                    if sample.read_at_ms.saturating_sub(prev_ts).abs() < DEDUPE_WINDOW_MS
                        && (prev_used - used).abs() < 0.01
                    {
                        continue;
                    }
                }
                let changed = insert_stmt
                    .execute(params![
                        account_id,
                        sample.provider.trim(),
                        window_id,
                        sample.label.trim(),
                        sample.duration_minutes.max(0),
                        used,
                        sample.resets_at_ms,
                        sample.read_at_ms,
                    ])
                    .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
                inserted += changed;
            }
        }
        const PRUNE_INTERVAL_MS: i64 = 3_600_000;
        let should_prune = self.last_prune_ms == 0
            || now_ms.saturating_sub(self.last_prune_ms).abs() >= PRUNE_INTERVAL_MS;
        if should_prune {
            let cutoff = now_ms.saturating_sub(RETENTION_WINDOW_MS);
            tx.execute(
                "DELETE FROM agent_limit_readings WHERE read_at_ms < ?1",
                [cutoff],
            )
            .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
        }
        tx.commit()
            .map_err(|_| "QUOTA_HISTORY_WRITE_FAILED".to_owned())?;
        if should_prune {
            self.last_prune_ms = now_ms;
        }
        Ok(inserted)
    }

    pub fn query_recent(
        &self,
        account_id: Option<&str>,
        since_ms: i64,
        limit: usize,
    ) -> Result<Vec<QuotaLimitReading>, String> {
        let cap = limit.clamp(1, 5000) as i64;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuotaLimitReading> {
            Ok(QuotaLimitReading {
                account_id: r.get(0)?,
                provider: r.get(1)?,
                window_id: r.get(2)?,
                label: r.get(3)?,
                duration_minutes: r.get(4)?,
                used_percent: r.get(5)?,
                resets_at_ms: r.get(6)?,
                read_at_ms: r.get(7)?,
            })
        };
        let mut out = Vec::new();
        if let Some(acc) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT account_id, provider, window_id, label, duration_minutes, used_percent, resets_at_ms, read_at_ms
                     FROM agent_limit_readings
                     WHERE account_id = ?1 AND read_at_ms >= ?2
                     ORDER BY read_at_ms DESC
                     LIMIT ?3",
                )
                .map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?;
            let rows = stmt
                .query_map(params![acc, since_ms, cap], map_row)
                .map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?;
            for row in rows {
                out.push(row.map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare_cached(
                    "SELECT account_id, provider, window_id, label, duration_minutes, used_percent, resets_at_ms, read_at_ms
                     FROM agent_limit_readings
                     WHERE read_at_ms >= ?1
                     ORDER BY read_at_ms DESC
                     LIMIT ?2",
                )
                .map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?;
            let rows = stmt
                .query_map(params![since_ms, cap], map_row)
                .map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?;
            for row in rows {
                out.push(row.map_err(|_| "QUOTA_HISTORY_READ_FAILED".to_owned())?);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample(ts: i64, used: f64) -> QuotaLimitReading {
        QuotaLimitReading {
            account_id: "acc-1".to_owned(),
            provider: "claude".to_owned(),
            window_id: "default/5h".to_owned(),
            label: "5 小时".to_owned(),
            duration_minutes: 300,
            used_percent: used,
            resets_at_ms: Some(ts + 3_600_000),
            read_at_ms: ts,
        }
    }

    #[test]
    fn dedupes_unchanged_samples_within_60s_and_prunes_older_than_90_days() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(QUOTA_HISTORY_DB_FILE);
        let mut db = QuotaHistoryDb::open(&db_path).unwrap();

        let base = 1_780_000_000_000i64;
        let old = base - RETENTION_WINDOW_MS - 10_000;
        assert_eq!(db.record_samples(&[sample(old, 12.0)], old).unwrap(), 1);

        // First fresh sample inserts; unchanged sample 30s later is skipped; changed sample 40s later inserts.
        assert_eq!(db.record_samples(&[sample(base, 25.0)], base).unwrap(), 1);
        assert_eq!(
            db.record_samples(&[sample(base + 30_000, 25.0)], base + 30_000)
                .unwrap(),
            0
        );
        assert_eq!(
            db.record_samples(&[sample(base + 40_000, 31.0)], base + 40_000)
                .unwrap(),
            1
        );
        // Unchanged sample 65s after previous inserts because it passed the 60s dedupe window.
        assert_eq!(
            db.record_samples(&[sample(base + 105_000, 31.0)], base + 105_000)
                .unwrap(),
            1
        );

        let rows = db.query_recent(Some("acc-1"), 0, 50).unwrap();
        assert_eq!(rows.len(), 3, "old sample >90d must be pruned and 30s dupe skipped");
        assert_eq!(rows[0].read_at_ms, base + 105_000);
        assert_eq!(rows[2].read_at_ms, base);
    }

    #[test]
    fn refuses_newer_schema_version_read_only() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(QUOTA_HISTORY_DB_FILE);
        {
            let db = QuotaHistoryDb::open(&db_path).unwrap();
            db.conn
                .execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', '99')",
                    [],
                )
                .unwrap();
        }
        assert_eq!(
            QuotaHistoryDb::open(&db_path).err().as_deref(),
            Some("QUOTA_HISTORY_SCHEMA_NEWER")
        );
    }
}
