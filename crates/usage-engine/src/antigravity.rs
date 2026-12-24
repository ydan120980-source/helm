// Antigravity (Google) local conversations: usage from PLANNER_RESPONSE rows,
// models from the conversation database's gen_metadata (field 1.19 only), the
// working directory and title from conversation_summaries.
use crate::normalize::{normalize, number};
use crate::parsed::Parsed;
use crate::pathx as path;
use crate::policy::{mtime_ms, Audit};
use crate::sessions::{observe, with_subagent};
use crate::sqlite_memory::{query, read_database};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const FULL: &str = "transcript_full.jsonl";
const PLAIN: &str = "transcript.jsonl";

pub struct Located {
    pub id: String,
    pub product: String,
    pub database: String,
    pub summaries: String,
}

pub fn locate(file: &str) -> Located {
    let conversation = path::dirname(&path::dirname(&path::dirname(file)));
    let product = path::dirname(&path::dirname(&conversation));
    let id = path::basename(&conversation);
    Located {
        database: path::join(&[&product, "conversations", &format!("{id}.db")]),
        summaries: path::join(&[&product, "conversation_summaries.db"]),
        id,
        product: path::basename(&product),
    }
}

pub fn canonical(files: &[String]) -> Vec<String> {
    files
        .iter()
        .filter(|file| !(path::basename(file) == PLAIN && files.contains(&path::join(&[&path::dirname(file), FULL]))))
        .cloned()
        .collect()
}

pub fn allowed(file: &str) -> bool {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    parts.len() >= 5
        && (parts[parts.len() - 1] == FULL || parts[parts.len() - 1] == PLAIN)
        && parts[parts.len() - 2] == "logs"
        && parts[parts.len() - 3] == ".system_generated"
        && parts[parts.len() - 5] == "brain"
}

pub fn companions(file: &str) -> Vec<String> {
    let located = locate(file);
    // Only include the per-conversation `{id}.db` in per-file stamps. The global
    // `conversation_summaries.db` is tracked once at the agent index level so updating
    // a new conversation never invalidates every historical transcript's cache entry.
    vec![located.database]
}

pub fn summaries_paths(selected_roots: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(Value::Array(roots)) = selected_roots.get("antigravity") {
        for root in roots.iter().filter_map(|v| v.as_str()) {
            let product = if path::basename(root) == "brain" {
                path::dirname(root)
            } else {
                root.to_owned()
            };
            let db = path::join(&[&product, "conversation_summaries.db"]);
            if seen.insert(db.clone()) {
                out.push(db);
            }
        }
    }
    out
}

pub fn summaries_stamps(selected_roots: &Value) -> Vec<Option<String>> {
    summaries_paths(selected_roots)
        .into_iter()
        .map(|p| summaries_stamp(&p))
        .collect()
}

pub fn apply_summaries_to_sessions(
    selected_roots: &Value,
    audit: &mut Audit,
    seen_sessions: &mut serde_json::Map<String, Value>,
) {
    if seen_sessions.is_empty() {
        return;
    }
    let mut combined: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    for db_path in summaries_paths(selected_roots) {
        let Some(entries) = load_summaries_map(&db_path, audit) else {
            continue;
        };
        for (cid, (uris, title)) in entries {
            let cwd = uris
                .as_deref()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .and_then(|value| resolve_workspace_uris(value.as_array()?));
            combined.insert(cid, (cwd, title));
        }
    }
    if combined.is_empty() {
        return;
    }
    for session in seen_sessions.values_mut() {
        let Some(id) = session.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some((cwd, title)) = combined.get(id) else {
            continue;
        };
        if let Some(ref c) = cwd {
            if let Some(clean_cwd) = crate::sessions::directory(Some(&json!(c))) {
                session["cwd"] = json!(clean_cwd);
            }
        }
        if let Some(ref t) = title {
            if let Some(clean_title) = crate::sessions::title(Some(&json!(t))) {
                session["title"] = json!(clean_title);
            }
        }
    }
}

pub enum Field {
    Varint(f64),
    Bytes(Vec<u8>),
}

