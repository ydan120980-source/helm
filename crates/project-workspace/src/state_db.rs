//! Local SQLite persistence (`workspace_state.db`) for multi-agent project
//! collaboration: GitHub ETag sync cursors, PR facts, individual CI checks,
//! review threads, immutable closed-loop workspace events, commit-to-session
//! cost attribution, and governance run history.
//!
//! All data lives strictly under Helm's AppData directory (zero files written
//! inside target Git repositories). Display/board states are always derived
//! from these minimal facts rather than stored as brittle enums.

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub const WORKSPACE_STATE_DB_FILE: &str = "workspace_state.db";
const SCHEMA_VERSION: i64 = 1;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS repository_renames (
    old_full_name     TEXT PRIMARY KEY,
    current_full_name TEXT NOT NULL,
    detected_at       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scm_sync_state (
    repo_full_name TEXT PRIMARY KEY,
    etag           TEXT,
    last_sync_at   TEXT NOT NULL,
    last_error     TEXT
);

CREATE TABLE IF NOT EXISTS pr_facts (
    repo_full_name     TEXT NOT NULL,
    number             INTEGER NOT NULL,
    project_id         TEXT NOT NULL,
    title              TEXT NOT NULL,
    state              TEXT NOT NULL,
    is_draft           INTEGER NOT NULL DEFAULT 0,
    author             TEXT NOT NULL DEFAULT '',
    head_ref           TEXT NOT NULL,
    base_ref           TEXT NOT NULL,
    head_sha           TEXT NOT NULL DEFAULT '',
    review_decision    TEXT NOT NULL DEFAULT 'NONE',
    mergeable          TEXT NOT NULL DEFAULT 'UNKNOWN',
    merge_state_status TEXT NOT NULL DEFAULT 'UNKNOWN',
    additions          INTEGER NOT NULL DEFAULT 0,
    deletions          INTEGER NOT NULL DEFAULT 0,
    url                TEXT NOT NULL,
    body               TEXT NOT NULL DEFAULT '',
    semantic_hash      TEXT NOT NULL DEFAULT '',
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL,
    synced_at          TEXT NOT NULL,
    PRIMARY KEY (repo_full_name, number)
);
CREATE INDEX IF NOT EXISTS idx_pr_facts_project
    ON pr_facts (project_id, state, updated_at DESC);

CREATE TABLE IF NOT EXISTS pr_checks (
    repo_full_name TEXT NOT NULL,
    pr_number      INTEGER NOT NULL,
    name           TEXT NOT NULL,
    head_sha       TEXT NOT NULL DEFAULT '',
    status         TEXT NOT NULL,
    conclusion     TEXT NOT NULL DEFAULT '',
    details_url    TEXT NOT NULL DEFAULT '',
    summary        TEXT NOT NULL DEFAULT '',
    started_at     TEXT NOT NULL DEFAULT '',
    completed_at   TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (repo_full_name, pr_number, name, head_sha)
);

CREATE TABLE IF NOT EXISTS pr_review_threads (
    repo_full_name TEXT NOT NULL,
    pr_number      INTEGER NOT NULL,
    thread_id      TEXT NOT NULL,
    path           TEXT NOT NULL DEFAULT '',
    line           INTEGER,
    author         TEXT NOT NULL DEFAULT '',
    body           TEXT NOT NULL DEFAULT '',
    is_resolved    INTEGER NOT NULL DEFAULT 0,
    is_outdated    INTEGER NOT NULL DEFAULT 0,
    url            TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL DEFAULT '',
    updated_at     TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (repo_full_name, pr_number, thread_id)
);

CREATE TABLE IF NOT EXISTS workspace_events (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id   TEXT NOT NULL,
    worktree_id  TEXT NOT NULL DEFAULT '',
    branch       TEXT NOT NULL DEFAULT '',
    pr_number    INTEGER,
    kind         TEXT NOT NULL,
    severity     TEXT NOT NULL DEFAULT 'neutral',
    actor        TEXT NOT NULL DEFAULT '',
    title        TEXT NOT NULL,
    detail       TEXT NOT NULL DEFAULT '',
    ref_sha      TEXT NOT NULL DEFAULT '',
    tokens       INTEGER NOT NULL DEFAULT 0,
    cost_usd     REAL NOT NULL DEFAULT 0,
    dedupe_key   TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ws_events_scope
    ON workspace_events (project_id, branch, seq DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ws_events_dedupe
    ON workspace_events (project_id, dedupe_key) WHERE dedupe_key <> '';

CREATE TABLE IF NOT EXISTS commit_attribution (
    project_id   TEXT NOT NULL,
    sha          TEXT NOT NULL,
    branch       TEXT NOT NULL DEFAULT '',
    worktree_id  TEXT NOT NULL DEFAULT '',
    session_key  TEXT NOT NULL DEFAULT '',
    agent        TEXT NOT NULL DEFAULT '',
    model        TEXT NOT NULL DEFAULT '',
    tokens       INTEGER NOT NULL DEFAULT 0,
    cost_usd     REAL NOT NULL DEFAULT 0,
    confidence   TEXT NOT NULL DEFAULT 'window',
    computed_at  TEXT NOT NULL,
    PRIMARY KEY (project_id, sha)
);

CREATE TABLE IF NOT EXISTS governance_runs (
    run_id         TEXT PRIMARY KEY,
    project_id     TEXT NOT NULL,
    worktree_id    TEXT NOT NULL,
    branch         TEXT NOT NULL DEFAULT '',
    head_sha       TEXT NOT NULL DEFAULT '',
    tier           TEXT NOT NULL,
    overall_status TEXT NOT NULL,
    passed_count   INTEGER NOT NULL DEFAULT 0,
    failed_count   INTEGER NOT NULL DEFAULT 0,
    missing_count  INTEGER NOT NULL DEFAULT 0,
    duration_ms    INTEGER NOT NULL DEFAULT 0,
    summary_json   TEXT NOT NULL,
    finished_at    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_gov_runs_project
    ON governance_runs (project_id, worktree_id, finished_at DESC);
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScmSyncState {
    pub repo_full_name: String,
    pub etag: Option<String>,
    pub last_sync_at: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrFactRecord {
    pub repo_full_name: String,
    pub number: u64,
    pub project_id: String,
    pub title: String,
    pub state: String,
    pub is_draft: bool,
    pub author: String,
    pub head_ref: String,
    pub base_ref: String,
    pub head_sha: String,
    pub review_decision: String,
    pub mergeable: String,
    pub merge_state_status: String,
    pub additions: u64,
    pub deletions: u64,
    pub url: String,
    pub body: String,
    pub semantic_hash: String,
    pub created_at: String,
    pub updated_at: String,
    pub synced_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrCheckRecord {
    pub repo_full_name: String,
    pub pr_number: u64,
    pub name: String,
    pub head_sha: String,
    pub status: String,
    pub conclusion: String,
    pub details_url: String,
    pub summary: String,
    pub started_at: String,
    pub completed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrReviewThreadRecord {
    pub repo_full_name: String,
    pub pr_number: u64,
    pub thread_id: String,
    pub path: String,
    pub line: Option<u32>,
    pub author: String,
    pub body: String,
    pub is_resolved: bool,
    pub is_outdated: bool,
    pub url: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEventRecord {
    pub seq: i64,
    pub project_id: String,
    pub worktree_id: String,
    pub branch: String,
    pub pr_number: Option<u64>,
    pub kind: String,
    pub severity: String,
    pub actor: String,
    pub title: String,
    pub detail: String,
    pub ref_sha: String,
    pub tokens: u64,
    pub cost_usd: f64,
    pub dedupe_key: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewWorkspaceEvent {
    pub project_id: String,
    pub worktree_id: String,
    pub branch: String,
    pub pr_number: Option<u64>,
    pub kind: String,
    pub severity: String,
    pub actor: String,
    pub title: String,
    pub detail: String,
    pub ref_sha: String,
    pub tokens: u64,
    pub cost_usd: f64,
    pub dedupe_key: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommitAttributionRecord {
    pub project_id: String,
    pub sha: String,
    pub branch: String,
    pub worktree_id: String,
    pub session_key: String,
    pub agent: String,
    pub model: String,
    pub tokens: u64,
    pub cost_usd: f64,
    pub confidence: String,
    pub computed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GovernanceRunRecord {
    pub run_id: String,
    pub project_id: String,
    pub worktree_id: String,
    pub branch: String,
    pub head_sha: String,
    pub tier: String,
    pub overall_status: String,
    pub passed_count: u64,
    pub failed_count: u64,
    pub missing_count: u64,
    pub duration_ms: u64,
    pub summary_json: String,
    pub finished_at: String,
}

pub struct WorkspaceStateDb {
    conn: Connection,
}

fn check_schema_version_read_only(conn: &Connection) -> Result<(), String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| "WORKSPACE_STATE_SCHEMA_FAILED".to_owned())?;
    if let Some(raw) = existing {
        if let Ok(ver) = raw.parse::<i64>() {
            if ver > SCHEMA_VERSION {
                return Err("WORKSPACE_STATE_SCHEMA_NEWER".to_owned());
            }
        }
    }
    Ok(())
}

fn is_remote_or_network_path(path: &Path) -> bool {
    let raw_path = path.to_string_lossy();
    if raw_path.starts_with(r"\\?\UNC\") || raw_path.starts_with(r"\\?\unc\") {
        return true;
    }
    let clean = raw_path.strip_prefix(r"\\?\").unwrap_or(&raw_path);
    if clean.starts_with(r"\\") || clean.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_REMOTE: u32 = 4;
        let bytes = clean.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let root = format!("{}:\\", bytes[0] as char);
            let wide: Vec<u16> = std::ffi::OsStr::new(&root)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `wide` is NUL-terminated UTF-16 drive root (`X:\`).
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind == DRIVE_REMOTE {
                return true;
            }
        }
    }
    false
}

fn sqlite_journal_mode_for_path(path: &Path) -> &'static str {
    if is_remote_or_network_path(path) {
        "DELETE"
    } else {
        "WAL"
    }
}

impl WorkspaceStateDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| "WORKSPACE_STATE_OPEN_FAILED".to_owned())?;
        }
        let conn =
            Connection::open(path).map_err(|_| "WORKSPACE_STATE_OPEN_FAILED".to_owned())?;
        let journal_mode = sqlite_journal_mode_for_path(path);
        conn.execute_batch(&format!(
            "PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = {journal_mode};
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -4000;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA journal_size_limit = 33554432;"
        ))
        .map_err(|_| "WORKSPACE_STATE_SCHEMA_FAILED".to_owned())?;

        // Check schema_version first if meta table already exists, so we refuse newer DBs before DDL.
        let has_meta: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if has_meta {
            check_schema_version_read_only(&conn)?;
        }

        conn.execute_batch(SCHEMA_SQL)
            .map_err(|_| "WORKSPACE_STATE_SCHEMA_FAILED".to_owned())?;
        conn.execute(
            "INSERT OR IGNORE INTO meta(key, value) VALUES('schema_version', ?1)",
            [SCHEMA_VERSION.to_string()],
        )
        .map_err(|_| "WORKSPACE_STATE_SCHEMA_FAILED".to_owned())?;
        Ok(Self { conn })
    }

    pub fn open_read_only(path: &Path) -> Result<Option<Self>, String> {
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| "WORKSPACE_STATE_OPEN_FAILED".to_owned())?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
            .map_err(|_| "WORKSPACE_STATE_OPEN_FAILED".to_owned())?;
        check_schema_version_read_only(&conn)?;
        Ok(Some(Self { conn }))
    }

    pub fn record_repo_rename(
        &self,
        old_full_name: &str,
        current_full_name: &str,
        detected_at: &str,
    ) -> Result<(), String> {
        if old_full_name.eq_ignore_ascii_case(current_full_name) {
            return Ok(());
        }
        self.conn
            .execute(
                "INSERT INTO repository_renames (old_full_name, current_full_name, detected_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(old_full_name) DO UPDATE SET
                   current_full_name = excluded.current_full_name,
                   detected_at = excluded.detected_at",
                params![old_full_name, current_full_name, detected_at],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    pub fn resolve_repo_alias(&self, repo_full_name: &str) -> Result<String, String> {
        let resolved: Option<String> = self
            .conn
            .query_row(
                "SELECT current_full_name FROM repository_renames WHERE old_full_name = ?1",
                [repo_full_name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        Ok(resolved.unwrap_or_else(|| repo_full_name.to_owned()))
    }

    pub fn get_scm_sync_state(&self, repo_full_name: &str) -> Result<Option<ScmSyncState>, String> {
        self.conn
            .query_row(
                "SELECT repo_full_name, etag, last_sync_at, last_error
                 FROM scm_sync_state WHERE repo_full_name = ?1",
                [repo_full_name],
                |r| {
                    Ok(ScmSyncState {
                        repo_full_name: r.get(0)?,
                        etag: r.get(1)?,
                        last_sync_at: r.get(2)?,
                        last_error: r.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())
    }

    pub fn upsert_scm_sync_state(
        &self,
        repo_full_name: &str,
        etag: Option<&str>,
        last_sync_at: &str,
        last_error: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO scm_sync_state (repo_full_name, etag, last_sync_at, last_error)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(repo_full_name) DO UPDATE SET
                   etag = COALESCE(excluded.etag, scm_sync_state.etag),
                   last_sync_at = excluded.last_sync_at,
                   last_error = excluded.last_error",
                params![repo_full_name, etag, last_sync_at, last_error],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    /// Updates `last_sync_at` and clears `last_error` on a 304 Not Modified response,
    /// preserving the stored ETag and touching zero PR fact rows.
    pub fn touch_scm_sync_304(
        &self,
        repo_full_name: &str,
        etag: Option<&str>,
        synced_at: &str,
    ) -> Result<(), String> {
        self.upsert_scm_sync_state(repo_full_name, etag, synced_at, None)?;
        self.conn
            .execute(
                "UPDATE pr_facts SET synced_at = ?1 WHERE repo_full_name = ?2",
                params![synced_at, repo_full_name],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    /// Records a transient sync error WITHOUT clearing the previous ETag or existing PR facts.
    pub fn record_scm_sync_error(
        &self,
        repo_full_name: &str,
        error: &str,
        attempted_at: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO scm_sync_state (repo_full_name, etag, last_sync_at, last_error)
                 VALUES (?1, NULL, ?2, ?3)
                 ON CONFLICT(repo_full_name) DO UPDATE SET
                   last_error = excluded.last_error",
                params![repo_full_name, attempted_at, error],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    pub fn upsert_pr_snapshot(
        &mut self,
        prs: &[PrFactRecord],
        checks: &[PrCheckRecord],
        threads: &[PrReviewThreadRecord],
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;

        let mut touched_prs: HashSet<(String, u64)> = HashSet::new();
        {
            let mut pr_stmt = tx
                .prepare_cached(
                    "INSERT INTO pr_facts (
                        repo_full_name, number, project_id, title, state, is_draft, author,
                        head_ref, base_ref, head_sha, review_decision, mergeable, merge_state_status,
                        additions, deletions, url, body, semantic_hash, created_at, updated_at, synced_at
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                        ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21
                     )
                     ON CONFLICT(repo_full_name, number) DO UPDATE SET
                        project_id = excluded.project_id,
                        title = excluded.title,
                        state = excluded.state,
                        is_draft = excluded.is_draft,
                        author = excluded.author,
                        head_ref = excluded.head_ref,
                        base_ref = excluded.base_ref,
                        head_sha = excluded.head_sha,
                        review_decision = excluded.review_decision,
                        mergeable = excluded.mergeable,
                        merge_state_status = excluded.merge_state_status,
                        additions = excluded.additions,
                        deletions = excluded.deletions,
                        url = excluded.url,
                        body = excluded.body,
                        semantic_hash = excluded.semantic_hash,
                        created_at = excluded.created_at,
                        updated_at = excluded.updated_at,
                        synced_at = excluded.synced_at",
                )
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;

            for pr in prs {
                pr_stmt
                    .execute(params![
                        pr.repo_full_name,
                        pr.number as i64,
                        pr.project_id,
                        pr.title,
                        pr.state,
                        i64::from(pr.is_draft),
                        pr.author,
                        pr.head_ref,
                        pr.base_ref,
                        pr.head_sha,
                        pr.review_decision,
                        pr.mergeable,
                        pr.merge_state_status,
                        pr.additions as i64,
                        pr.deletions as i64,
                        pr.url,
                        pr.body,
                        pr.semantic_hash,
                        pr.created_at,
                        pr.updated_at,
                        pr.synced_at,
                    ])
                    .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
                touched_prs.insert((pr.repo_full_name.clone(), pr.number));
            }
        }

        if !touched_prs.is_empty() {
            let mut del_checks = tx
                .prepare_cached("DELETE FROM pr_checks WHERE repo_full_name = ?1 AND pr_number = ?2")
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            let mut del_threads = tx
                .prepare_cached(
                    "DELETE FROM pr_review_threads WHERE repo_full_name = ?1 AND pr_number = ?2",
                )
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            for (repo, num) in &touched_prs {
                del_checks
                    .execute(params![repo, *num as i64])
                    .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
                del_threads
                    .execute(params![repo, *num as i64])
                    .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            }
        }

        if !checks.is_empty() {
            let mut ck_stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO pr_checks (
                        repo_full_name, pr_number, name, head_sha, status, conclusion,
                        details_url, summary, started_at, completed_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            for ck in checks {
                ck_stmt
                    .execute(params![
                        ck.repo_full_name,
                        ck.pr_number as i64,
                        ck.name,
                        ck.head_sha,
                        ck.status,
                        ck.conclusion,
                        ck.details_url,
                        ck.summary,
                        ck.started_at,
                        ck.completed_at,
                    ])
                    .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            }
        }

        if !threads.is_empty() {
            let mut th_stmt = tx
                .prepare_cached(
                    "INSERT OR REPLACE INTO pr_review_threads (
                        repo_full_name, pr_number, thread_id, path, line, author, body,
                        is_resolved, is_outdated, url, created_at, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            for th in threads {
                th_stmt
                    .execute(params![
                        th.repo_full_name,
                        th.pr_number as i64,
                        th.thread_id,
                        th.path,
                        th.line.map(i64::from),
                        th.author,
                        th.body,
                        i64::from(th.is_resolved),
                        i64::from(th.is_outdated),
                        th.url,
                        th.created_at,
                        th.updated_at,
                    ])
                    .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            }
        }

        tx.commit()
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    fn map_pr_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PrFactRecord> {
        Ok(PrFactRecord {
            repo_full_name: r.get(0)?,
            number: r.get::<_, i64>(1)?.max(0) as u64,
            project_id: r.get(2)?,
            title: r.get(3)?,
            state: r.get(4)?,
            is_draft: r.get::<_, i64>(5)? != 0,
            author: r.get(6)?,
            head_ref: r.get(7)?,
            base_ref: r.get(8)?,
            head_sha: r.get(9)?,
            review_decision: r.get(10)?,
            mergeable: r.get(11)?,
            merge_state_status: r.get(12)?,
            additions: r.get::<_, i64>(13)?.max(0) as u64,
            deletions: r.get::<_, i64>(14)?.max(0) as u64,
            url: r.get(15)?,
            body: r.get(16)?,
            semantic_hash: r.get(17)?,
            created_at: r.get(18)?,
            updated_at: r.get(19)?,
            synced_at: r.get(20)?,
        })
    }

    pub fn list_pr_facts(
        &self,
        project_id: Option<&str>,
        repo_full_name: Option<&str>,
        state: Option<&str>,
    ) -> Result<Vec<PrFactRecord>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT repo_full_name, number, project_id, title, state, is_draft, author,
                        head_ref, base_ref, head_sha, review_decision, mergeable, merge_state_status,
                        additions, deletions, url, body, semantic_hash, created_at, updated_at, synced_at
                 FROM pr_facts
                 WHERE (?1 IS NULL OR project_id = ?1)
                   AND (?2 IS NULL OR repo_full_name = ?2)
                   AND (?3 IS NULL OR state = ?3)
                 ORDER BY updated_at DESC, number DESC
                 LIMIT 100",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(params![project_id, repo_full_name, state], Self::map_pr_row)
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn get_pr_fact(
        &self,
        repo_full_name: &str,
        pr_number: u64,
    ) -> Result<Option<PrFactRecord>, String> {
        self.conn
            .query_row(
                "SELECT repo_full_name, number, project_id, title, state, is_draft, author,
                        head_ref, base_ref, head_sha, review_decision, mergeable, merge_state_status,
                        additions, deletions, url, body, semantic_hash, created_at, updated_at, synced_at
                 FROM pr_facts
                 WHERE repo_full_name = ?1 AND number = ?2",
                params![repo_full_name, pr_number as i64],
                Self::map_pr_row,
            )
            .optional()
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())
    }

    fn map_check_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PrCheckRecord> {
        Ok(PrCheckRecord {
            repo_full_name: r.get(0)?,
            pr_number: r.get::<_, i64>(1)?.max(0) as u64,
            name: r.get(2)?,
            head_sha: r.get(3)?,
            status: r.get(4)?,
            conclusion: r.get(5)?,
            details_url: r.get(6)?,
            summary: r.get(7)?,
            started_at: r.get(8)?,
            completed_at: r.get(9)?,
        })
    }

    pub fn list_pr_checks(
        &self,
        repo_full_name: &str,
        pr_number: u64,
    ) -> Result<Vec<PrCheckRecord>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT repo_full_name, pr_number, name, head_sha, status, conclusion,
                        details_url, summary, started_at, completed_at
                 FROM pr_checks
                 WHERE repo_full_name = ?1 AND pr_number = ?2
                 ORDER BY
                   CASE WHEN conclusion IN ('FAILURE', 'ERROR', 'TIMED_OUT', 'ACTION_REQUIRED') THEN 0
                        WHEN status IN ('IN_PROGRESS', 'QUEUED', 'PENDING') THEN 1
                        ELSE 2 END,
                   name ASC",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(params![repo_full_name, pr_number as i64], Self::map_check_row)
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn list_pr_checks_for_repo(
        &self,
        repo_full_name: &str,
    ) -> Result<Vec<PrCheckRecord>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT repo_full_name, pr_number, name, head_sha, status, conclusion,
                        details_url, summary, started_at, completed_at
                 FROM pr_checks
                 WHERE repo_full_name = ?1
                 ORDER BY pr_number DESC, name ASC",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map([repo_full_name], Self::map_check_row)
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    fn map_thread_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PrReviewThreadRecord> {
        Ok(PrReviewThreadRecord {
            repo_full_name: r.get(0)?,
            pr_number: r.get::<_, i64>(1)?.max(0) as u64,
            thread_id: r.get(2)?,
            path: r.get(3)?,
            line: r.get::<_, Option<i64>>(4)?.and_then(|v| u32::try_from(v).ok()),
            author: r.get(5)?,
            body: r.get(6)?,
            is_resolved: r.get::<_, i64>(7)? != 0,
            is_outdated: r.get::<_, i64>(8)? != 0,
            url: r.get(9)?,
            created_at: r.get(10)?,
            updated_at: r.get(11)?,
        })
    }

    pub fn list_pr_review_threads(
        &self,
        repo_full_name: &str,
        pr_number: u64,
    ) -> Result<Vec<PrReviewThreadRecord>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT repo_full_name, pr_number, thread_id, path, line, author, body,
                        is_resolved, is_outdated, url, created_at, updated_at
                 FROM pr_review_threads
                 WHERE repo_full_name = ?1 AND pr_number = ?2
                 ORDER BY is_resolved ASC, updated_at DESC, thread_id ASC",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(
                params![repo_full_name, pr_number as i64],
                Self::map_thread_row,
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn list_pr_review_threads_for_repo(
        &self,
        repo_full_name: &str,
    ) -> Result<Vec<PrReviewThreadRecord>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT repo_full_name, pr_number, thread_id, path, line, author, body,
                        is_resolved, is_outdated, url, created_at, updated_at
                 FROM pr_review_threads
                 WHERE repo_full_name = ?1
                 ORDER BY pr_number DESC, is_resolved ASC, updated_at DESC",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map([repo_full_name], Self::map_thread_row)
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn append_event(&self, event: &NewWorkspaceEvent) -> Result<bool, String> {
        let changed = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO workspace_events (
                    project_id, worktree_id, branch, pr_number, kind, severity, actor,
                    title, detail, ref_sha, tokens, cost_usd, dedupe_key, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    event.project_id,
                    event.worktree_id,
                    event.branch,
                    event.pr_number.map(|n| n as i64),
                    event.kind,
                    event.severity,
                    event.actor,
                    event.title,
                    event.detail,
                    event.ref_sha,
                    event.tokens as i64,
                    event.cost_usd,
                    event.dedupe_key,
                    event.created_at,
                ],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(changed > 0)
    }

    pub fn list_events(
        &self,
        project_id: &str,
        worktree_id: Option<&str>,
        branch: Option<&str>,
        pr_number: Option<u64>,
        limit: usize,
    ) -> Result<Vec<WorkspaceEventRecord>, String> {
        let cap = limit.clamp(1, 300) as i64;
        let wt_filter = worktree_id.map(str::trim).filter(|s| !s.is_empty());
        let br_filter = branch.map(str::trim).filter(|s| !s.is_empty());
        let pr_filter = pr_number.map(|n| n as i64);
        let has_scope_filter = wt_filter.is_some() || br_filter.is_some() || pr_filter.is_some();

        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT seq, project_id, worktree_id, branch, pr_number, kind, severity, actor,
                        title, detail, ref_sha, tokens, cost_usd, dedupe_key, created_at
                 FROM workspace_events
                 WHERE project_id = ?1
                   AND (
                     ?2 = 0
                     OR (?3 IS NOT NULL AND worktree_id = ?3)
                     OR (?4 IS NOT NULL AND branch = ?4)
                     OR (?5 IS NOT NULL AND pr_number = ?5)
                   )
                 ORDER BY seq DESC
                 LIMIT ?6",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(
                params![
                    project_id,
                    i64::from(has_scope_filter),
                    wt_filter,
                    br_filter,
                    pr_filter,
                    cap
                ],
                |r| {
                    Ok(WorkspaceEventRecord {
                        seq: r.get(0)?,
                        project_id: r.get(1)?,
                        worktree_id: r.get(2)?,
                        branch: r.get(3)?,
                        pr_number: r.get::<_, Option<i64>>(4)?.and_then(|v| u64::try_from(v).ok()),
                        kind: r.get(5)?,
                        severity: r.get(6)?,
                        actor: r.get(7)?,
                        title: r.get(8)?,
                        detail: r.get(9)?,
                        ref_sha: r.get(10)?,
                        tokens: r.get::<_, i64>(11)?.max(0) as u64,
                        cost_usd: r.get(12)?,
                        dedupe_key: r.get(13)?,
                        created_at: r.get(14)?,
                    })
                },
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn latest_event_seq(&self, project_id: Option<&str>) -> Result<i64, String> {
        let seq: i64 = match project_id {
            Some(pid) => self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) FROM workspace_events WHERE project_id = ?1",
                    [pid],
                    |r| r.get(0),
                )
                .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?,
            None => self
                .conn
                .query_row("SELECT COALESCE(MAX(seq), 0) FROM workspace_events", [], |r| {
                    r.get(0)
                })
                .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?,
        };
        Ok(seq)
    }

    pub fn upsert_commit_attributions(
        &mut self,
        rows: &[CommitAttributionRecord],
    ) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction()
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO commit_attribution (
                        project_id, sha, branch, worktree_id, session_key, agent, model,
                        tokens, cost_usd, confidence, computed_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                     ON CONFLICT(project_id, sha) DO UPDATE SET
                        branch = excluded.branch,
                        worktree_id = excluded.worktree_id,
                        session_key = excluded.session_key,
                        agent = excluded.agent,
                        model = excluded.model,
                        tokens = excluded.tokens,
                        cost_usd = excluded.cost_usd,
                        confidence = excluded.confidence,
                        computed_at = excluded.computed_at",
                )
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            for row in rows {
                stmt.execute(params![
                    row.project_id,
                    row.sha,
                    row.branch,
                    row.worktree_id,
                    row.session_key,
                    row.agent,
                    row.model,
                    row.tokens as i64,
                    row.cost_usd,
                    row.confidence,
                    row.computed_at,
                ])
                .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
            }
        }
        tx.commit()
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    pub fn list_commit_attributions(
        &self,
        project_id: &str,
        branch: Option<&str>,
        worktree_id: Option<&str>,
    ) -> Result<Vec<CommitAttributionRecord>, String> {
        let br = branch.map(str::trim).filter(|s| !s.is_empty());
        let wt = worktree_id.map(str::trim).filter(|s| !s.is_empty());
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT project_id, sha, branch, worktree_id, session_key, agent, model,
                        tokens, cost_usd, confidence, computed_at
                 FROM commit_attribution
                 WHERE project_id = ?1
                   AND (?2 IS NULL OR branch = ?2)
                   AND (?3 IS NULL OR worktree_id = ?3)
                 ORDER BY computed_at DESC, sha ASC
                 LIMIT 200",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(params![project_id, br, wt], |r| {
                Ok(CommitAttributionRecord {
                    project_id: r.get(0)?,
                    sha: r.get(1)?,
                    branch: r.get(2)?,
                    worktree_id: r.get(3)?,
                    session_key: r.get(4)?,
                    agent: r.get(5)?,
                    model: r.get(6)?,
                    tokens: r.get::<_, i64>(7)?.max(0) as u64,
                    cost_usd: r.get(8)?,
                    confidence: r.get(9)?,
                    computed_at: r.get(10)?,
                })
            })
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }

    pub fn record_governance_run(&self, run: &GovernanceRunRecord) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO governance_runs (
                    run_id, project_id, worktree_id, branch, head_sha, tier, overall_status,
                    passed_count, failed_count, missing_count, duration_ms, summary_json, finished_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    run.run_id,
                    run.project_id,
                    run.worktree_id,
                    run.branch,
                    run.head_sha,
                    run.tier,
                    run.overall_status,
                    run.passed_count as i64,
                    run.failed_count as i64,
                    run.missing_count as i64,
                    run.duration_ms as i64,
                    run.summary_json,
                    run.finished_at,
                ],
            )
            .map_err(|_| "WORKSPACE_STATE_WRITE_FAILED".to_owned())?;
        Ok(())
    }

    pub fn list_governance_runs(
        &self,
        project_id: &str,
        worktree_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<GovernanceRunRecord>, String> {
        let cap = limit.clamp(1, 200) as i64;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT run_id, project_id, worktree_id, branch, head_sha, tier, overall_status,
                        passed_count, failed_count, missing_count, duration_ms, summary_json, finished_at
                 FROM governance_runs
                 WHERE project_id = ?1 AND (?2 IS NULL OR worktree_id = ?2)
                 ORDER BY finished_at DESC
                 LIMIT ?3",
            )
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let rows = stmt
            .query_map(params![project_id, worktree_id, cap], |r| {
                Ok(GovernanceRunRecord {
                    run_id: r.get(0)?,
                    project_id: r.get(1)?,
                    worktree_id: r.get(2)?,
                    branch: r.get(3)?,
                    head_sha: r.get(4)?,
                    tier: r.get(5)?,
                    overall_status: r.get(6)?,
                    passed_count: r.get::<_, i64>(7)?.max(0) as u64,
                    failed_count: r.get::<_, i64>(8)?.max(0) as u64,
                    missing_count: r.get::<_, i64>(9)?.max(0) as u64,
                    duration_ms: r.get::<_, i64>(10)?.max(0) as u64,
                    summary_json: r.get(11)?,
                    finished_at: r.get(12)?,
                })
            })
            .map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| "WORKSPACE_STATE_READ_FAILED".to_owned())?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn migration_is_idempotent_sets_wal_limits_and_refuses_newer_schema() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(WORKSPACE_STATE_DB_FILE);

        {
            let db = WorkspaceStateDb::open(&path).unwrap();
            let mode: String = db
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert!(mode.eq_ignore_ascii_case("wal"));
            let limit: i64 = db
                .conn
                .query_row("PRAGMA journal_size_limit", [], |r| r.get(0))
                .unwrap();
            assert_eq!(limit, 33_554_432);
        }
        // Re-open must succeed idempotently.
        {
            let db = WorkspaceStateDb::open(&path).unwrap();
            db.conn
                .execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', '99')",
                    [],
                )
                .unwrap();
        }
        assert_eq!(
            WorkspaceStateDb::open(&path).err().as_deref(),
            Some("WORKSPACE_STATE_SCHEMA_NEWER")
        );
        assert_eq!(
            WorkspaceStateDb::open_read_only(&path).err().as_deref(),
            Some("WORKSPACE_STATE_SCHEMA_NEWER")
        );
    }

    #[test]
    fn pr_snapshot_sync_error_isolation_and_event_dedupe_work() {
        let dir = tempdir().unwrap();
        let path = dir.path().join(WORKSPACE_STATE_DB_FILE);
        let mut db = WorkspaceStateDb::open(&path).unwrap();

        let pr = PrFactRecord {
            repo_full_name: "org/helm".to_owned(),
            number: 481,
            project_id: "proj-1".to_owned(),
            title: "Fix gate".to_owned(),
            state: "OPEN".to_owned(),
            is_draft: false,
            author: "alice".to_owned(),
            head_ref: "feat/agent-handoff".to_owned(),
            base_ref: "main".to_owned(),
            head_sha: "abc1234".to_owned(),
            review_decision: "REVIEW_REQUIRED".to_owned(),
            mergeable: "MERGEABLE".to_owned(),
            merge_state_status: "UNSTABLE".to_owned(),
            additions: 120,
            deletions: 14,
            url: "https://github.com/org/helm/pull/481".to_owned(),
            body: String::new(),
            semantic_hash: "h1".to_owned(),
            created_at: "2026-12-09T01:00:00Z".to_owned(),
            updated_at: "2026-12-09T02:00:00Z".to_owned(),
            synced_at: "2026-12-09T02:01:00Z".to_owned(),
        };
        let ck = PrCheckRecord {
            repo_full_name: "org/helm".to_owned(),
            pr_number: 481,
            name: "ui-tests".to_owned(),
            head_sha: "abc1234".to_owned(),
            status: "COMPLETED".to_owned(),
            conclusion: "FAILURE".to_owned(),
            details_url: "https://github.com/org/helm/runs/1".to_owned(),
            summary: "1 test failed".to_owned(),
            started_at: "2026-12-09T02:00:00Z".to_owned(),
            completed_at: "2026-12-09T02:00:45Z".to_owned(),
        };
        let th = PrReviewThreadRecord {
            repo_full_name: "org/helm".to_owned(),
            pr_number: 481,
            thread_id: "th-1".to_owned(),
            path: "ui/src/pages/projects/index.tsx".to_owned(),
            line: Some(88),
            author: "reviewer".to_owned(),
            body: "Check narrow viewport".to_owned(),
            is_resolved: false,
            is_outdated: false,
            url: "https://github.com/org/helm/pull/481#discussion_r1".to_owned(),
            created_at: "2026-12-09T02:00:10Z".to_owned(),
            updated_at: "2026-12-09T02:00:10Z".to_owned(),
        };

        db.upsert_scm_sync_state("org/helm", Some("\"etag-1\""), "2026-12-09T02:01:00Z", None)
            .unwrap();
        db.upsert_pr_snapshot(&[pr], &[ck], &[th]).unwrap();

        // Recording a sync error must preserve existing ETag and existing PR facts.
        db.record_scm_sync_error("org/helm", "rate limited", "2026-12-09T02:02:00Z")
            .unwrap();
        let sync = db.get_scm_sync_state("org/helm").unwrap().unwrap();
        assert_eq!(sync.etag.as_deref(), Some("\"etag-1\""));
        assert_eq!(sync.last_error.as_deref(), Some("rate limited"));
        assert_eq!(
            db.list_pr_facts(Some("proj-1"), None, None).unwrap().len(),
            1
        );
        assert_eq!(db.list_pr_checks("org/helm", 481).unwrap().len(), 1);
        assert_eq!(db.list_pr_review_threads("org/helm", 481).unwrap().len(), 1);

        // Event dedupe_key prevents duplicate event insertion.
        let ev = NewWorkspaceEvent {
            project_id: "proj-1".to_owned(),
            worktree_id: "wt-1".to_owned(),
            branch: "feat/agent-handoff".to_owned(),
            pr_number: Some(481),
            kind: "ci_failed".to_owned(),
            severity: "error".to_owned(),
            actor: "GitHub CI".to_owned(),
            title: "CI 检查失败：ui-tests".to_owned(),
            detail: "1 test failed".to_owned(),
            ref_sha: "abc1234".to_owned(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: "pr:481:ci_failed:abc1234:ui-tests".to_owned(),
            created_at: "2026-12-09T02:01:00Z".to_owned(),
        };
        assert!(db.append_event(&ev).unwrap());
        assert!(!db.append_event(&ev).unwrap());
        assert_eq!(
            db.list_events("proj-1", None, Some("feat/agent-handoff"), Some(481), 20)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn sqlite_journal_mode_uses_delete_for_unc_paths() {
        assert_eq!(
            sqlite_journal_mode_for_path(Path::new(r"\\fileserver\share\helm\workspace.sqlite")),
            "DELETE"
        );
        assert_eq!(
            sqlite_journal_mode_for_path(Path::new(r"\\?\UNC\fileserver\share\helm\workspace.sqlite")),
            "DELETE"
        );
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            sqlite_journal_mode_for_path(&tmp.path().join("workspace.sqlite")),
            "WAL"
        );
    }
}
