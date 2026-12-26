//! Read-only Context Window Health Inspector & On-Demand Session Bloat Attribution.
//!
//! Design & honesty invariants:
//! - Strictly read-only SQLite access (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX`,
//!   `PRAGMA query_only = ON`, 1500ms busy timeout) — never contends for write locks with
//!   the live desktop collector and never touches external Agent auth/credential files.
//! - Unknown model context window limits MUST return `None` (never zero-fill or fabricate %).
//! - Detects sharp prompt cache drops (early mean >= 70% dropping to < 25% on recent turns).
//! - On-demand single-session bloat inspection categorizes readable transcripts into 5 buckets
//!   (`tool_output`, `file_read`, `conversation`, `reasoning`, `media`) with Top 3 heavy turns
//!   and produces a bounded `<= 1500` char handoff excerpt.

use crate::ledger_db::DB_FILE;
use crate::time::now_ms;
use crate::transcript::{self, TranscriptControl};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextHealthLevel {
    Healthy,
    Watch,
    CompactSoon,
    Critical,
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextHealthFilter {
    #[serde(default)]
    pub cwd_prefix: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub hours: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextHealthItem {
    pub session_key: String,
    pub agent: String,
    pub session_id: Option<String>,
    pub title: String,
    pub cwd: Option<String>,
    pub project_name: Option<String>,
    pub model: Option<String>,
    pub updated_at: String,
    pub turn_count: usize,
    pub latest_context_tokens: Option<u64>,
    pub context_window_limit: Option<u64>,
    pub occupancy_pct: Option<f64>,
    pub cache_hit_ratio: Option<f64>,
    pub cache_drop_alert: bool,
    pub cache_drop_detail: Option<String>,
    pub level: ContextHealthLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextHealthSummary {
    pub hours: u64,
    pub total_sessions: usize,
    pub critical_count: usize,
    pub compact_soon_count: usize,
    pub watch_count: usize,
    pub cache_drop_count: usize,
    pub items: Vec<ContextHealthItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BloatCategoryStat {
    pub category: String,
    pub label: String,
    pub chars: usize,
    pub pct: f64,
    pub item_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeavyTurnEntry {
    pub index: usize,
    pub category: String,
    pub label: String,
    pub summary: String,
    pub chars: usize,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionBloatReport {
    pub session_key: String,
    pub agent: String,
    pub title: String,
    pub model: Option<String>,
    pub transcript_available: bool,
    pub total_chars: usize,
    pub categories: Vec<BloatCategoryStat>,
    pub top_heavy: Vec<HeavyTurnEntry>,
    pub fallback_note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionExcerpt {
    pub session_key: String,
    pub agent: String,
    pub title: Option<String>,
    pub recent_user_intents: Vec<String>,
    pub latest_assistant_conclusion: Option<String>,
    pub compact_text: String,
}

/// Official documented context window limits for well-known model families.
/// Strictly returns `None` for unrecognized/custom models — NEVER guesses or zero-fills.
pub fn known_context_window(raw_model: &str) -> Option<u64> {
    let m = raw_model
        .trim()
        .to_ascii_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned();
    if m.is_empty() {
        return None;
    }

    // Explicit 1M context tier markers (e.g. `claude-sonnet-4-5[1m]` or `claude-opus-4-6-1m`).
    let has_1m = m.contains("[1m]") || m.ends_with("-1m") || m.contains("1m-context");

    if m.starts_with("claude-") {
        if has_1m {
            return Some(1_000_000);
        }
        if m.starts_with("claude-3")
            || m.starts_with("claude-4")
            || m.starts_with("claude-opus-4")
            || m.starts_with("claude-sonnet-4")
            || m.starts_with("claude-haiku-4")
            || m.starts_with("claude-opus-5")
            || m.starts_with("claude-sonnet-5")
        {
            return Some(200_000);
        }
        return None;
    }

    if m.starts_with("gemini-1.5-pro")
        || m.starts_with("gemini-2.0-")
        || m.starts_with("gemini-2.5-")
        || m.starts_with("gemini-3")
        || m.starts_with("gemini-4")
    {
        return Some(1_000_000);
    }

    if m.starts_with("gpt-4.1") {
        return Some(1_047_576);
    }
    if m.starts_with("gpt-5") || m.starts_with("codex-mini") {
        return Some(400_000);
    }
    if m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4-mini") {
        return Some(200_000);
    }
    if m.starts_with("gpt-4o") || m.starts_with("gpt-4-turbo") {
        return Some(128_000);
    }
    if m.starts_with("deepseek-chat")
        || m.starts_with("deepseek-reasoner")
        || m.starts_with("deepseek-v3")
        || m.starts_with("deepseek-r1")
    {
        return Some(128_000);
    }
    if m.starts_with("kimi-k2") || m.starts_with("moonshot-v1-128k") {
        return Some(128_000);
    }
    if m.starts_with("moonshot-v1-32k") {
        return Some(32_000);
    }
    if m.starts_with("moonshot-v1-8k") {
        return Some(8_000);
    }
    if m.starts_with("qwen3")
        || m.starts_with("qwen2.5")
        || m.starts_with("qwen-2.5")
        || m.starts_with("qwq")
    {
        return Some(128_000);
    }
    if m.starts_with("glm-4") || m.starts_with("glm-5") {
        return Some(128_000);
    }

    None
}

fn open_ledger_readonly(usage_dir: &Path) -> Option<Connection> {
    let db_path = usage_dir.join(DB_FILE);
    let meta = fs::symlink_metadata(&db_path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() < 100 {
        return None;
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&db_path, flags).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");
    Some(conn)
}

fn normalize_path_cmp(raw: &str) -> String {
    let norm = raw.trim().replace('\\', "/").trim_end_matches('/').to_owned();
    #[cfg(windows)]
    {
        norm.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        norm
    }
}

fn project_name_from_cwd(cwd: Option<&str>) -> Option<String> {
    let raw = cwd?.trim();
    if raw.is_empty() {
        return None;
    }
    Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
}

#[derive(Debug, Clone)]
struct TurnSample {
    model: String,
    timestamp: String,
    input_uncached: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    request_input_tokens: Option<f64>,
}

impl TurnSample {
    fn total_context_input(&self) -> Option<f64> {
        if let Some(req) = self.request_input_tokens.filter(|v| v.is_finite() && *v > 0.0) {
            return Some(req);
        }
        let has_any = self.input_uncached.is_some()
            || self.cache_read.is_some()
            || self.cache_write.is_some();
        if !has_any {
            return None;
        }
        let sum = self.input_uncached.unwrap_or(0.0).max(0.0)
            + self.cache_read.unwrap_or(0.0).max(0.0)
            + self.cache_write.unwrap_or(0.0).max(0.0);
        if sum > 0.0 && sum.is_finite() {
            Some(sum)
        } else {
            None
        }
    }

    fn cache_ratio(&self) -> Option<f64> {
        let cr = self.cache_read.filter(|v| v.is_finite() && *v >= 0.0)?;
        let total = self.input_uncached.unwrap_or(0.0).max(0.0)
            + cr
            + self.cache_write.unwrap_or(0.0).max(0.0);
        if total < 8_000.0 {
            return None;
        }
        Some((cr / total).clamp(0.0, 1.0))
    }
}

fn evaluate_session_turns(
    session_key: String,
    agent: String,
    session_id: Option<String>,
    title: String,
    cwd: Option<String>,
    fallback_at: String,
    turns: &[TurnSample],
) -> ContextHealthItem {
    let latest_turn = turns.last();
    let updated_at = latest_turn
        .map(|t| t.timestamp.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_at);

    let latest_with_input = turns.iter().rev().find(|t| t.total_context_input().is_some());
    let model = latest_with_input
        .or(latest_turn)
        .map(|t| t.model.clone())
        .filter(|m| !m.trim().is_empty());

    let latest_context_tokens = latest_with_input
        .and_then(|t| t.total_context_input())
        .map(|v| v.round() as u64);
    let context_window_limit = model.as_deref().and_then(known_context_window);
    let occupancy_pct = match (latest_context_tokens, context_window_limit) {
        (Some(used), Some(limit)) if limit > 0 => {
            Some(((used as f64 / limit as f64) * 100.0 * 10.0).round() / 10.0)
        }
        _ => None,
    };

    // Prompt cache ratio & drop cliff detection across substantive turns (>= 8K input tokens).
    let cache_ratios: Vec<f64> = turns.iter().filter_map(|t| t.cache_ratio()).collect();
    let cache_hit_ratio = if cache_ratios.is_empty() {
        None
    } else {
        let recent_window = &cache_ratios[cache_ratios.len().saturating_sub(3)..];
        let avg = recent_window.iter().sum::<f64>() / (recent_window.len() as f64);
        Some((avg * 1000.0).round() / 1000.0)
    };

    let mut cache_drop_alert = false;
    let mut cache_drop_detail = None;
    if cache_ratios.len() >= 3 {
        let recent_len = if cache_ratios.len() >= 4 { 2 } else { 1 };
        let split = cache_ratios.len() - recent_len;
        let baseline = cache_ratios[..split].iter().sum::<f64>() / (split as f64);
        let recent = cache_ratios[split..].iter().sum::<f64>() / (recent_len as f64);
        if baseline >= 0.70 && recent < 0.25 {
            cache_drop_alert = true;
            cache_drop_detail = Some(format!(
                "缓存命中率由 {}% 骤降至 {}%，疑似发生上下文击穿或中途改换系统提示/模型",
                (baseline * 100.0).round() as u32,
                (recent * 100.0).round() as u32
            ));
        }
    }

    let level = if cache_drop_alert || occupancy_pct.is_some_and(|p| p >= 88.0) {
        ContextHealthLevel::Critical
    } else if occupancy_pct.is_some_and(|p| p >= 75.0) {
        ContextHealthLevel::CompactSoon
    } else if occupancy_pct.is_some_and(|p| p >= 55.0) {
        ContextHealthLevel::Watch
    } else if occupancy_pct.is_some() {
        ContextHealthLevel::Healthy
    } else {
        ContextHealthLevel::Unknown
    };

    let project_name = project_name_from_cwd(cwd.as_deref());
    ContextHealthItem {
        session_key,
        agent,
        session_id,
        title,
        cwd,
        project_name,
        model,
        updated_at,
        turn_count: turns.len(),
        latest_context_tokens,
        context_window_limit,
        occupancy_pct,
        cache_hit_ratio,
        cache_drop_alert,
        cache_drop_detail,
        level,
    }
}

fn level_rank(level: ContextHealthLevel) -> u8 {
    match level {
        ContextHealthLevel::Critical => 0,
        ContextHealthLevel::CompactSoon => 1,
        ContextHealthLevel::Watch => 2,
        ContextHealthLevel::Healthy => 3,
        ContextHealthLevel::Unknown => 4,
    }
}

pub fn inspect_context_health(
    usage_dir: &Path,
    filter: &ContextHealthFilter,
) -> ContextHealthSummary {
    let hours = filter.hours.unwrap_or(24).clamp(1, 720);
    let limit = filter.limit.unwrap_or(40).clamp(1, 100);
    let empty = ContextHealthSummary {
        hours,
        total_sessions: 0,
        critical_count: 0,
        compact_soon_count: 0,
        watch_count: 0,
        cache_drop_count: 0,
        items: Vec::new(),
    };
    let Some(conn) = open_ledger_readonly(usage_dir) else {
        return empty;
    };

    let cutoff_ms = now_ms().saturating_sub((hours as i64) * 3_600_000);
    let cwd_filter = filter
        .cwd_prefix
        .as_deref()
        .map(normalize_path_cmp)
        .filter(|s| !s.is_empty());
    let agent_filter = filter
        .agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let key_filter = filter
        .session_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Fetch recent active turn records ordered chronologically per session, joined with
    // session metadata in a bounded single pass so huge ledgers never full-scan `sessions`.
    const MAX_TURN_ROWS: i64 = 25_000;
    let mut sess_meta: HashMap<String, (String, Option<String>, String, Option<String>, String)> =
        HashMap::new();
    let mut turns_by_session: HashMap<String, Vec<TurnSample>> = HashMap::new();
    let sql = if key_filter.is_some() {
        "SELECT r.session_key, r.agent, r.model, r.timestamp, r.input_uncached, r.cache_read, r.cache_write, r.request_input_tokens,
                s.agent, s.session_id, COALESCE(s.title, ''), s.cwd, COALESCE(s.at, '')
         FROM records r
         LEFT JOIN sessions s ON s.session_key = r.session_key
         WHERE r.is_duplicate = 0 AND r.session_key = ?1
         ORDER BY r.ts_ms ASC, r.seq_order ASC
         LIMIT 25000"
    } else {
        "SELECT r.session_key, r.agent, r.model, r.timestamp, r.input_uncached, r.cache_read, r.cache_write, r.request_input_tokens,
                s.agent, s.session_id, COALESCE(s.title, ''), s.cwd, COALESCE(s.at, '')
         FROM records r
         LEFT JOIN sessions s ON s.session_key = r.session_key
         WHERE r.is_duplicate = 0 AND r.session_key IS NOT NULL AND r.session_key != '' AND r.ts_ms >= ?1
         ORDER BY r.ts_ms DESC, r.seq_order DESC
         LIMIT ?2"
    };

    let mut fallback_agent: HashMap<String, String> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(sql) {
        let mut collect_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let sk: String = r.get(0)?;
            let ag: String = r.get(1)?;
            let sample = TurnSample {
                model: r.get(2)?,
                timestamp: r.get(3)?,
                input_uncached: r.get(4)?,
                cache_read: r.get(5)?,
                cache_write: r.get(6)?,
                request_input_tokens: r.get(7)?,
            };
            fallback_agent.entry(sk.clone()).or_insert_with(|| ag.clone());
            sess_meta.entry(sk.clone()).or_insert_with(|| {
                let s_agent = r.get::<_, Option<String>>(8).ok().flatten().unwrap_or(ag);
                let s_sid = r.get::<_, Option<String>>(9).ok().flatten();
                let s_title = r.get::<_, String>(10).unwrap_or_default();
                let s_cwd = r.get::<_, Option<String>>(11).ok().flatten();
                let s_at = r.get::<_, String>(12).unwrap_or_default();
                (s_agent, s_sid, s_title, s_cwd, s_at)
            });
            turns_by_session.entry(sk).or_default().push(sample);
            Ok(())
        };
        if let Some(sk) = key_filter {
            if let Ok(mut rows) = stmt.query([sk]) {
                while let Ok(Some(row)) = rows.next() {
                    let _ = collect_row(row);
                }
            }
        } else if let Ok(mut rows) = stmt.query(rusqlite::params![cutoff_ms, MAX_TURN_ROWS]) {
            while let Ok(Some(row)) = rows.next() {
                let _ = collect_row(row);
            }
            // Window query scanned newest-first to respect row cap; restore chronological order per session.
            for turns in turns_by_session.values_mut() {
                turns.reverse();
            }
        }
    }

    let mut items: Vec<ContextHealthItem> = Vec::new();
    for (sk, turns) in turns_by_session {
        let (agent, session_id, title, cwd, fallback_at) = sess_meta
            .get(&sk)
            .cloned()
            .unwrap_or_else(|| {
                (
                    fallback_agent.get(&sk).cloned().unwrap_or_else(|| "agent".to_owned()),
                    None,
                    String::new(),
                    None,
                    String::new(),
                )
            });

        if let Some(ref af) = agent_filter {
            if !agent.eq_ignore_ascii_case(af) {
                continue;
            }
        }
        if let Some(ref cf) = cwd_filter {
            let Some(ref item_cwd) = cwd else {
                continue;
            };
            let norm = normalize_path_cmp(item_cwd);
            if norm != *cf && !norm.starts_with(&format!("{cf}/")) {
                continue;
            }
        }

        let clean_title = if title.trim().is_empty() {
            sk.clone()
        } else {
            title
        };
        items.push(evaluate_session_turns(
            sk,
            agent,
            session_id,
            clean_title,
            cwd,
            fallback_at,
            &turns,
        ));
    }

    items.sort_by(|a, b| {
        level_rank(a.level)
            .cmp(&level_rank(b.level))
            .then_with(|| {
                b.occupancy_pct
                    .unwrap_or(-1.0)
                    .partial_cmp(&a.occupancy_pct.unwrap_or(-1.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });

    let total_sessions = items.len();
    let critical_count = items
        .iter()
        .filter(|i| i.level == ContextHealthLevel::Critical)
        .count();
    let compact_soon_count = items
        .iter()
        .filter(|i| i.level == ContextHealthLevel::CompactSoon)
        .count();
    let watch_count = items
        .iter()
        .filter(|i| i.level == ContextHealthLevel::Watch)
        .count();
    let cache_drop_count = items.iter().filter(|i| i.cache_drop_alert).count();
    items.truncate(limit);

    ContextHealthSummary {
        hours,
        total_sessions,
        critical_count,
        compact_soon_count,
        watch_count,
        cache_drop_count,
        items,
    }
}

fn is_file_read_tool(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "read"
            | "read_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "glob"
            | "grep"
            | "find_by_name"
            | "grep_search"
            | "list_dir"
            | "fast_read_slices"
            | "fast_quick_outline"
            | "fast_batch_search"
    ) || lower.contains("read_file")
        || lower.contains("view_file")
}

fn extract_preview_text_and_len(item: &Value) -> (String, usize) {
    // `transcript::preview` emits flat `{"kind": ..., "text": "<str>", "length"?: <usize>}`
    // (where `length` is present when the full body was truncated). Also tolerate nested objects.
    let raw_text = item
        .get("text")
        .and_then(|v| {
            v.as_str()
                .or_else(|| v.get("text").and_then(Value::as_str))
        })
        .unwrap_or("");
    let total_len = item
        .get("length")
        .and_then(Value::as_u64)
        .or_else(|| {
            item.get("text")
                .and_then(|t| t.get("length").and_then(Value::as_u64))
        })
        .map(|n| n as usize)
        .unwrap_or_else(|| raw_text.chars().count());
    (raw_text.to_owned(), total_len)
}

fn extract_tool_output_len(tool: &serde_json::Map<String, Value>) -> usize {
    // `transcript::preview` emits `{"output": "<str>|null", "outputLength"?: <usize>, "change"?: {"length": <usize>}}`.
    if let Some(len) = tool.get("outputLength").and_then(Value::as_u64) {
        return len as usize;
    }
    if let Some(out) = tool.get("output") {
        if let Some(s) = out.as_str() {
            return s.chars().count();
        }
        if let Some(len) = out.get("length").and_then(Value::as_u64) {
            return len as usize;
        }
        if let Some(s) = out.get("text").and_then(Value::as_str) {
            return s.chars().count();
        }
    }
    tool.get("change")
        .and_then(|c| c.get("length").and_then(Value::as_u64))
        .unwrap_or(0) as usize
}

fn classify_preview_item(item: &Value) -> (&'static str, &'static str, String, usize) {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
    if let Some(img) = item.get("image").and_then(Value::as_object) {
        let bytes = img.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
        let mime = img.get("mime").and_then(Value::as_str).unwrap_or("image");
        // Estimate equivalent token weight (~1 char per 4 image bytes, capped reasonably)
        let weight = (bytes / 4).max(800);
        return ("media", "图片/附件", format!("{mime} ({} KB)", bytes / 1024), weight);
    }
    if let Some(tool) = item.get("tool").and_then(Value::as_object) {
        let name = tool.get("name").and_then(Value::as_str).unwrap_or("tool");
        let summary = tool.get("summary").and_then(Value::as_str).unwrap_or("");
        let out_len = extract_tool_output_len(tool);
        let weight = out_len + summary.chars().count() + name.chars().count();
        let brief = if summary.is_empty() {
            name.to_owned()
        } else {
            format!("{name}: {}", summary.chars().take(68).collect::<String>())
        };
        if is_file_read_tool(name) {
            return ("file_read", "文件读取", brief, weight);
        }
        return ("tool_output", "工具/命令输出", brief, weight);
    }
    let (raw_text, text_len) = extract_preview_text_and_len(item);
    let snippet = raw_text.trim().chars().take(72).collect::<String>();

    if kind.eq_ignore_ascii_case("thought")
        || kind.eq_ignore_ascii_case("reasoning")
        || kind.eq_ignore_ascii_case("thinking")
    {
        return ("reasoning", "推理/思考", snippet, text_len);
    }
    let label = if kind.eq_ignore_ascii_case("user") {
        "对话文本（用户）"
    } else {
        "对话文本（助手）"
    };
    (
        "conversation",
        "对话文本",
        if snippet.is_empty() {
            label.to_owned()
        } else {
            snippet
        },
        text_len,
    )
}

fn read_saved_roots_for_agent(usage_dir: &Path, agent: &str) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    let mut push_unique = |candidate: String| {
        if !candidate.trim().is_empty() && !roots.iter().any(|r| r.eq_ignore_ascii_case(&candidate))
        {
            roots.push(candidate);
        }
    };

    let pref_path = usage_dir.join("preferences.json");
    if let Ok(raw) = fs::read_to_string(&pref_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            for ptr in [
                format!("/sources/added/{agent}"),
                format!("/sources/defaults/{agent}"),
            ] {
                if let Some(arr) = val.pointer(&ptr).and_then(Value::as_array) {
                    for item in arr.iter().filter_map(Value::as_str) {
                        push_unique(item.to_owned());
                    }
                }
            }
        }
    }

    if let Some(home) = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
    {
        let rels: &[&str] = match agent {
            "claude" => &[".claude/projects"],
            "codex" => &[".codex/sessions"],
            "gemini" => &[".gemini/tmp"],
            "antigravity" => &[".gemini/antigravity/brain"],
            "opencode" => &[".local/share/opencode"],
            "copilot" => &[".copilot/session-state"],
            "cursor" => &[".cursor/projects"],
            "qoder" => &[".qoder-cn/projects", ".qoder/projects"],
            "qwen" => &[".qwen/projects", ".qwen/sessions"],
            "kimi" => &[".kimi/sessions"],
            "mimo" => &[".mimo/sessions", ".config/mimocode"],
            "zcode" => &[".zcode/sessions"],
            "continue" => &[".continue/sessions"],
            "cline" => &[".cline/tasks"],
            "roo" => &[".roo/tasks"],
            "trae" => &[".trae/sessions"],
            "windsurf" => &[".codeium/windsurf"],
            "workbuddy" => &[".workbuddy/projects"],
            _ => &[],
        };
        for rel in rels {
            let p = home.join(rel);
            if p.exists() {
                push_unique(p.to_string_lossy().into_owned());
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA").map(std::path::PathBuf::from) {
        let app_rels: &[&str] = match agent {
            "cursor" => &["Cursor/User/globalStorage"],
            "windsurf" => &["Windsurf/User/globalStorage"],
            "trae" => &["Trae/User/globalStorage"],
            "cline" => &["Code/User/globalStorage/saoudrizwan.claude-dev/tasks"],
            "roo" => &["Code/User/globalStorage/rooveterinaryinc.roo-cline/tasks"],
            _ => &[],
        };
        for rel in app_rels {
            let p = appdata.join(rel);
            if p.exists() {
                push_unique(p.to_string_lossy().into_owned());
            }
        }
    }
    roots
}

/// On-demand single-session 5-category bloat attribution + Top 3 heaviest items.
pub fn inspect_session_bloat(
    usage_dir: &Path,
    session_key: &str,
    roots_override: Option<&[String]>,
) -> Result<SessionBloatReport, String> {
    let summary = inspect_context_health(
        usage_dir,
        &ContextHealthFilter {
            session_key: Some(session_key.to_owned()),
            hours: Some(720),
            limit: Some(1),
            ..Default::default()
        },
    );
    let Some(item) = summary.items.into_iter().next() else {
        return Err(format!("SESSION_NOT_FOUND:{session_key}"));
    };

    let roots = match roots_override {
        Some(r) => r.to_vec(),
        None => read_saved_roots_for_agent(usage_dir, &item.agent),
    };
    let preview_val = item.session_id.as_deref().and_then(|sid| {
        transcript::preview(&item.agent, sid, &roots, None, &TranscriptControl::default()).ok()
    });

    let Some(preview) = preview_val else {
        return Ok(SessionBloatReport {
            session_key: item.session_key,
            agent: item.agent,
            title: item.title,
            model: item.model,
            transcript_available: false,
            total_chars: 0,
            categories: Vec::new(),
            top_heavy: Vec::new(),
            fallback_note: Some(
                "当前工具会话原文暂不可读，已按账本记录保留真实上下文占用与缓存命中率。"
                    .to_owned(),
            ),
        });
    };

    let raw_items = preview
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let buckets = [
        ("tool_output", "工具/命令输出"),
        ("file_read", "文件读取"),
        ("conversation", "对话文本"),
        ("reasoning", "推理/思考"),
        ("media", "图片/附件"),
    ];
    let mut totals: HashMap<&'static str, (usize, usize)> = HashMap::new();
    let mut ranked: Vec<(usize, &'static str, &'static str, String, usize)> = Vec::new();
    let mut grand_total = 0usize;

    for (idx, entry) in raw_items.iter().enumerate() {
        let (cat, label, brief, weight) = classify_preview_item(entry);
        if weight == 0 {
            continue;
        }
        grand_total += weight;
        let slot = totals.entry(cat).or_insert((0, 0));
        slot.0 += weight;
        slot.1 += 1;
        ranked.push((idx + 1, cat, label, brief, weight));
    }

    let denom = grand_total.max(1) as f64;
    let mut categories: Vec<BloatCategoryStat> = buckets
        .iter()
        .map(|(cat, label)| {
            let (chars, count) = totals.get(cat).copied().unwrap_or((0, 0));
            BloatCategoryStat {
                category: (*cat).to_owned(),
                label: (*label).to_owned(),
                chars,
                pct: ((chars as f64 / denom) * 1000.0).round() / 10.0,
                item_count: count,
            }
        })
        .collect();
    categories.sort_by(|a, b| b.chars.cmp(&a.chars));

    ranked.sort_by(|a, b| b.4.cmp(&a.4));
    let top_heavy: Vec<HeavyTurnEntry> = ranked
        .into_iter()
        .take(3)
        .map(|(index, cat, label, summary, chars)| HeavyTurnEntry {
            index,
            category: cat.to_owned(),
            label: label.to_owned(),
            summary,
            chars,
            pct: ((chars as f64 / denom) * 1000.0).round() / 10.0,
        })
        .collect();

    Ok(SessionBloatReport {
        session_key: item.session_key,
        agent: item.agent,
        title: item.title,
        model: item.model,
        transcript_available: true,
        total_chars: grand_total,
        categories,
        top_heavy,
        fallback_note: None,
    })
}

fn summarize_preview_items_for_handoff(arr: &[Value]) -> (Vec<String>, Option<String>) {
    let mut recent_user_intents: Vec<String> = Vec::new();
    let mut latest_assistant_conclusion: Option<String> = None;

    for entry in arr {
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
        let (raw_text, _) = extract_preview_text_and_len(entry);
        let text = raw_text.trim();
        if text.is_empty() {
            continue;
        }
        if kind.eq_ignore_ascii_case("user") {
            recent_user_intents.push(text.chars().take(260).collect());
        } else if kind.eq_ignore_ascii_case("assistant") {
            latest_assistant_conclusion = Some(text.chars().take(620).collect());
        }
    }

    if recent_user_intents.len() > 3 {
        recent_user_intents = recent_user_intents.split_off(recent_user_intents.len() - 3);
    }
    (recent_user_intents, latest_assistant_conclusion)
}

/// Extracts at most the last 3 user intents + latest assistant conclusion (capped <= 1500 chars)
/// for lossless cross-Agent handoff bundles.
pub fn extract_session_handoff_excerpt(
    usage_dir: &Path,
    session_key: &str,
    roots_override: Option<&[String]>,
) -> Option<SessionExcerpt> {
    let summary = inspect_context_health(
        usage_dir,
        &ContextHealthFilter {
            session_key: Some(session_key.to_owned()),
            hours: Some(720),
            limit: Some(1),
            ..Default::default()
        },
    );
    let item = summary.items.into_iter().next()?;
    let roots = match roots_override {
        Some(r) => r.to_vec(),
        None => read_saved_roots_for_agent(usage_dir, &item.agent),
    };

    let mut recent_user_intents: Vec<String> = Vec::new();
    let mut latest_assistant_conclusion: Option<String> = None;

    if let Some(sid) = item.session_id.as_deref() {
        if let Ok(preview) =
            transcript::preview(&item.agent, sid, &roots, None, &TranscriptControl::default())
        {
            if let Some(arr) = preview.get("items").and_then(Value::as_array) {
                let (intents, conclusion) = summarize_preview_items_for_handoff(arr);
                recent_user_intents = intents;
                latest_assistant_conclusion = conclusion;
            }
        }
    }

    let mut compact = String::new();
    if !recent_user_intents.is_empty() {
        compact.push_str("最近用户意图：\n");
        for u in &recent_user_intents {
            compact.push_str(&format!("- {u}\n"));
        }
    }
    if let Some(ref c) = latest_assistant_conclusion {
        compact.push_str(&format!("最新助手结论：{c}\n"));
    }
    if compact.is_empty() {
        compact = format!(
            "会话标题：{}（最近上下文 {}）",
            item.title,
            item.latest_context_tokens
                .map(|t| format!("{t} tokens"))
                .unwrap_or_else(|| "未知".to_owned())
        );
    }
    if compact.chars().count() > 1500 {
        let mut cut: String = compact.chars().take(1499).collect();
        cut.push('…');
        compact = cut;
    }

    Some(SessionExcerpt {
        session_key: item.session_key,
        agent: item.agent,
        title: Some(item.title),
        recent_user_intents,
        latest_assistant_conclusion,
        compact_text: compact,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_context_window_is_honest_for_unknown_models() {
        assert_eq!(known_context_window("claude-opus-4-6"), Some(200_000));
        assert_eq!(known_context_window("claude-sonnet-4-5[1m]"), Some(1_000_000));
        assert_eq!(known_context_window("gemini-2.5-pro"), Some(1_000_000));
        assert_eq!(known_context_window("gpt-4.1"), Some(1_047_576));
        assert_eq!(known_context_window("my-local-unlisted-model-v9"), None);
    }

    #[test]
    fn evaluates_occupancy_levels_unknown_limits_and_cache_drop_cliff() {
        // 1. Unknown model must stay None / Unknown (never fabricate 0% or 100%)
        let unknown = evaluate_session_turns(
            "s-unk".to_owned(),
            "opencode".to_owned(),
            None,
            "Custom model".to_owned(),
            None,
            "2026-12-26T00:00:00Z".to_owned(),
            &[TurnSample {
                model: "custom-mystery-llm".to_owned(),
                timestamp: "2026-12-26T00:00:00Z".to_owned(),
                input_uncached: Some(50_000.0),
                cache_read: None,
                cache_write: None,
                request_input_tokens: None,
            }],
        );
        assert_eq!(unknown.latest_context_tokens, Some(50_000));
        assert_eq!(unknown.context_window_limit, None);
        assert_eq!(unknown.occupancy_pct, None);
        assert_eq!(unknown.level, ContextHealthLevel::Unknown);
        assert!(!unknown.cache_drop_alert);

        // 2. High occupancy (160K / 200K = 80%) => CompactSoon
        let compact = evaluate_session_turns(
            "s-hi".to_owned(),
            "claude".to_owned(),
            None,
            "Long refactor".to_owned(),
            Some("E:/repo/helm".to_owned()),
            "2026-12-26T00:00:00Z".to_owned(),
            &[TurnSample {
                model: "claude-sonnet-4-5".to_owned(),
                timestamp: "2026-12-26T00:00:00Z".to_owned(),
                input_uncached: Some(10_000.0),
                cache_read: Some(140_000.0),
                cache_write: Some(10_000.0),
                request_input_tokens: None,
            }],
        );
        assert_eq!(compact.occupancy_pct, Some(80.0));
        assert_eq!(compact.level, ContextHealthLevel::CompactSoon);
        assert!(!compact.cache_drop_alert);

        // 3. Prompt cache drop cliff (90% -> 90% -> 10%) => Critical + cache_drop_alert
        let cliff = evaluate_session_turns(
            "s-cliff".to_owned(),
            "codex".to_owned(),
            None,
            "Broken cache".to_owned(),
            None,
            "2026-12-26T00:00:00Z".to_owned(),
            &[
                TurnSample {
                    model: "gpt-5.2".to_owned(),
                    timestamp: "2026-12-26T00:01:00Z".to_owned(),
                    input_uncached: Some(5_000.0),
                    cache_read: Some(95_000.0),
                    cache_write: Some(0.0),
                    request_input_tokens: None,
                },
                TurnSample {
                    model: "gpt-5.2".to_owned(),
                    timestamp: "2026-12-26T00:02:00Z".to_owned(),
                    input_uncached: Some(8_000.0),
                    cache_read: Some(92_000.0),
                    cache_write: Some(0.0),
                    request_input_tokens: None,
                },
                TurnSample {
                    model: "gpt-5.2".to_owned(),
                    timestamp: "2026-12-26T00:03:00Z".to_owned(),
                    input_uncached: Some(90_000.0),
                    cache_read: Some(10_000.0),
                    cache_write: Some(0.0),
                    request_input_tokens: None,
                },
            ],
        );
        assert!(cliff.cache_drop_alert);
        assert!(cliff.cache_drop_detail.is_some());
        assert_eq!(cliff.level, ContextHealthLevel::Critical);
    }

    #[test]
    fn parses_real_flat_transcript_preview_items_for_bloat_and_handoff() {
        use serde_json::json;
        let items = vec![
            json!({ "kind": "user", "text": "修复真实会话膨胀归因与交接包摘要解析" }),
            json!({ "kind": "thinking", "text": "分析 transcript::preview 输出格式...", "length": 4200 }),
            json!({ "kind": "tool", "tool": { "name": "read_file", "summary": "context_health.rs", "output": "fn a() {}", "outputLength": 9500 } }),
            json!({ "kind": "tool", "tool": { "name": "run_command", "summary": "cargo test", "output": "ok\n", "outputLength": 14000 } }),
            json!({ "kind": "image", "image": { "mime": "image/png", "bytes": 48000 } }),
            json!({ "kind": "assistant", "text": "已按 transcript::preview 顶层 text/length 与 tool.outputLength 对齐解析。" }),
        ];

        let mut by_cat: HashMap<&str, usize> = HashMap::new();
        for item in &items {
            let (cat, _, _, weight) = classify_preview_item(item);
            *by_cat.entry(cat).or_insert(0) += weight;
        }
        assert!(by_cat.get("conversation").copied().unwrap_or(0) > 40);
        assert_eq!(by_cat.get("reasoning").copied().unwrap_or(0), 4200);
        assert!(by_cat.get("file_read").copied().unwrap_or(0) >= 9500);
        assert!(by_cat.get("tool_output").copied().unwrap_or(0) >= 14000);
        assert!(by_cat.get("media").copied().unwrap_or(0) >= 12000);

        let (intents, conclusion) = summarize_preview_items_for_handoff(&items);
        assert_eq!(intents.len(), 1);
        assert!(intents[0].contains("膨胀归因"));
        assert!(conclusion.unwrap().contains("tool.outputLength"));
    }
}