// Protocol buffer wire format: field number -> values. Malformed input throws.
pub fn message(bytes: &[u8]) -> Result<HashMap<u64, Vec<Field>>, String> {
    let invalid = || "ANTIGRAVITY_METADATA_INVALID".to_string();
    let mut fields: HashMap<u64, Vec<Field>> = HashMap::new();
    let mut i = 0usize;
    let varint = |i: &mut usize| -> Result<f64, String> {
        let mut value = 0f64;
        let mut scale = 1f64;
        for _ in 0..10 {
            if *i >= bytes.len() {
                return Err(invalid());
            }
            let byte = bytes[*i];
            *i += 1;
            value += (byte & 127) as f64 * scale;
            if byte & 128 == 0 {
                return Ok(value);
            }
            scale *= 128.0;
        }
        Err(invalid())
    };
    while i < bytes.len() {
        let key = varint(&mut i)?;
        let field = (key / 8.0).floor() as u64;
        let wire = (key % 8.0) as u64;
        let value = match wire {
            0 => Field::Varint(varint(&mut i)?),
            2 => {
                let length = varint(&mut i)? as usize;
                if i + length > bytes.len() {
                    return Err(invalid());
                }
                let value = Field::Bytes(bytes[i..i + length].to_vec());
                i += length;
                value
            }
            1 => {
                i += 8;
                continue;
            }
            5 => {
                i += 4;
                continue;
            }
            _ => return Err(invalid()),
        };
        fields.entry(field).or_default().push(value);
    }
    if i != bytes.len() {
        return Err(invalid());
    }
    Ok(fields)
}

#[derive(Clone)]
struct GenMeta {
    model: String,
    first_token_ms: Option<i64>,
    duration_ms: Option<i64>,
    reasoning_tokens: Option<i64>,
    last_step_index: Option<i64>,
}

fn duration_raw_ms(fields: &HashMap<u64, Vec<Field>>, field: u64) -> Option<i64> {
    let bytes = match fields.get(&field).and_then(|v| v.first()) {
        Some(Field::Bytes(bytes)) => bytes,
        _ => return None,
    };
    let inner = message(bytes).ok()?;
    let secs = match inner.get(&1).and_then(|v| v.first()) {
        Some(Field::Varint(s)) => *s,
        _ => 0.0,
    };
    let nanos = match inner.get(&2).and_then(|v| v.first()) {
        Some(Field::Varint(n)) => *n,
        _ => 0.0,
    };
    let ms = (secs * 1000.0 + nanos / 1_000_000.0).round();
    if ms.is_finite() && ms >= 0.0 && ms <= 9_007_199_254_740_991.0 {
        Some(ms as i64)
    } else {
        None
    }
}

fn clamp_timing_ms(ms: i64) -> Option<i64> {
    if ms >= 1 {
        Some(ms.min(3_600_000))
    } else {
        None
    }
}

// Ok(Some(meta)): a model; Ok(None): well-formed generation without one (dropped);
// Err: undecodable row (kept as None placeholder so counts disagree instead of shifting).
fn meta_of(blob: &[u8]) -> Result<Option<GenMeta>, ()> {
    let generation = match message(blob) {
        Ok(fields) => match fields.get(&1).and_then(|v| v.first()) {
            Some(Field::Bytes(bytes)) => bytes.clone(),
            _ => return Err(()),
        },
        Err(_) => return Err(()),
    };
    match message(&generation) {
        Ok(fields) => match fields.get(&19).and_then(|v| v.first()) {
            Some(Field::Bytes(name)) => {
                let f11 = duration_raw_ms(&fields, 11);
                let f12 = duration_raw_ms(&fields, 12);
                let duration_ms = match (f11, f12) {
                    (Some(ft), Some(st)) => clamp_timing_ms(ft + st),
                    (Some(ft), None) => clamp_timing_ms(ft),
                    (None, Some(st)) => clamp_timing_ms(st),
                    (None, None) => None,
                };
                let first_token_ms = f11.and_then(clamp_timing_ms).filter(|&ft| duration_ms.is_none_or(|d| ft <= d));
                let reasoning_tokens = fields
                    .get(&4)
                    .and_then(|v| v.first())
                    .and_then(|f| match f {
                        Field::Bytes(bytes) => message(bytes).ok(),
                        _ => None,
                    })
                    .and_then(|usage| match usage.get(&9).and_then(|v| v.first()) {
                        Some(Field::Varint(n)) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 && *n <= 9_007_199_254_740_991.0 => Some(*n as i64),
                        _ => None,
                    });
                let mut last_step_index: Option<i64> = None;
                if let Some(entries) = fields.get(&20) {
                    for entry in entries {
                        let Field::Bytes(bytes) = entry else { continue };
                        let Ok(kv) = message(bytes) else { continue };
                        let Some(Field::Bytes(k)) = kv.get(&1).and_then(|v| v.first()) else { continue };
                        if k.as_slice() != b"last_step_index" {
                            continue;
                        }
                        if let Some(Field::Bytes(v)) = kv.get(&2).and_then(|v| v.first()) {
                            if let Ok(text) = std::str::from_utf8(v) {
                                if let Ok(idx) = text.trim().parse::<i64>() {
                                    if (0..=9_007_199_254_740_991).contains(&idx) {
                                        last_step_index = Some(idx);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(Some(GenMeta {
                    model: String::from_utf8_lossy(name).to_string(),
                    first_token_ms,
                    duration_ms,
                    reasoning_tokens,
                    last_step_index,
                }))
            }
            _ => Ok(None),
        },
        Err(_) => Err(()),
    }
}

type GenMetaCacheMap = HashMap<String, (String, std::sync::Arc<Vec<Option<GenMeta>>>)>;

fn gen_meta_cache() -> &'static Mutex<GenMetaCacheMap> {
    static CACHE: OnceLock<Mutex<GenMetaCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn models(file: &str, audit: &mut Audit) -> Option<Vec<Option<GenMeta>>> {
    let located = locate(file);
    let stamp = summaries_stamp(&located.database)?;
    if let Ok(guard) = gen_meta_cache().lock() {
        if let Some((cached_stamp, cached)) = guard.get(&located.database) {
            if cached_stamp == &stamp {
                return Some((**cached).clone());
            }
        }
    }
    let loaded = read_database(&located.database, audit, &mut |db| {
        let mut stmt = db
            .prepare("SELECT data FROM gen_metadata ORDER BY idx")
            .map_err(|e| format!("SQL_ERROR:{e}"))?;
        let mut rows = stmt.query([]).map_err(|e| format!("SQL_ERROR:{e}"))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|e| format!("SQL_ERROR:{e}"))? {
            let bytes: &[u8] = match row.get_ref(0).map_err(|e| format!("SQL_ERROR:{e}"))? {
                rusqlite::types::ValueRef::Blob(b) => b,
                _ => &[],
            };
            match meta_of(bytes) {
                Ok(Some(meta)) => out.push(Some(meta)),
                Ok(None) => {}
                Err(_) => out.push(None),
            }
        }
        Ok(out)
    })
    .ok()?;
    if let Ok(mut guard) = gen_meta_cache().lock() {
        if guard.len() > 2048 {
            guard.clear();
        }
        guard.insert(located.database, (stamp, std::sync::Arc::new(loaded.clone())));
    }
    Some(loaded)
}

pub fn file_url_to_path(url: &str) -> Result<String, String> {
    let invalid = || "ERR_INVALID_FILE_URL_PATH".to_string();
    let rest = url.strip_prefix("file://").ok_or_else(invalid)?;
    let (authority, path_part) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    if !authority.is_empty() && authority != "localhost" {
        return Err(invalid());
    }
    let mut decoded: Vec<u8> = Vec::new();
    let bytes = path_part.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(invalid());
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| invalid())?;
            let byte = u8::from_str_radix(hex, 16).map_err(|_| invalid())?;
            if byte == b'/' || byte == b'\\' {
                return Err(invalid());
            }
            decoded.push(byte);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(decoded).map_err(|_| invalid())?;
    if cfg!(windows) {
        let trimmed = decoded.strip_prefix('/').unwrap_or(&decoded);
        if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' && trimmed.as_bytes()[0].is_ascii_alphabetic() {
            return Ok(trimmed.replace('/', "\\"));
        }
        if decoded.starts_with('/') {
            return Ok(decoded.replace('/', "\\"));
        }
        return Err(invalid());
    }
    Ok(decoded)
}

type SummaryEntry = (Option<String>, Option<String>);
type SummaryCacheMap = HashMap<String, (String, HashMap<String, SummaryEntry>)>;

const SUMMARY_CACHE_MAX_ENTRIES: usize = 256;

fn summary_cache() -> &'static Mutex<SummaryCacheMap> {
    static CACHE: OnceLock<Mutex<SummaryCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn clear_ephemeral_caches() {
    if let Ok(mut guard) = gen_meta_cache().lock() {
        guard.clear();
        guard.shrink_to_fit();
    }
    if let Ok(mut guard) = summary_cache().lock() {
        guard.clear();
        guard.shrink_to_fit();
    }
}

fn id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w-]{1,80}$").unwrap())
}

fn summaries_stamp(path_str: &str) -> Option<String> {
    let meta = fs::metadata(path_str).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut stamp = format!("{}:{}", meta.len(), mtime_ms(&meta));
    for suffix in ["-wal", "-shm"] {
        if let Ok(extra) = fs::metadata(format!("{path_str}{suffix}")) {
            if extra.is_file() {
                stamp.push_str(&format!("|{suffix}:{}:{}", extra.len(), mtime_ms(&extra)));
            }
        }
    }
    Some(stamp)
}

fn main_repo_root_from_common_dir(common_dir: &str) -> Option<String> {
    let p = Path::new(common_dir);
    let name = p.file_name().and_then(|s| s.to_str())?;
    if !name.eq_ignore_ascii_case(".git") {
        return None;
    }
    let parent = p.parent()?;
    if parent.is_dir() {
        Some(parent.to_string_lossy().to_string())
    } else {
        None
    }
}

fn resolve_workspace_uris(items: &[Value]) -> Option<String> {
    let mut paths: Vec<String> = Vec::new();
    for item in items {
        let Some(uri) = item.as_str() else { continue };
        if !uri.starts_with("file://") {
            continue;
        }
        if let Ok(local) = file_url_to_path(uri) {
            if !local.is_empty() && !paths.iter().any(|p| p.eq_ignore_ascii_case(&local)) {
                paths.push(local);
            }
        }
    }
    if paths.is_empty() {
        return None;
    }
    if paths.len() == 1 {
        return Some(paths.remove(0));
    }
    // Multi-workspace sessions (e.g. main repo + active git worktree opened together):
    // if all Git workspaces belong to the same repository, attribute to the main repo root
    // so merging or removing a branch worktree never drops the session into "未知项目".
    let mut common_dirs: Vec<String> = Vec::new();
    for p in &paths {
        let path_obj = Path::new(p);
        if path_obj.is_dir() {
            let (_, common) = project_workspace::git_common_dir_fast(path_obj);
            if let Some(cd) = common {
                if !common_dirs.contains(&cd) {
                    common_dirs.push(cd);
                }
            }
        }
    }
    if common_dirs.len() == 1 {
        if let Some(main_root) = main_repo_root_from_common_dir(&common_dirs[0]) {
            let main_norm = project_workspace::normalize_raw_path(&main_root);
            if let Some(matched) = paths.iter().find(|p| project_workspace::normalize_raw_path(p) == main_norm) {
                return Some(matched.clone());
            }
            return Some(main_root);
        }
    }
    // Fall back to the first existing workspace folder (primary workspace in IDE),
    // or the first recorded URI when all historical folders have been removed.
    if let Some(existing) = paths.iter().find(|p| Path::new(p).is_dir()) {
        return Some(existing.clone());
    }
    Some(paths.remove(0))
}

fn summary_load_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn load_summaries_map(db_path: &str, audit: &mut Audit) -> Option<HashMap<String, SummaryEntry>> {
    let stamp = summaries_stamp(db_path)?;
    if let Ok(guard) = summary_cache().lock() {
        if let Some((cached_stamp, entries)) = guard.get(db_path) {
            if cached_stamp == &stamp {
                return Some(entries.clone());
            }
        }
    }
    // Singleflight: prevent N worker threads from concurrently copying & parsing conversation_summaries.db.
    let _singleflight = summary_load_lock().lock().ok();
    if let Ok(guard) = summary_cache().lock() {
        if let Some((cached_stamp, entries)) = guard.get(db_path) {
            if cached_stamp == &stamp {
                return Some(entries.clone());
            }
        }
    }
    let loaded = read_database(db_path, audit, &mut |db| {
        let columns: Vec<String> = query(db, "PRAGMA table_info(\"conversation_summaries\")")?
            .iter()
            .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect();
        let has_title = columns.iter().any(|c| c == "title");
        let sql = format!(
            "SELECT conversation_id, workspace_uris{} FROM conversation_summaries",
            if has_title { ", title" } else { "" }
        );
        let mut statement = db.prepare(&sql).map_err(|e| format!("SQL_ERROR:{e}"))?;
        let rows = statement
            .query_map([], |row| {
                let cid: String = row.get(0)?;
                let uris: Option<String> = row.get(1)?;
                let title: Option<String> = if has_title { row.get(2)? } else { None };
                Ok((cid, uris, title))
            })
            .map_err(|e| format!("SQL_ERROR:{e}"))?;
        let mut map: HashMap<String, SummaryEntry> = HashMap::new();
        for row in rows {
            let (cid, uris, title) = row.map_err(|e| format!("SQL_ERROR:{e}"))?;
            map.insert(cid, (uris, title));
        }
        Ok(map)
    })
    .ok()?;
    if let Ok(mut guard) = summary_cache().lock() {
        if guard.len() >= SUMMARY_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(db_path.to_owned(), (stamp, loaded.clone()));
    }
    Some(loaded)
}

fn workspace(file: &str, audit: &mut Audit) -> Value {
    let none = json!({"cwd": null, "title": null});
    let located = locate(file);
    if !id_regex().is_match(&located.id) {
        return none;
    }
    let Some(stamp) = summaries_stamp(&located.summaries) else {
        return none;
    };
    let entry = {
        let lookup = summary_cache().lock().ok().and_then(|map| {
            map.get(&located.summaries)
                .filter(|(cached_stamp, _)| cached_stamp == &stamp)
                .map(|(_, entries)| entries.get(&located.id).cloned())
        });
        match lookup {
            Some(found) => found,
            None => load_summaries_map(&located.summaries, audit)
                .and_then(|entries| entries.get(&located.id).cloned()),
        }
    };
    let Some((uris, title)) = entry else {
        return none;
    };
    let cwd = uris
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| resolve_workspace_uris(value.as_array()?));
    json!({"cwd": cwd, "title": title})
}

fn decode_ag_quoted(raw: Option<&Value>) -> Option<String> {
    let text = raw?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        if let Ok(inner) = serde_json::from_str::<String>(text) {
            let trimmed = inner.trim();
            return (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
    }
    Some(text.to_owned())
}

fn ag_sender_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[Message\][^\n]*?\bsender=([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})(?:\s|$)").unwrap())
}

fn ag_conv_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?:"conversationId"|"conversation_id"|conversationId|Conversation ID)\s*[:=]\s*"?([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})"#).unwrap())
}

fn ag_uuid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$").unwrap())
}

fn extract_ag_message_role(content: &str) -> Option<String> {
    let (_, rest) = content.split_once("content=")?;
    let line = rest
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("</SYSTEM_MESSAGE>"))?;
    let cleaned = line
        .trim_start_matches(['#', '*', '-', '>', ' '])
        .trim();
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned.chars().take(64).collect())
}

/// Desensitized scalar usage summary for a single `PLANNER_RESPONSE` step.
/// Stores strictly numeric/metadata fields (never raw prompt, thought, response, or tool arguments).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AgStepSummary {
    pub step_index: i64,
    pub model: Option<String>,
    pub created_at: Option<Value>,
    pub input_tokens: Option<Value>,
    pub output_tokens: Option<Value>,
    pub cache_read_tokens: Option<Value>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AntigravityTailState {
    pub deduped: HashMap<i64, AgStepSummary>,
    pub has_user_input: bool,
    pub child_parent_id: Option<String>,
    pub child_role_hint: Option<String>,
    pub send_msg_recipient: Option<String>,
    pub pending_spawns: Vec<(String, Option<String>)>,
    pub spawned_children: Vec<(String, Option<String>)>,
}

impl AntigravityTailState {
    pub fn push_object(&mut self, row: &Value, conv_id: &str) {
        if !row.is_object() {
            return;
        }
        let kind = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind == "USER_INPUT" {
            self.has_user_input = true;
            return;
        }
        if kind == "SYSTEM_MESSAGE" {
            if !self.has_user_input && self.child_parent_id.is_none() {
                if let Some(content) = row.get("content").and_then(Value::as_str) {
                    if let Some(caps) = ag_sender_re().captures(content) {
                        if let Some(sender) = caps.get(1).map(|m| m.as_str()) {
                            if sender != conv_id {
                                self.child_parent_id = Some(sender.to_owned());
                                self.child_role_hint = extract_ag_message_role(content);
                            }
                        }
                    }
                }
            }
            return;
        }
        if kind == "GENERIC" {
            if !self.pending_spawns.is_empty() {
                if let Some(content) = row.get("content").and_then(Value::as_str) {
                    if let Some(caps) = ag_conv_id_re().captures(content) {
                        if let Some(cid) = caps.get(1).map(|m| m.as_str()) {
                            if cid != conv_id {
                                let (_, role) = self.pending_spawns.remove(0);
                                self.spawned_children.push((cid.to_owned(), role));
                            }
                        }
                    }
                }
            }
            return;
        }
        if kind != "PLANNER_RESPONSE" {
            return;
        }
        if let Some(tool_calls) = row.get("tool_calls").and_then(Value::as_array) {
            for call in tool_calls {
                let name = call.get("name").and_then(Value::as_str).unwrap_or("");
                let args = call.get("args");
                if name == "invoke_subagent" {
                    let role = decode_ag_quoted(args.and_then(|a| a.get("Role")))
                        .or_else(|| decode_ag_quoted(args.and_then(|a| a.get("TypeName"))));
                    self.pending_spawns.push((name.to_owned(), role));
                } else if name == "send_message" && self.send_msg_recipient.is_none() {
                    if let Some(rec) = decode_ag_quoted(args.and_then(|a| a.get("Recipient"))) {
                        if ag_uuid_re().is_match(&rec) && rec != conv_id {
                            self.send_msg_recipient = Some(rec);
                        }
                    }
                }
            }
        }
        if number(row.get("input_tokens")).is_none() {
            return;
        }
        let Some(step) = row
            .get("step_index")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite() && v.fract() == 0.0 && v.abs() <= 9_007_199_254_740_991.0)
        else {
            return;
        };
        let step_i64 = step as i64;
        self.deduped.insert(
            step_i64,
            AgStepSummary {
                step_index: step_i64,
                model: row
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned),
                created_at: row.get("created_at").cloned(),
                input_tokens: row.get("input_tokens").cloned(),
                output_tokens: row.get("output_tokens").cloned(),
                cache_read_tokens: row.get("cache_read_tokens").cloned(),
            },
        );
    }

    pub fn materialize(&self, file: &str, salt: &str, audit: &mut Audit) -> Parsed {
        let mut parsed = Parsed::new();
        let located = locate(file);
        let entry_name = match located.product.as_str() {
            "antigravity" | "antigravity-ide" => "desktop",
            "antigravity-cli" => "cli",
            _ => "unknown",
        };
        let mut child_parent_id = self.child_parent_id.clone();
        let mut child_role_hint = self.child_role_hint.clone();
        if self.has_user_input {
            child_parent_id = None;
            child_role_hint = None;
        } else {
            if let Some(ref pid) = child_parent_id {
                if self.spawned_children.iter().any(|(cid, _)| cid == pid) {
                    child_parent_id = None;
                    child_role_hint = None;
                }
            }
            if child_parent_id.is_none() {
                if let Some(ref rec) = self.send_msg_recipient {
                    if !self.spawned_children.iter().any(|(cid, _)| cid == rec) {
                        child_parent_id = Some(rec.clone());
                    }
                }
            }
        }
        let mut calls_with_step: Vec<(i64, &AgStepSummary)> =
            self.deduped.iter().map(|(s, v)| (*s, v)).collect();
        calls_with_step.sort_by_key(|(step, _)| *step);
        let metas = if calls_with_step.is_empty() {
            None
        } else {
            models(file, audit)
        };
        let paired_by_len = metas
            .as_ref()
            .map(|n| n.len() == calls_with_step.len())
            .unwrap_or(false);
        let mut by_step: HashMap<i64, Option<&GenMeta>> = HashMap::new();
        if let Some(ref list) = metas {
            for item in list {
                if let Some(meta) = item {
                    if let Some(last_step) = meta.last_step_index {
                        by_step
                            .entry(last_step + 1)
                            .and_modify(|slot| *slot = None)
                            .or_insert(Some(meta));
                    }
                }
            }
        }
        let mut any_missing_model = false;
        for (index, (step, call)) in calls_with_step.iter().enumerate() {
            let direct_model = call.model.as_deref().filter(|m| !m.is_empty());
            let slot_meta = if paired_by_len {
                metas.as_ref().unwrap()[index].as_ref()
            } else {
                None
            };
            let meta = by_step
                .get(step)
                .copied()
                .flatten()
                .or_else(|| slot_meta.filter(|m| m.last_step_index.is_none()));
            let model = direct_model
                .map(|m| json!(m))
                .or_else(|| {
                    meta.map(|m| &m.model)
                        .filter(|m| !m.is_empty())
                        .map(|m| json!(m))
                })
                .unwrap_or_else(|| {
                    if !paired_by_len || slot_meta.is_some() {
                        any_missing_model = true;
                    }
                    json!("unknown")
                });
            let mut info = json!({"id": format!("{}:{}", located.id, call.step_index), "session": located.id, "model": model, "time": call.created_at, "entry": entry_name});
            if let Some(meta) = meta {
                if let Some(d) = meta.duration_ms {
                    info["durationMs"] = json!(d);
                }
                if let Some(ft) = meta.first_token_ms {
                    info["firstTokenMs"] = json!(ft);
                }
            }
            let mut usage = json!({"input_tokens": call.input_tokens, "output_tokens": call.output_tokens, "cached_input_tokens": call.cache_read_tokens});
            if let Some(reasoning) = meta.and_then(|m| m.reasoning_tokens) {
                if number(call.output_tokens.as_ref()).is_none_or(|out| reasoning <= out) {
                    usage["reasoning_output_tokens"] = json!(reasoning);
                }
            }
            let record = normalize("antigravity", &usage, &info, salt, "exclusive");
            if let Some(mut record) = record {
                if let Some(inp) = record.get("inputUncached").and_then(|v| v.as_i64()) {
                    let cr = record.get("cacheRead").and_then(|v| v.as_i64()).unwrap_or(0);
                    record["requestInputTokens"] = json!(inp + cr);
                }
                parsed.records.push(record);
            }
        }
        if !calls_with_step.is_empty() && any_missing_model {
            parsed.warn("ANTIGRAVITY_MODEL_UNPAIRED");
        }
        let place = if calls_with_step.is_empty() && self.spawned_children.is_empty() {
            None
        } else {
            Some(workspace(file, audit))
        };
        if let Some(ref place) = place {
            if !calls_with_step.is_empty() {
                if let Some(mut entry) = observe(
                    "antigravity",
                    Some(&json!(located.id)),
                    place.get("cwd"),
                    salt,
                    place.get("title"),
                ) {
                    if let Some(ref pid) = child_parent_id {
                        entry = with_subagent(
                            entry,
                            "antigravity",
                            Some(pid.as_str()),
                            child_role_hint.as_deref(),
                            salt,
                        );
                    } else if self.has_user_input {
                        entry["isSubagent"] = json!(false);
                    }
                    parsed.sessions.push(entry);
                }
            }
            for (child_id, role) in &self.spawned_children {
                if let Some(child_entry) = observe(
                    "antigravity",
                    Some(&json!(child_id)),
                    place.get("cwd"),
                    salt,
                    None,
                ) {
                    parsed.sessions.push(with_subagent(
                        child_entry,
                        "antigravity",
                        Some(located.id.as_str()),
                        role.as_deref(),
                        salt,
                    ));
                }
            }
        }
        parsed
    }
}

pub fn parse(objects: &[Value], file: &str, salt: &str, audit: &mut Audit) -> Parsed {
    let located = locate(file);
    let mut state = AntigravityTailState::default();
    for row in objects {
        state.push_object(row, &located.id);
    }
    state.materialize(file, salt, audit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn resolve_workspace_uris_maps_main_and_worktree_to_main_repo() {
        let dir = tempdir().unwrap();
        let main_repo = dir.path().join("token");
        let wt_repo = dir.path().join("token-fix");
        fs::create_dir_all(main_repo.join(".git").join("worktrees").join("token-fix")).unwrap();
        fs::write(main_repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            main_repo.join(".git").join("worktrees").join("token-fix").join("commondir"),
            "../..\n",
        )
        .unwrap();
        fs::create_dir_all(&wt_repo).unwrap();
        fs::write(
            wt_repo.join(".git"),
            format!(
                "gitdir: {}\n",
                main_repo
                    .join(".git")
                    .join("worktrees")
                    .join("token-fix")
                    .to_string_lossy()
                    .replace('\\', "/")
            ),
        )
        .unwrap();

        let to_uri = |p: &Path| {
            let s = p.to_string_lossy().replace('\\', "/");
            if s.starts_with('/') {
                format!("file://{s}")
            } else {
                format!("file:///{s}")
            }
        };
        let resolved = resolve_workspace_uris(&[json!(to_uri(&wt_repo)), json!(to_uri(&main_repo))]);
        assert_eq!(
            resolved.as_deref().map(project_workspace::normalize_raw_path),
            Some(project_workspace::normalize_path(&main_repo))
        );
    }

    #[test]
    fn extract_antigravity_parent_and_child_subagent_links() {
        let dir = tempdir().unwrap();
        let parent_id = "11111111-1111-4111-8111-111111111111";
        let child_id = "22222222-2222-4222-8222-222222222222";
        let salt = "test-salt";

        let parent_log = dir.path().join("brain").join(parent_id).join(".system_generated/logs/transcript.jsonl");
        let child_log = dir.path().join("brain").join(child_id).join(".system_generated/logs/transcript.jsonl");
        fs::create_dir_all(parent_log.parent().unwrap()).unwrap();
        fs::create_dir_all(child_log.parent().unwrap()).unwrap();

        let parent_objects = vec![
            json!({"type":"USER_INPUT","created_at":"2026-12-02T10:00:00Z","content":"audit"}),
            json!({
                "type":"PLANNER_RESPONSE",
                "step_index":1,
                "created_at":"2026-12-02T10:00:02Z",
                "model":"claude-sonnet-4-5",
                "input_tokens":500,
                "output_tokens":90,
                "tool_calls":[{
                    "name":"invoke_subagent",
                    "args":{"Role":"\"Independent Reviewer\"","TypeName":"\"research\"","Prompt":"\"check ui\""}
                }]
            }),
            json!({"type":"GENERIC","created_at":"2026-12-02T10:00:03Z","content":format!(r#"{{"conversationId":"{child_id}"}}"#)}),
            // Subagent replies back to the parent via SYSTEM_MESSAGE; parent must NEVER be marked as a subagent.
            json!({"type":"SYSTEM_MESSAGE","created_at":"2026-12-02T10:00:06Z","content":format!("[Message] timestamp=2026-12-02T10:00:06Z sender={child_id} content=done")}),
        ];
        let child_objects = vec![
            json!({"type":"SYSTEM_MESSAGE","created_at":"2026-12-02T10:00:03Z","content":format!("[Message] timestamp=2026-12-02T10:00:03Z sender={parent_id} content=check ui")}),
            json!({
                "type":"PLANNER_RESPONSE",
                "step_index":2,
                "created_at":"2026-12-02T10:00:05Z",
                "model":"claude-sonnet-4-5",
                "input_tokens":120,
                "output_tokens":45
            }),
        ];

        let mut audit = Audit::new();
        let parent_parsed = parse(&parent_objects, &parent_log.to_string_lossy(), salt, &mut audit);
        let child_parsed = parse(&child_objects, &child_log.to_string_lossy(), salt, &mut audit);

        let parent_self = parent_parsed
            .sessions
            .iter()
            .find(|s| s.get("id").and_then(Value::as_str) == Some(parent_id))
            .expect("parent should emit its own primary session");
        assert_eq!(parent_self.get("isSubagent").and_then(Value::as_bool), Some(false));
        assert!(parent_self.get("parentKey").is_none());

        let spawned = parent_parsed
            .sessions
            .iter()
            .find(|s| s.get("id").and_then(Value::as_str) == Some(child_id))
            .expect("parent should emit spawned child session with role");
        assert_eq!(spawned.get("isSubagent").and_then(Value::as_bool), Some(true));
        assert_eq!(spawned.get("parentId").and_then(Value::as_str), Some(parent_id));
        assert_eq!(spawned.get("subagentRole").and_then(Value::as_str), Some("Independent Reviewer"));

        let child = child_parsed
            .sessions
            .iter()
            .find(|s| s.get("id").and_then(Value::as_str) == Some(child_id))
            .expect("child should emit subagent session");
        assert_eq!(child.get("isSubagent").and_then(Value::as_bool), Some(true));
        assert_eq!(child.get("parentId").and_then(Value::as_str), Some(parent_id));
        assert_eq!(
            child.get("parentKey").and_then(Value::as_str),
            spawned.get("parentKey").and_then(Value::as_str)
        );
    }
}