// The collection scan: listing, stamps, per-file parsing and cross-source
// snapshot folding. Field projection only; no source mutation or network.
use crate::antigravity;
use crate::batch1_extra as extra;
use crate::batch1_sources as batch1;
use crate::extended_sources as extended;
use crate::js_json::stringify;
use crate::normalize::{normalize, number, parse_ts_ms, scalar_string, timing_ms};
use crate::parsed::{object, or, truthy, Parsed};
use crate::pathx as path;
use crate::policy::{self, mtime_ms, read_bytes, sources, Audit};
use crate::sessions::{self, observe};
use crate::sqlite_memory::{query, read_database};
use crate::time::{iso_from_ms, now_ms};
use crate::usage_snapshot::{keep_identity, select_usage_snapshot, CONFLICT};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

fn re_csv_ext() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)\.csv$").unwrap())
}

fn re_ndjson_or_db_ext() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)\.(?:ndjson|db)$").unwrap())
}

fn re_upper_code() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^[A-Z_]+$").unwrap())
}

/// Some WorkBuddy models (e.g. deep-model) report reasoning_tokens 1-4 tokens above completion_tokens
/// even though prompt_tokens + completion_tokens == total_tokens. Clamp tiny tokenizer-boundary drift
/// to the billed output count while keeping genuine contradictions flagged as invalid-reasoning.
fn normalize_workbuddy_usage_rounding(usage: &Value) -> std::borrow::Cow<'_, Value> {
    let out = number(usage.get("output_tokens").or_else(|| usage.get("completion_tokens")));
    let inp = number(usage.get("input_tokens").or_else(|| usage.get("prompt_tokens")));
    let total = number(usage.get("total_tokens"));
    let reas = number(
        usage
            .get("reasoning_output_tokens")
            .or_else(|| usage.get("completion_tokens_details").and_then(|d| d.get("reasoning_tokens")))
            .or_else(|| usage.get("reasoning")),
    );
    if let (Some(i), Some(o), Some(t), Some(r)) = (inp, out, total, reas) {
        if r > o && r - o <= 4 && i + o == t {
            let mut cloned = usage.clone();
            if let Some(obj) = cloned.as_object_mut() {
                if obj.contains_key("reasoning_output_tokens") {
                    obj.insert("reasoning_output_tokens".into(), json!(o));
                }
                if obj.contains_key("reasoning") {
                    obj.insert("reasoning".into(), json!(o));
                }
                if let Some(details) = obj.get_mut("completion_tokens_details").and_then(Value::as_object_mut) {
                    if details.contains_key("reasoning_tokens") {
                        details.insert("reasoning_tokens".into(), json!(o));
                    }
                }
            }
            return std::borrow::Cow::Owned(cloned);
        }
    }
    std::borrow::Cow::Borrowed(usage)
}

const SESSION_SOURCES: [&str; 7] = ["codex", "claude", "opencode", "mimo", "workbuddy", "gemini", "deepseek"];

#[derive(Clone, Default)]
pub struct AgentResult {
    pub records: Vec<Value>,
    pub sessions: Vec<Value>,
    pub detected: bool,
    pub file_count: usize,
    pub skipped: usize,
    pub partial: bool,
    pub errors: Vec<String>,
    pub duration_ms: f64,
}

#[derive(Clone, Default)]
pub struct AgentSummaryOverride {
    pub observed_records: usize,
    pub coverage_start: Option<String>,
    pub coverage_end: Option<String>,
    pub field_known: [usize; 5],
    pub quality_issues: HashMap<String, u64>,
    pub has_non_measured: bool,
}

#[derive(Clone, Default)]
pub struct ScanDeltaInfo {
    pub agent_overrides: HashMap<String, AgentSummaryOverride>,
}

impl AgentResult {
    pub fn to_value(&self) -> Value {
        json!({"records": self.records, "sessions": self.sessions, "detected": self.detected, "fileCount": self.file_count,
            "skipped": self.skipped, "partial": self.partial, "errors": self.errors, "durationMs": self.duration_ms})
    }
}

pub type Scan = indexmap::IndexMap<String, AgentResult>;

pub fn scan_to_value(scan: &Scan) -> Value {
    Value::Object(scan.iter().map(|(agent, result)| (agent.clone(), result.to_value())).collect())
}

fn rows_to_values(rows: Vec<Map<String, Value>>) -> Vec<Value> {
    rows.into_iter().map(Value::Object).collect()
}

fn note(agent: &str, session: Option<&Value>, cwd: Option<&Value>, salt: &str, name: Option<&Value>, seen: &mut Map<String, Value>) {
    if SESSION_SOURCES.contains(&agent) {
        if let Some(entry) = observe(agent, session, cwd, salt, name) {
            sessions::merge(seen, &[entry]);
        }
    }
}

fn claude_iteration_usage(usage: &Value) -> Option<(i64, i64, i64, i64)> {
    let iterations = usage.get("iterations")?.as_array()?;
    let mut input = 0i64;
    let mut output = 0i64;
    let mut read = 0i64;
    let mut write = 0i64;
    let mut saw = false;
    for iteration in iterations {
        if !iteration.is_object() {
            continue;
        }
        if let Some(v) = iteration.get("input_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0) {
            saw = true;
            input += v;
        }
        if let Some(v) = iteration.get("output_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0) {
            saw = true;
            output += v;
        }
        if let Some(v) = iteration.get("cache_read_input_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0) {
            saw = true;
            read += v;
        }
        let mut split_write = 0i64;
        let mut saw_split = false;
        if let Some(split) = iteration.get("cache_creation").filter(|v| v.is_object()) {
            for key in ["ephemeral_5m_input_tokens", "ephemeral_1h_input_tokens"] {
                if let Some(v) = split.get(key).and_then(|v| v.as_i64()).filter(|&v| v >= 0) {
                    saw_split = true;
                    if v > 0 {
                        saw = true;
                        split_write += v;
                    }
                }
            }
        }
        if saw_split && split_write > 0 {
            write += split_write;
        } else if let Some(v) = iteration.get("cache_creation_input_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0) {
            saw = true;
            write += v;
        }
    }
    if saw {
        Some((input, output, read, write))
    } else {
        None
    }
}

fn claude_synthetic(message: &Value) -> bool {
    let Some(usage) = message.get("usage").filter(|u| truthy(Some(u))) else {
        return true;
    };
    if message.get("model").and_then(|v| v.as_str()).map(|s| s.trim().eq_ignore_ascii_case("<synthetic>")).unwrap_or(false) {
        return true;
    }
    if usage.get("speed") == Some(&Value::Null) {
        return true;
    }
    let pos = |k: &str| usage.get(k).and_then(|v| v.as_f64()).is_some_and(|n| n > 0.0);
    let zero = !pos("input_tokens") && !pos("output_tokens") && !pos("cache_read_input_tokens") && !pos("cache_creation_input_tokens");
    let has_split = usage.get("cache_creation").filter(|v| v.is_object()).is_some_and(|split| {
        split.get("ephemeral_5m_input_tokens").and_then(|v| v.as_f64()).is_some_and(|n| n > 0.0)
            || split.get("ephemeral_1h_input_tokens").and_then(|v| v.as_f64()).is_some_and(|n| n > 0.0)
    });
    zero && claude_iteration_usage(usage).is_none() && !has_split
}

fn claude_usage(usage: &Value) -> Value {
    let pos = |k: &str| usage.get(k).and_then(|v| v.as_f64()).is_some_and(|n| n > 0.0);
    let reported = pos("input_tokens") || pos("output_tokens") || pos("cache_read_input_tokens") || pos("cache_creation_input_tokens");
    if reported {
        return usage.clone();
    }
    if let Some((input, output, read, write)) = claude_iteration_usage(usage) {
        let mut copy = usage.clone();
        if let Some(obj) = copy.as_object_mut() {
            obj.insert("input_tokens".into(), json!(input));
            obj.insert("output_tokens".into(), json!(output));
            obj.insert("cache_read_input_tokens".into(), json!(read));
            obj.insert("cache_creation_input_tokens".into(), json!(write));
        }
        return copy;
    }
    if let Some(split) = usage.get("cache_creation").filter(|v| v.is_object()) {
        let w5 = split.get("ephemeral_5m_input_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0).unwrap_or(0);
        let w1 = split.get("ephemeral_1h_input_tokens").and_then(|v| v.as_i64()).filter(|&v| v > 0).unwrap_or(0);
        if w5 + w1 > 0 {
            let mut copy = usage.clone();
            if let Some(obj) = copy.as_object_mut() {
                obj.insert("cache_creation_input_tokens".into(), json!(w5 + w1));
            }
            return copy;
        }
    }
    usage.clone()
}

fn claude_cache_write_1h(usage: &Value) -> i64 {
    if let Some(iterations) = usage.get("iterations").and_then(|v| v.as_array()) {
        let mut sum = 0i64;
        let mut saw = false;
        for iteration in iterations {
            if let Some(v) = iteration.get("cache_creation").and_then(|c| c.get("ephemeral_1h_input_tokens")).and_then(|v| v.as_i64()).filter(|&v| v >= 0) {
                saw = true;
                sum += v;
            }
        }
        if saw {
            return sum;
        }
    }
    usage
        .get("cache_creation")
        .and_then(|c| c.get("ephemeral_1h_input_tokens"))
        .and_then(|v| v.as_i64())
        .filter(|&v| v > 0)
        .unwrap_or(0)
}

fn is_codex_usage_empty(usage: &Value) -> bool {
    let Some(input) = number(usage.get("input_tokens")) else {
        return false;
    };
    let Some(output) = number(usage.get("output_tokens")) else {
        return false;
    };
    input == 0
        && output == 0
        && number(usage.get("cached_input_tokens").filter(|v| !v.is_null()).or_else(|| usage.get("cache_read_input_tokens"))).unwrap_or(0) == 0
        && number(usage.get("cache_write_input_tokens")).unwrap_or(0) == 0
        && number(usage.get("reasoning_output_tokens")).unwrap_or(0) == 0
}

fn normalize_codex_service_tier(value: Option<&Value>) -> Option<&'static str> {
    let s = value.and_then(|v| v.as_str())?;
    match s.trim().to_lowercase().as_str() {
        "default" | "standard" => Some("standard"),
        "fast" | "priority" => Some("fast"),
        "flex" => Some("flex"),
        "ultrafast" => Some("ultrafast"),
        _ => None,
    }
}

fn resolve_codex_model(model: &Value, ts_ms: Option<i64>) -> Value {
    if model.as_str() != Some("codex-auto-review") {
        return model.clone();
    }
    let Some(ms) = ts_ms else {
        return json!("gpt-5");
    };
    let iso = iso_from_ms(ms);
    let date = &iso[..10];
    for (released_on, target) in &crate::model_rules::rules().codex_auto_review_fallbacks {
        if released_on.as_str() <= date {
            return json!(target);
        }
    }
    json!("gpt-5")
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CodexTailState {
    #[serde(default)]
    warnings: Vec<String>,
    seen: Map<String, Value>,
    session: String,
    model: Value,
    entry: Value,
    provider: Option<Value>,
    fork: bool,
    canonical_session: Value,
    previous: Option<Value>,
    previous_signature: Option<String>,
    lane_signatures: HashMap<String, String>,
    seen_tur: bool,
    seen_response_ids: HashSet<String>,
    turn_start_ms: Option<i64>,
    first_token_ms: Option<i64>,
    service_tier: Option<String>,
}

struct CodexParser<'a> {
    salt: &'a str,
    parsed: Parsed,
    seen: Map<String, Value>,
    session: String,
    model: Value,
    entry: Value,
    provider: Option<Value>,
    fork: bool,
    canonical_session: Value,
    previous: Option<Value>,
    previous_signature: Option<String>,
    lane_signatures: HashMap<String, String>,
    seen_tur: bool,
    seen_response_ids: HashSet<String>,
    turn_start_ms: Option<i64>,
    first_token_ms: Option<i64>,
    service_tier: Option<&'static str>,
}

impl<'a> CodexParser<'a> {
    fn new(salt: &'a str, fallback_session: &str) -> Self {
        Self {
            salt,
            parsed: Parsed::new(),
            seen: Map::new(),
            session: fallback_session.to_string(),
            model: json!("unknown"),
            entry: json!("unknown"),
            provider: None,
            fork: false,
            canonical_session: json!(fallback_session),
            previous: None,
            previous_signature: None,
            lane_signatures: HashMap::new(),
            seen_tur: false,
            seen_response_ids: HashSet::new(),
            turn_start_ms: None,
            first_token_ms: None,
            service_tier: None,
        }
    }

    fn from_tail_state(salt: &'a str, state: CodexTailState, prev_records: &[Value]) -> Self {
        let tier_val = state.service_tier.as_deref().map(|s| Value::String(s.to_owned()));
        let service_tier = normalize_codex_service_tier(tier_val.as_ref());
        let mut parsed = Parsed::new();
        parsed.records = prev_records.to_vec();
        parsed.warnings = state.warnings;
        Self {
            salt,
            parsed,
            seen: state.seen,
            session: state.session,
            model: state.model,
            entry: state.entry,
            provider: state.provider,
            fork: state.fork,
            canonical_session: state.canonical_session,
            previous: state.previous,
            previous_signature: state.previous_signature,
            lane_signatures: state.lane_signatures,
            seen_tur: state.seen_tur,
            seen_response_ids: state.seen_response_ids,
            turn_start_ms: state.turn_start_ms,
            first_token_ms: state.first_token_ms,
            service_tier,
        }
    }

    fn finish_with_tail(mut self) -> (Parsed, CodexTailState) {
        self.parsed.sessions = self.seen.values().cloned().collect();
        let warnings = self.parsed.warnings.clone();
        let parsed = self.parsed;
        let state = CodexTailState {
            warnings,
            seen: self.seen,
            session: self.session,
            model: self.model,
            entry: self.entry,
            provider: self.provider,
            fork: self.fork,
            canonical_session: self.canonical_session,
            previous: self.previous,
            previous_signature: self.previous_signature,
            lane_signatures: self.lane_signatures,
            seen_tur: self.seen_tur,
            seen_response_ids: self.seen_response_ids,
            turn_start_ms: self.turn_start_ms,
            first_token_ms: self.first_token_ms,
            service_tier: self.service_tier.map(str::to_owned),
        };
        (parsed, state)
    }

    fn push_response_item(&mut self, row_ts_ms: Option<i64>, ptype: &str, role: &str) {
        if matches!(ptype, "function_call_output" | "custom_tool_call_output") || (ptype == "message" && role == "user") {
            if let Some(ts) = row_ts_ms {
                self.turn_start_ms = Some(ts);
                self.first_token_ms = None;
            }
        } else if matches!(ptype, "reasoning" | "function_call" | "custom_tool_call") || (ptype == "message" && role == "assistant") {
            if self.first_token_ms.is_none() && self.turn_start_ms.is_some() {
                self.first_token_ms = row_ts_ms;
            }
        }
    }

    fn push_object(&mut self, obj: &Value) {
        if !obj.is_object() {
            return;
        }
        let p = obj.get("payload").filter(|v| object(Some(v))).cloned().unwrap_or(json!({}));
        let obj_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let row_ts_ms = parse_ts_ms(obj.get("timestamp"));
        if obj_type == "session_meta" {
            if truthy(p.get("id")) {
                self.session = scalar_string(&p["id"]);
            }
            self.provider = p.get("model_provider").cloned();
            let origin = scalar_string(or(p.get("originator"), p.get("source")).unwrap_or(&json!("")));
            let lower = origin.to_lowercase();
            self.entry = json!(if lower.contains("desktop") || lower.contains("vscode") || lower.contains("app") {
                "desktop"
            } else if lower.contains("cli") {
                "cli"
            } else {
                "unknown"
            });
            self.fork = truthy(p.get("forked_from_id")) || truthy(p.get("forked_from"));
            self.canonical_session = or(p.get("forked_from_id"), p.get("forked_from")).cloned().unwrap_or_else(|| json!(self.session.clone()));
            if truthy(p.get("id")) {
                let mut entry = observe("codex", p.get("id"), p.get("cwd"), self.salt, None);
                let sub_spawn = p
                    .get("source")
                    .and_then(|s| s.get("subagent"))
                    .and_then(|sa| sa.get("thread_spawn").or(Some(sa)));
                let parent_thread = sub_spawn
                    .and_then(|sp| sp.get("parent_thread_id").or_else(|| sp.get("parentThreadId")))
                    .or_else(|| p.get("parent_thread_id"))
                    .and_then(Value::as_str)
                    .filter(|pid| !pid.is_empty() && *pid != self.session);
                if let Some(pid) = parent_thread {
                    if let Some(e) = entry.take() {
                        let role = sub_spawn
                            .and_then(|sp| {
                                sp.get("agent_nickname")
                                    .or_else(|| sp.get("agent_role"))
                                    .or_else(|| sp.get("role"))
                                    .and_then(Value::as_str)
                            })
                            .or_else(|| p.get("agent_role").and_then(Value::as_str));
                        entry = Some(sessions::with_subagent(e, "codex", Some(pid), role, self.salt));
                    }
                }
                if let Some(e) = entry {
                    sessions::merge(&mut self.seen, &[e]);
                }
            }
            return;
        }
        if obj_type == "turn_context" {
            if truthy(p.get("model")) {
                self.model = p["model"].clone();
            }
            if let Some(ts) = row_ts_ms {
                self.turn_start_ms = Some(ts);
                self.first_token_ms = None;
            }
            return;
        }
        if obj_type == "response_item" {
            let ptype = p.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let role = p.get("role").and_then(|v| v.as_str()).unwrap_or("");
            self.push_response_item(row_ts_ms, ptype, role);
            return;
        }
        if obj_type == "event_msg" {
            let ptype = p.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if ptype == "thread_settings_applied" {
                if let Some(ts) = p.get("thread_settings").filter(|v| object(Some(v))) {
                    if truthy(ts.get("model")) {
                        self.model = ts["model"].clone();
                    }
                    if truthy(ts.get("model_provider_id")) {
                        self.provider = ts.get("model_provider_id").cloned();
                    }
                    if let Some(raw_tier) = ts.get("service_tier") {
                        if raw_tier.is_string() {
                            self.service_tier = normalize_codex_service_tier(Some(raw_tier));
                        } else {
                            self.service_tier = None;
                        }
                    }
                    if truthy(ts.get("cwd")) {
                        note("codex", Some(&json!(self.session.clone())), ts.get("cwd"), self.salt, None, &mut self.seen);
                    }
                }
                return;
            }
            if matches!(ptype, "user_message" | "task_started") {
                if let Some(ts) = row_ts_ms {
                    self.turn_start_ms = Some(ts);
                    self.first_token_ms = None;
                }
                return;
            }
            if ptype == "agent_reasoning" {
                if self.first_token_ms.is_none() && self.turn_start_ms.is_some() {
                    self.first_token_ms = row_ts_ms;
                }
                return;
            }
            if ptype == "item_completed" {
                if self.first_token_ms.is_none() {
                    if let (Some(start), Some(started)) = (self.turn_start_ms, parse_ts_ms(p.get("started_at_ms"))) {
                        if started >= start {
                            self.first_token_ms = Some(started);
                        }
                    }
                }
                return;
            }
        }
        if obj_type == "token_usage_record" {
            let Some(usage) = p.get("usage").filter(|v| object(Some(v))) else {
                return;
            };
            if is_codex_usage_empty(usage) {
                return;
            }
            self.seen_tur = true;
            if truthy(p.get("model")) {
                self.model = p["model"].clone();
            }
            if truthy(p.get("model_provider_id")) {
                self.provider = p.get("model_provider_id").cloned();
            }
            let response_id = p.get("response_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            if let Some(rid) = response_id {
                if !self.seen_response_ids.insert(rid.to_string()) {
                    return;
                }
            }
            let canon_id = scalar_string(or(Some(&self.canonical_session), Some(&json!(self.session.clone()))).unwrap());
            let id = match response_id {
                Some(rid) => format!("tur:{canon_id}:{rid}"),
                None => stringify(&json!(["tur", or(Some(&self.canonical_session), Some(&json!(self.session.clone()))), obj.get("timestamp"), usage])),
            };
            let duration_ms = row_ts_ms.and_then(|ts| self.turn_start_ms.map(|start| ts - start));
            let ttft_ms = self.first_token_ms.and_then(|ft| self.turn_start_ms.map(|start| ft - start));
            let tier = match p.get("service_tier") {
                Some(v) if v.is_string() => normalize_codex_service_tier(Some(v)),
                _ => self.service_tier,
            };
            let model = resolve_codex_model(&self.model, row_ts_ms);
            let record = normalize(
                "codex",
                usage,
                &json!({"session": self.session, "model": model, "entry": self.entry, "provider": self.provider, "time": obj.get("timestamp"), "id": id, "durationMs": duration_ms, "firstTokenMs": ttft_ms}),
                self.salt,
                "inclusive",
            );
            self.turn_start_ms = None;
            self.first_token_ms = None;
            if let Some(mut record) = record {
                record["requestInputTokens"] = json!(number(usage.get("input_tokens")));
                record["accountingKind"] = json!("token-usage-record");
                if let Some(tier) = tier {
                    record["serviceTier"] = json!(tier);
                }
                self.parsed.records.push(record);
            }
            return;
        }
        if obj_type != "event_msg" || p.get("type").and_then(|v| v.as_str()) != Some("token_count") || !truthy(p.get("info")) {
            return;
        }
        if self.seen_tur {
            return;
        }
        let info = &p["info"];
        if truthy(info.get("model")) || truthy(info.get("model_name")) {
            self.model = or(info.get("model"), info.get("model_name")).cloned().unwrap();
        }
        let cumulative = info.get("total_token_usage").filter(|v| truthy(Some(v))).cloned();
        let last = info.get("last_token_usage").filter(|v| truthy(Some(v))).cloned();
        let signature = stringify(&json!([cumulative, last]));
        let lane = scalar_string(
            or(p.get("rate_limits").and_then(|r| r.get("limit_id")), or(p.get("limit_id"), Some(&json!("default")))).unwrap(),
        );
        if let Some(cumulative) = &cumulative {
            if self.previous_signature.as_deref() == Some(signature.as_str()) || self.lane_signatures.get(&lane).map(|s| s == &signature).unwrap_or(false) {
                self.previous = Some(cumulative.clone());
                return;
            }
        }
        self.previous_signature = Some(signature.clone());
        if cumulative.is_some() {
            self.lane_signatures.insert(lane, signature);
        }
        let mut usage = last.clone();
        if usage.is_none() {
            if let Some(cumulative) = &cumulative {
                if !(self.fork && self.previous.is_none()) {
                    let mut built = Map::new();
                    let reset = self.previous.as_ref().map(|prev| cumulative.get("total_tokens").and_then(|v| v.as_f64()).unwrap_or(f64::NAN) < prev.get("total_tokens").and_then(|v| v.as_f64()).unwrap_or(f64::NAN)).unwrap_or(false);
                    if let Some(entries) = cumulative.as_object() {
                        for (key, value) in entries {
                            if let Some(value) = number(Some(value)) {
                                let base = if reset { 0 } else { self.previous.as_ref().and_then(|prev| prev.get(key)).and_then(|v| v.as_f64()).unwrap_or(0.0) as i64 };
                                built.insert(key.clone(), json!((value - base).max(0)));
                            }
                        }
                    }
                    usage = Some(Value::Object(built));
                }
            }
        }
        self.previous = cumulative.clone().or(self.previous.take());
        let Some(usage) = usage else {
            return;
        };
        if is_codex_usage_empty(&usage) {
            return;
        }
        let id = stringify(&json!([or(Some(&self.canonical_session), Some(&json!(self.session.clone()))), obj.get("timestamp"), cumulative.clone().unwrap_or_else(|| usage.clone())]));
        let duration_ms = row_ts_ms.and_then(|ts| self.turn_start_ms.map(|start| ts - start));
        let ttft_ms = self.first_token_ms.and_then(|ft| self.turn_start_ms.map(|start| ft - start));
        let tier = match p.get("service_tier") {
            Some(v) if v.is_string() => normalize_codex_service_tier(Some(v)),
            _ => self.service_tier,
        };
        let model = resolve_codex_model(&self.model, row_ts_ms);
        let record = normalize(
            "codex",
            &usage,
            &json!({"session": self.session, "model": model, "entry": self.entry, "provider": self.provider, "time": obj.get("timestamp"), "id": id, "durationMs": duration_ms, "firstTokenMs": ttft_ms}),
            self.salt,
            "inclusive",
        );
        self.turn_start_ms = None;
        self.first_token_ms = None;
        if let Some(mut record) = record {
            record["requestInputTokens"] = match &last {
                Some(last) => json!(number(last.get("input_tokens"))),
                None => Value::Null,
            };
            if let Some(tier) = tier {
                record["serviceTier"] = json!(tier);
            }
            self.parsed.records.push(record);
        }
    }

    fn finish(mut self) -> Parsed {
        self.parsed.sessions = self.seen.values().cloned().collect();
        self.parsed
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ClaudeTailState {
    #[serde(default)]
    warnings: Vec<String>,
    seen: Map<String, Value>,
    current: Option<String>,
    claude_anchors: HashMap<String, i64>,
    claude_msg_anchors: HashMap<String, i64>,
}

impl ClaudeTailState {
    fn push_object(&mut self, obj: &Value, salt: &str, fallback_session: &str, records: &mut Vec<Value>) {
        if !obj.is_object() {
            return;
        }
        let message = obj.get("message");
        let row_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let row_ts_ms = parse_ts_ms(obj.get("timestamp"));
        if let Some(Value::String(id)) = obj.get("sessionId") {
            self.current = Some(id.clone());
            note("claude", Some(&json!(id)), obj.get("cwd"), salt, None, &mut self.seen);
        }
        let sid = obj
            .get("sessionId")
            .and_then(|v| v.as_str())
            .or(self.current.as_deref())
            .unwrap_or(fallback_session)
            .to_string();
        if row_type == "custom-title" {
            let target = match obj.get("sessionId") {
                Some(Value::String(id)) => json!(id),
                _ => json!(self.current.clone().unwrap_or_else(|| fallback_session.to_string())),
            };
            note("claude", Some(&target), None, salt, obj.get("customTitle"), &mut self.seen);
            return;
        }
        if row_type == "summary" {
            if let Some(summary) = obj.get("summary").filter(|v| v.is_string()) {
                let target = match obj.get("sessionId") {
                    Some(Value::String(id)) => json!(id),
                    _ => json!(self.current.clone().unwrap_or_else(|| fallback_session.to_string())),
                };
                let has_title = observe("claude", Some(&target), None, salt, None)
                    .and_then(|entry| entry.get("key").and_then(|v| v.as_str()).map(str::to_owned))
                    .and_then(|key| self.seen.get(&key))
                    .and_then(|entry| entry.get("title"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| !t.is_empty());
                if !has_title {
                    note("claude", Some(&target), None, salt, Some(summary), &mut self.seen);
                }
            }
            return;
        }
        if row_type != "assistant" {
            if let Some(ts) = row_ts_ms {
                self.claude_anchors.insert(sid, ts);
            }
            return;
        }
        let raw_usage = match message.and_then(|m| m.get("usage")) {
            Some(usage) if truthy(Some(usage)) => usage,
            _ => return,
        };
        if message.is_none_or(claude_synthetic) {
            return;
        }
        let usage = claude_usage(raw_usage);
        let msg_id = message
            .and_then(|m| m.get("id"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let start = if let Some(mid) = msg_id {
            let key = format!("{sid}\0{mid}");
            if let Some(&anchored) = self.claude_msg_anchors.get(&key) {
                Some(anchored)
            } else if let Some(s) = self.claude_anchors.remove(&sid) {
                self.claude_msg_anchors.insert(key, s);
                Some(s)
            } else {
                None
            }
        } else {
            self.claude_anchors.remove(&sid)
        };
        let duration_ms = row_ts_ms.and_then(|ts| start.map(|s| ts - s));
        let record = normalize(
            "claude",
            &usage,
            &json!({"id": or(message.and_then(|m| m.get("id")), obj.get("uuid")),
                "session": or(obj.get("sessionId"), Some(&json!(fallback_session))),
                "model": message.and_then(|m| m.get("model")), "time": obj.get("timestamp"), "entry": "cli",
                "durationMs": duration_ms}),
            salt,
            "exclusive",
        );
        if let Some(mut record) = record {
            if let Some(inp) = record.get("inputUncached").and_then(|v| v.as_i64()) {
                let cr = record.get("cacheRead").and_then(|v| v.as_i64()).unwrap_or(0);
                let cw = record.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(0);
                record["requestInputTokens"] = json!(inp + cr + cw);
            }
            let write_1h = claude_cache_write_1h(&usage);
            if write_1h > 0 {
                let cw = record.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(write_1h);
                record["cacheWrite1h"] = json!(write_1h.min(cw));
            }
            records.push(record);
        }
    }

    fn materialize(&self, records: Vec<Value>) -> Parsed {
        let mut parsed = Parsed::new();
        parsed.records = records;
        parsed.warnings = self.warnings.clone();
        parsed.sessions = self.seen.values().cloned().collect();
        parsed
    }
}

pub fn parse_objects(agent: &str, objects: &[Value], salt: &str, fallback_session: &str) -> Parsed {
    if agent == "kilo" {
        return extra::kilo(objects, salt);
    }
    if agent == "gemini" {
        return extended::gemini(objects, salt, fallback_session);
    }
    if agent == "cursor" {
        return extended::cursor(objects, salt);
    }
    if agent == "codex" {
        let mut parser = CodexParser::new(salt, fallback_session);
        for obj in objects {
            parser.push_object(obj);
        }
        return parser.finish();
    }
    if agent == "claude" {
        let mut state = ClaudeTailState::default();
        let mut records = Vec::new();
        for obj in objects {
            state.push_object(obj, salt, fallback_session, &mut records);
        }
        return state.materialize(records);
    }
    let mut parsed = Parsed::new();
    let mut seen = Map::new();
    for obj in objects {
        if !obj.is_object() {
            continue;
        }
        if agent == "workbuddy" {
            let data = obj.get("providerData");
            if let Some(Value::String(_)) = obj.get("cwd") {
                note(agent, or(obj.get("sessionId"), Some(&json!(fallback_session))), obj.get("cwd"), salt, None, &mut seen);
            }
            let usage = or(data.and_then(|d| d.get("rawUsage")), or(data.and_then(|d| d.get("usage")), obj.get("usage")));
            let usage = match usage {
                Some(usage) if truthy(Some(usage)) => usage,
                _ => continue,
            };
            let duration_val = or(
                or(data.and_then(|d| d.get("durationMs")), data.and_then(|d| d.get("latencyMs"))),
                or(obj.get("durationMs"), obj.get("latencyMs")),
            )
            .cloned();
            let ft_val = or(
                or(data.and_then(|d| d.get("firstTokenMs")), data.and_then(|d| d.get("ttftMs"))),
                or(obj.get("firstTokenMs"), obj.get("ttftMs")),
            )
            .cloned();
            let cleaned_usage = normalize_workbuddy_usage_rounding(usage);
            let record = normalize(
                agent,
                cleaned_usage.as_ref(),
                &json!({"id": or(data.and_then(|d| d.get("messageId")), obj.get("id")),
                    "model": or(data.and_then(|d| d.get("requestModelId")), obj.get("model")),
                    "time": obj.get("timestamp"), "session": or(obj.get("sessionId"), Some(&json!(fallback_session))),
                    "durationMs": timing_ms(duration_val.as_ref()),
                    "firstTokenMs": timing_ms(ft_val.as_ref())}),
                salt,
                "inclusive",
            );
            if let Some(mut record) = record {
                if let Some(inp) = record.get("inputUncached").and_then(|v| v.as_i64()) {
                    let cr = record.get("cacheRead").and_then(|v| v.as_i64()).unwrap_or(0);
                    let cw = record.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(0);
                    record["requestInputTokens"] = json!(inp + cr + cw);
                }
                parsed.records.push(record);
            }
        } else {
            if obj.get("role").and_then(|v| v.as_str()) != Some("assistant") || !truthy(obj.get("tokens")) {
                continue;
            }
            note(agent, or(obj.get("sessionID"), obj.get("session_id")), None, salt, None, &mut seen);
            let created_ms = parse_ts_ms(obj.get("time").and_then(|t| t.get("created")));
            let completed_ms = parse_ts_ms(obj.get("time").and_then(|t| t.get("completed")));
            let duration_ms = match (created_ms, completed_ms) {
                (Some(c), Some(d)) => Some(d - c),
                _ => None,
            };
            let record = normalize(
                agent,
                &obj["tokens"],
                &json!({"id": obj.get("id"),
                    "session": or(obj.get("sessionID"), or(obj.get("session_id"), Some(&json!(fallback_session)))),
                    "model": or(obj.get("modelID"), or(obj.get("model").and_then(|m| m.get("id")), obj.get("model"))),
                    "provider": or(obj.get("providerID"), obj.get("model").and_then(|m| m.get("providerID"))),
                    "time": obj.get("time").and_then(|t| t.get("created")).filter(|v| !v.is_null()).or_else(|| obj.get("timestamp")),
                    "entry": or(obj.get("entry"), Some(&json!("unknown"))),
                    "durationMs": duration_ms}),
                salt,
                "exclusive",
            );
            if let Some(mut record) = record {
                if let Some(inp) = record.get("inputUncached").and_then(|v| v.as_i64()) {
                    let cr = record.get("cacheRead").and_then(|v| v.as_i64()).unwrap_or(0);
                    let cw = record.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(0);
                    record["requestInputTokens"] = json!(inp + cr + cw);
                }
                parsed.records.push(record);
            }
        }
    }
    parsed.sessions = seen.values().cloned().collect();
    parsed
}

fn session_rows(agent: &str, db: &rusqlite::Connection, table: &str, column: &str, salt: &str) -> Result<Vec<Value>, String> {
    let tables: HashSet<String> = query(db, "SELECT name FROM sqlite_master WHERE type='table'")?.iter().filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
    if !tables.contains(table) {
        return Ok(Vec::new());
    }
    let columns: HashSet<String> = query(db, &format!("PRAGMA table_info(\"{table}\")"))?.iter().filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
    if !columns.contains("id") || !columns.contains(column) {
        return Ok(Vec::new());
    }
    let custom_title_col = if columns.contains("custom_title") { "\"custom_title\"" } else { "NULL AS \"custom_title\"" };
    let title_col = if columns.contains("title") { "\"title\"" } else { "NULL AS \"title\"" };
    let parent_col = if columns.contains("parent_id") { "\"parent_id\"" } else { "NULL AS \"parent_id\"" };
    let mut found = Map::new();
    for row in query(db, &format!("SELECT id, \"{column}\" AS directory, {custom_title_col}, {title_col}, {parent_col} FROM \"{table}\""))? {
        let chosen_title = sessions::title(row.get("custom_title"))
            .or_else(|| sessions::title(row.get("title")))
            .map(Value::String);
        if let Some(mut entry) = observe(agent, row.get("id"), row.get("directory"), salt, chosen_title.as_ref()) {
            let sid = row.get("id").and_then(Value::as_str).unwrap_or("");
            if let Some(pid) = row.get("parent_id").and_then(Value::as_str).filter(|p| !p.is_empty() && *p != sid) {
                entry = sessions::with_subagent(entry, agent, Some(pid), chosen_title.as_ref().and_then(Value::as_str), salt);
            }
            sessions::merge(&mut found, &[entry]);
        }
    }
    Ok(found.values().cloned().collect())
}

fn parse_codex_state_db(db: &rusqlite::Connection, salt: &str) -> Result<Parsed, String> {
    let tables: HashSet<String> = query(db, "SELECT name FROM sqlite_master WHERE type='table'")?
        .iter()
        .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    if !tables.contains("threads") {
        return Ok(Parsed::new());
    }
    let columns: HashSet<String> = query(db, "PRAGMA table_info(\"threads\")")?
        .iter()
        .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    if !columns.contains("id") || !columns.contains("tokens_used") {
        return Ok(Parsed::new());
    }
    let pick_col = |name: &str| -> String {
        if columns.contains(name) {
            format!("\"{name}\"")
        } else {
            format!("NULL AS \"{name}\"")
        }
    };
    let select = [
        "id",
        "tokens_used",
        "model",
        "model_provider",
        "originator",
        "source",
        "parent_thread_id",
        "agent_nickname",
        "agent_role",
        "cwd",
        "name",
        "title",
        "created_at",
        "created_at_ms",
        "updated_at",
        "updated_at_ms",
    ]
    .into_iter()
    .map(pick_col)
    .collect::<Vec<_>>()
    .join(", ");
    let mut parsed = Parsed::new();
    let mut found = Map::new();
    for row in query(db, &format!("SELECT {select} FROM \"threads\""))? {
        let Some(id_val) = row.get("id").filter(|v| truthy(Some(v))) else {
            continue;
        };
        let id_str_meta = scalar_string(id_val);
        let chosen_title = sessions::title(row.get("name"))
            .or_else(|| sessions::title(row.get("title")))
            .map(Value::String);
        if let Some(mut meta) = observe("codex", Some(id_val), row.get("cwd"), salt, chosen_title.as_ref()) {
            let source_json = row
                .get("source")
                .and_then(Value::as_str)
                .filter(|s| s.trim_start().starts_with('{'))
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let sub_spawn = source_json
                .as_ref()
                .and_then(|v| v.get("subagent"))
                .and_then(|sa| sa.get("thread_spawn").or(Some(sa)));
            let parent_tid = row
                .get("parent_thread_id")
                .and_then(Value::as_str)
                .or_else(|| sub_spawn.and_then(|sp| sp.get("parent_thread_id").and_then(Value::as_str)))
                .filter(|p| !p.is_empty() && *p != id_str_meta);
            if let Some(pid) = parent_tid {
                let role = row
                    .get("agent_nickname")
                    .and_then(Value::as_str)
                    .or_else(|| row.get("agent_role").and_then(Value::as_str))
                    .or_else(|| sub_spawn.and_then(|sp| sp.get("agent_nickname").or_else(|| sp.get("agent_role")).and_then(Value::as_str)));
                meta = sessions::with_subagent(meta, "codex", Some(pid), role, salt);
            }
            sessions::merge(&mut found, &[meta]);
        }
        let tokens_used = number(row.get("tokens_used"));
        if !tokens_used.is_some_and(|n| n > 0) {
            continue;
        }
        let id_str = scalar_string(id_val);
        if id_str.is_empty() {
            continue;
        }
        let time_ms = [
            row.get("created_at_ms"),
            row.get("created_at"),
            row.get("updated_at_ms"),
            row.get("updated_at"),
        ]
        .into_iter()
        .find_map(|v| parse_ts_ms(v).filter(|ms| *ms > 0));
        let Some(time_ms) = time_ms else {
            continue;
        };
        let origin = scalar_string(
            or(row.get("originator").filter(|v| truthy(Some(v))), row.get("source"))
                .unwrap_or(&json!("")),
        );
        let lower = origin.to_lowercase();
        let entry = if lower.contains("desktop") || lower.contains("vscode") || lower.contains("app") {
            "desktop"
        } else if lower.contains("cli") || lower.contains("exec") {
            "cli"
        } else {
            "unknown"
        };
        let model = row
            .get("model")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown");
        let provider = row
            .get("model_provider")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!(s));
        let record = normalize(
            "codex",
            &json!({"total_tokens": row.get("tokens_used")}),
            &json!({
                "id": format!("aggregate:{id_str}"),
                "session": id_str,
                "time": time_ms,
                "model": model,
                "provider": provider,
                "entry": entry,
            }),
            salt,
            "inclusive",
        );
        if let Some(mut record) = record {
            record["accountingKind"] = json!("session-aggregate");
            parsed.records.push(record);
        }
    }
    parsed.sessions = found.values().cloned().collect();
    Ok(parsed)
}

pub fn parse_database(agent: &str, file: &str, salt: &str, audit: &mut Audit) -> Result<Parsed, String> {
    read_database(file, audit, &mut |db| {
        if agent == "codex" {
            return parse_codex_state_db(db, salt);
        }
        if agent == "qoder" {
            let tables: HashSet<String> = query(db, "SELECT name FROM sqlite_master WHERE type='table'")?
                .iter()
                .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(str::to_owned))
                .collect();
            if !tables.contains("chat_message") {
                return Ok(Parsed::new());
            }
            let columns: HashSet<String> = query(db, "PRAGMA table_info(\"chat_message\")")?
                .iter()
                .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(str::to_owned))
                .collect();
            if !columns.contains("id") || !columns.contains("token_info") {
                return Ok(Parsed::new());
            }
            let select = ["id", "session_id", "token_info", "model_info", "gmt_create"]
                .iter()
                .map(|name| {
                    if columns.contains(*name) {
                        format!("\"{name}\"")
                    } else {
                        format!("NULL AS \"{name}\"")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let where_clause = if columns.contains("role") {
                "WHERE role = 'assistant' AND token_info IS NOT NULL AND token_info <> ''"
            } else {
                "WHERE token_info IS NOT NULL AND token_info <> ''"
            };
            let rows = rows_to_values(query(db, &format!("SELECT {select} FROM \"chat_message\" {where_clause}"))?);
            return Ok(extra::qoder_database(&rows, salt));
        }
        if agent == "continue" {
            return Ok(extra::continue_rows(&rows_to_values(query(db, "SELECT id, model, provider, tokens_prompt, tokens_generated, timestamp FROM tokens_generated")?), salt));
        }
        if agent == "kilo" {
            let mut parsed = extra::kilo_database(&rows_to_values(query(db, "SELECT id, session_id, data FROM message")?), salt);
            parsed.sessions = session_rows(agent, db, "session", "directory", salt)?;
            return Ok(parsed);
        }
        if agent == "cursor" {
            let mut parsed = Parsed::new();
            let mut invalid = false;
            for row in query(db, "SELECT run_id, agent_id, model, created_at, started_at, usage_json FROM runs WHERE usage_json IS NOT NULL")? {
                let usage: Value = match row.get("usage_json").and_then(|v| v.as_str()).and_then(|text| serde_json::from_str(text).ok()) {
                    Some(usage) => usage,
                    None => {
                        invalid = true;
                        continue;
                    }
                };
                let object = json!({"runId": row.get("run_id"), "agentId": row.get("agent_id"), "model": {"id": row.get("model")},
                    "createdAt": row.get("created_at"), "startedAt": row.get("started_at"), "usage": usage});
                let single = extended::cursor(&[object], salt);
                parsed.records.extend(single.records);
                if single.warnings.iter().any(|w| w == "SOURCE_ROW_INVALID") {
                    invalid = true;
                }
            }
            if invalid {
                parsed.warn("SOURCE_ROW_INVALID");
            }
            return Ok(parsed);
        }
        if agent == "zcode" {
            let columns: HashSet<String> = query(db, "PRAGMA table_info(model_usage)")?
                .into_iter()
                .filter_map(|row| row.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
                .collect();
            let wanted = [
                "id",
                "session_id",
                "provider_id",
                "model_id",
                "started_at",
                "completed_at",
                "first_token_at",
                "time_to_first_token_ms",
                "input_tokens",
                "output_tokens",
                "reasoning_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "provider_total_tokens",
                "computed_total_tokens",
            ];
            let projection: Vec<String> = wanted
                .iter()
                .map(|name| if columns.contains(*name) { (*name).to_string() } else { format!("NULL AS \"{name}\"") })
                .collect();
            let sql = format!("SELECT {} FROM model_usage", projection.join(", "));
            let mut parsed = extended::zcode(&rows_to_values(query(db, &sql)?), salt);
            parsed.sessions = session_rows(agent, db, "session", "directory", salt)?;
            return Ok(parsed);
        }
        if agent == "workbuddy" {
            let mut parsed = Parsed::new();
            for row in query(db, "SELECT session_id, used, updated_at FROM session_usage WHERE used IS NOT NULL")? {
                let record = normalize(
                    agent,
                    &json!({"total_tokens": row.get("used")}),
                    &json!({"id": format!("aggregate:{}", row.get("session_id").and_then(|v| v.as_str()).unwrap_or("")),
                        "session": row.get("session_id"), "time": row.get("updated_at"), "model": "unknown"}),
                    salt,
                    "inclusive",
                );
                if let Some(mut record) = record {
                    record["accountingKind"] = json!("session-aggregate");
                    parsed.records.push(record);
                }
            }
            parsed.sessions = session_rows(agent, db, "sessions", "cwd", salt)?;
            return Ok(parsed);
        }
        let tables: HashSet<String> = query(db, "SELECT name FROM sqlite_master WHERE type='table'")?.iter().filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
        let mut rows = Vec::new();
        if tables.contains("message") {
            rows.extend(query(db, "SELECT id, session_id, data FROM message")?);
        }
        if tables.contains("session_message") {
            rows.extend(query(db, "SELECT id, session_id, data, type FROM session_message WHERE type='assistant'")?);
        }
        if !tables.contains("message") && !tables.contains("session_message") {
            return Err("DATABASE_SCHEMA_UNSUPPORTED".to_string());
        }
        let versions: HashMap<String, String> = if agent == "mimo" && tables.contains("session") {
            query(db, "SELECT id, version FROM session")?
                .iter()
                .filter_map(|r| Some((r.get("id")?.as_str()?.to_string(), r.get("version")?.as_str()?.to_string())))
                .collect()
        } else {
            HashMap::new()
        };
        let mut objects = Vec::new();
        let mut invalid = false;
        for row in &rows {
            let data: Value = match row.get("data").and_then(|v| v.as_str()).and_then(|text| serde_json::from_str(text).ok()) {
                Some(data) => data,
                None => {
                    invalid = true;
                    continue;
                }
            };
            if !object(Some(&data)) {
                invalid = true;
                continue;
            }
            let mut obj = data.as_object().cloned().unwrap_or_default();
            let role = data.get("role").filter(|v| truthy(Some(v))).cloned().or_else(|| row.get("type").cloned());
            if let Some(role) = role {
                obj.insert("role".into(), role);
            }
            let id = data.get("id").filter(|v| truthy(Some(v))).cloned().or_else(|| row.get("id").cloned());
            if let Some(id) = id {
                obj.insert("id".into(), id);
            }
            obj.insert("session_id".into(), row.get("session_id").cloned().unwrap_or(Value::Null));
            let version = row.get("session_id").and_then(|v| v.as_str()).and_then(|id| versions.get(id));
            obj.insert("entry".into(), json!(match version {
                Some(version) if version.starts_with("desktop-") => "desktop",
                Some(_) => "cli",
                None => "unknown",
            }));
            objects.push(Value::Object(obj));
        }
        let mut parsed = parse_objects(agent, &objects, salt, "database");
        if agent == "opencode" || agent == "mimo" {
            let mut meta_by_id: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
            for table_name in ["session", "session_v2"] {
                if !tables.contains(table_name) {
                    continue;
                }
                let columns: HashSet<String> = query(db, &format!("PRAGMA table_info(\"{table_name}\")"))?
                    .iter()
                    .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
                    .collect();
                if !columns.contains("directory") {
                    continue;
                }
                let sql = format!(
                    "SELECT id, directory{} FROM \"{table_name}\"",
                    if columns.contains("title") { ", title" } else { "" }
                );
                for r in query(db, &sql)? {
                    let Some(id) = r.get("id").and_then(|v| v.as_str()) else { continue };
                    let dir = sessions::directory(r.get("directory"));
                    let ttl = sessions::title(r.get("title"));
                    let entry = meta_by_id.entry(id.to_string()).or_insert((None, None));
                    if dir.is_some() {
                        entry.0 = dir;
                    }
                    if ttl.is_some() {
                        entry.1 = ttl;
                    }
                }
            }
            if !meta_by_id.is_empty() {
                parsed.sessions = parsed
                    .sessions
                    .iter()
                    .map(|entry| {
                        let meta = entry.get("id").and_then(|v| v.as_str()).and_then(|id| meta_by_id.get(id));
                        let mut next = entry.as_object().cloned().unwrap_or_default();
                        let cwd = meta
                            .and_then(|(d, _)| d.clone())
                            .or_else(|| entry.get("cwd").filter(|v| !v.is_null()).and_then(|v| v.as_str()).map(|s| s.to_string()));
                        next.insert("cwd".into(), json!(cwd));
                        let title = meta
                            .and_then(|(_, t)| t.clone())
                            .or_else(|| entry.get("title").filter(|v| !v.is_null()).and_then(|v| v.as_str()).map(|s| s.to_string()));
                        next.insert("title".into(), json!(title));
                        Value::Object(next)
                    })
                    .collect();
            }
        }
        if invalid {
            parsed.warn("SOURCE_ROW_INVALID");
        }
        Ok(parsed)
    })
}

pub fn file_stamp(file: &str, agent: &str) -> Result<String, String> {
    let stat = fs_metadata(file)?;
    let mut stamp = format!("{}:{}", stat.len(), stringify(&json!(mtime_ms(&stat))));
    if file.ends_with(".db") || file.ends_with(".sqlite") {
        match fs_metadata(&format!("{file}-wal")) {
            Ok(wal) => stamp += &format!("|wal:{}:{}", wal.len(), stringify(&json!(mtime_ms(&wal)))),
            Err(code) if code == "ENOENT" => {}
            Err(code) => return Err(code),
        }
    }
    if agent == "antigravity" {
        for companion in antigravity::companions(file) {
            match file_stamp(&companion, "") {
                Ok(inner) => stamp += &format!("|db:{inner}"),
                Err(code) if code == "ENOENT" => {}
                Err(code) => return Err(code),
            }
        }
    }
    Ok(stamp)
}

fn fs_metadata(file: &str) -> Result<std::fs::Metadata, String> {
    std::fs::metadata(file).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "ENOENT".to_string() } else { "SOURCE_UNREADABLE".to_string() })
}

fn continue_indexes(selected_roots: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Value::Array(roots)) = selected_roots.get("continue") {
        for root in roots.iter().filter_map(|v| v.as_str()) {
            if path::basename(root) != "devdata.sqlite" {
                continue;
            }
            let dir = path::join(&[&path::dirname(&path::dirname(root)), "sessions"]);
            if let Ok(listed) = policy::files_under("transcript:continue-index", &dir, &mut Audit::new(), None) {
                for file in listed.files {
                    if path::dirname(&file) == dir {
                        out.push(file);
                    }
                }
            }
        }
    }
    out
}

fn continue_sessions(selected_roots: &Value, salt: &str, audit: &mut Audit) -> Vec<Value> {
    use std::sync::Mutex;
    type ContinueCache = HashMap<String, (String, Vec<Value>)>;
    static CACHE: OnceLock<Mutex<ContinueCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    let mut seen = Vec::new();
    for file in continue_indexes(selected_roots) {
        let stamp = file_stamp(&file, "continue").ok();
        let cache_key = format!("{salt}\0{file}");
        if let Some(ref st) = stamp {
            if let Ok(guard) = cache.lock() {
                if let Some((cached_st, cached_rows)) = guard.get(&cache_key) {
                    if cached_st == st {
                        seen.extend(cached_rows.iter().cloned());
                        continue;
                    }
                }
            }
        }
        let rows: Value = match read_bytes(&file, audit).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            Some(rows) => rows,
            None => continue,
        };
        let mut per_file = Vec::new();
        if let Some(Value::Array(items)) = Some(&rows) {
            for row in items.iter().take(5000) {
                let created = row.get("dateCreated");
                let millis = match created {
                    Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite() && *v > 0.0),
                    Some(Value::String(text)) => text.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0),
                    _ => None,
                };
                let at = match millis {
                    Some(millis) if millis.abs() <= 8_640_000_000_000_000.0 => Some(crate::time::iso_from_ms(millis.trunc() as i64)),
                    _ => crate::normalize::timestamp(created),
                };
                let at = match at {
                    Some(at) => at,
                    None => continue,
                };
                let cwd = match row.get("workspaceDirectory") {
                    Some(Value::String(text)) if text.starts_with("file:") => antigravity::file_url_to_path(text).ok(),
                    Some(Value::String(text)) => Some(text.clone()),
                    _ => None,
                };
                if let Some(mut meta) = observe("continue", row.get("sessionId"), cwd.as_ref().map(|c| json!(c)).as_ref(), salt, row.get("title")) {
                    meta["at"] = json!(at);
                    per_file.push(meta);
                }
            }
        }
        if let Some(st) = stamp {
            if let Ok(mut guard) = cache.lock() {
                if guard.len() > 32 {
                    guard.clear();
                }
                guard.insert(cache_key, (st, per_file.clone()));
            }
        }
        seen.extend(per_file);
    }
    seen
}

fn cursor_transcript_files(selected_roots: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(Value::Array(roots)) = selected_roots.get("cursor") {
        for root in roots.iter().filter_map(|v| v.as_str()) {
            if let Ok(listed) = policy::files_under("transcript:cursor", root, &mut Audit::new(), None) {
                for file in listed.files {
                    if seen.insert(file.clone()) {
                        out.push(file);
                    }
                }
            }
        }
    }
    out
}

type ComposerEntry = (Option<String>, Option<String>, Option<String>);

/// Reusable small fixed-size worker pool (<= 4 OS threads) for source scanning.
/// Reusing persistent threads avoids creating/destroying short-lived OS threads per scan,
/// which otherwise accumulates mimalloc abandoned segments and inflates Windows virtual arenas.
struct ScanWorkerPool {
    tx: std::sync::mpsc::Sender<Box<dyn FnOnce() + Send + 'static>>,
}

std::thread_local! {
    static IN_SCAN_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn scan_worker_pool() -> &'static ScanWorkerPool {
    static POOL: OnceLock<ScanWorkerPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send + 'static>>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(2, 4);
        for idx in 0..worker_count {
            let rx_clone = std::sync::Arc::clone(&rx);
            let _ = std::thread::Builder::new()
                .name(format!("helm-scan-worker-{idx}"))
                .spawn(move || {
                    IN_SCAN_WORKER.with(|flag| flag.set(true));
                    loop {
                        let job = {
                            let Ok(guard) = rx_clone.lock() else { break };
                            guard.recv()
                        };
                        match job {
                            Ok(task) => {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
                            }
                            Err(_) => break,
                        }
                    }
                });
        }
        ScanWorkerPool { tx }
    })
}

fn run_on_scan_pool<T, F>(jobs: Vec<F>) -> Vec<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let nested = IN_SCAN_WORKER.with(|flag| flag.get());
    if total == 1 || nested {
        return jobs.into_iter().map(|f| f()).collect();
    }
    let slots: std::sync::Arc<Vec<std::sync::Mutex<Option<T>>>> = std::sync::Arc::new(
        (0..total).map(|_| std::sync::Mutex::new(None)).collect(),
    );
    let done = std::sync::Arc::new((
        std::sync::Mutex::new(0usize),
        std::sync::Condvar::new(),
    ));
    struct DoneGuard {
        done: std::sync::Arc<(std::sync::Mutex<usize>, std::sync::Condvar)>,
        total: usize,
    }
    impl Drop for DoneGuard {
        fn drop(&mut self) {
            let (lock, cvar) = &*self.done;
            let mut count = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *count += 1;
            if *count >= self.total {
                cvar.notify_one();
            }
        }
    }
    let pool = scan_worker_pool();
    for (idx, job) in jobs.into_iter().enumerate() {
        let slots_c = std::sync::Arc::clone(&slots);
        let done_c = std::sync::Arc::clone(&done);
        let boxed: Box<dyn FnOnce() + Send + 'static> = Box::new(move || {
            let _guard = DoneGuard { done: done_c, total };
            let value = job();
            if let Ok(mut slot) = slots_c[idx].lock() {
                *slot = Some(value);
            }
        });
        if let Err(std::sync::mpsc::SendError(fallback)) = pool.tx.send(boxed) {
            fallback();
        }
    }
    let (lock, cvar) = &*done;
    if let Ok(mut count) = lock.lock() {
        while *count < total {
            match cvar.wait(count) {
                Ok(guard) => count = guard,
                Err(poisoned) => count = poisoned.into_inner(),
            }
        }
    }
    let mut out = Vec::with_capacity(total);
    for slot in slots.iter() {
        if let Ok(mut guard) = slot.lock() {
            if let Some(val) = guard.take() {
                out.push(val);
            }
        }
    }
    out
}

#[derive(Default)]
struct CursorMetaCache {
    global: Option<(String, String, HashMap<String, ComposerEntry>)>,
    workspaces: HashMap<String, (String, Vec<(String, ComposerEntry)>)>,
}

fn cursor_meta_cache() -> &'static std::sync::Mutex<CursorMetaCache> {
    static CACHE: OnceLock<std::sync::Mutex<CursorMetaCache>> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(CursorMetaCache::default()))
}

/// Clears process-wide ephemeral metadata caches (Cursor workspace metadata and Antigravity
/// DB summary caches) when transitioning to tray or finishing a tray collection pass.
pub fn clear_ephemeral_caches() {
    if let Ok(mut guard) = cursor_meta_cache().lock() {
        guard.global = None;
        guard.workspaces.clear();
        guard.workspaces.shrink_to_fit();
    }
    crate::antigravity::clear_ephemeral_caches();
}

fn cursor_db_stamp(path_str: &str) -> Option<String> {
    let stat = std::fs::symlink_metadata(path_str).ok()?;
    if !stat.is_file() || stat.file_type().is_symlink() {
        return None;
    }
    let mut stamp = format!("{}:{}", stat.len(), mtime_ms(&stat));
    if let Ok(wal) = std::fs::symlink_metadata(format!("{path_str}-wal")) {
        if wal.is_file() {
            stamp.push_str(&format!("|wal:{}:{}", wal.len(), mtime_ms(&wal)));
        }
    }
    Some(stamp)
}

fn cursor_composer_metadata(selected_roots: &Value, audit: &mut Audit) -> HashMap<String, ComposerEntry> {
    let cache = cursor_meta_cache();

    let mut by_id: HashMap<String, ComposerEntry> = HashMap::new();
    let Some(home) = std::env::var("USERPROFILE")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOME").ok().filter(|s| !s.is_empty()))
    else {
        return by_id;
    };
    let default_root = fold_key(&path::join(&[&home, ".cursor", "projects"]));
    let uses_default = selected_roots
        .get("cursor")
        .and_then(|v| v.as_array())
        .is_some_and(|roots| {
            roots.iter().filter_map(|v| v.as_str()).any(|r| {
                fold_key(&path::resolve(r)) == default_root
            })
        });
    if !uses_default {
        return by_id;
    }
    let app_data = std::env::var("APPDATA")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path::join(&[&home, "AppData", "Roaming"]));
    let db_path = path::join(&[&app_data, "Cursor", "User", "globalStorage", "state.vscdb"]);
    if let Some(global_stamp) = cursor_db_stamp(&db_path) {
        let cached_global = cache.lock().ok().and_then(|g| {
            g.global
                .as_ref()
                .filter(|(p, st, _)| p == &db_path && st == &global_stamp)
                .map(|(_, _, map)| map.clone())
        });
        if let Some(map) = cached_global {
            by_id = map;
        } else if std::fs::symlink_metadata(&db_path).is_ok_and(|s| s.len() <= 512 * 1024 * 1024) {
            let mut fresh_global: HashMap<String, ComposerEntry> = HashMap::new();
            let read_ok = read_database(&db_path, audit, &mut |db| {
                let tables: HashSet<String> = query(db, "SELECT name FROM sqlite_master WHERE type='table'")?
                    .into_iter()
                    .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(str::to_owned))
                    .collect();
                if !tables.contains("composerHeaders") {
                    return Ok(());
                }
                let cols: HashSet<String> = query(db, "PRAGMA table_info(composerHeaders)")?
                    .into_iter()
                    .filter_map(|r| r.get("name").and_then(|v| v.as_str()).map(str::to_owned))
                    .collect();
                let ws_col = if cols.contains("workspaceId") { "workspaceId" } else { "NULL AS workspaceId" };
                let sql = format!("SELECT composerId, {ws_col}, createdAt, lastUpdatedAt, value FROM composerHeaders");
                for row in query(db, &sql)? {
                    let Some(cid) = row.get("composerId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let parsed: Option<Value> = row
                        .get("value")
                        .and_then(|v| v.as_str())
                        .and_then(|s| serde_json::from_str(s).ok());
                    let title = parsed.as_ref().and_then(|p| sessions::title(p.get("name")));
                    let ms = [
                        row.get("lastUpdatedAt"),
                        parsed.as_ref().and_then(|p| p.get("lastUpdatedAt")),
                        row.get("createdAt"),
                        parsed.as_ref().and_then(|p| p.get("createdAt")),
                    ]
                    .into_iter()
                    .filter_map(parse_ts_ms)
                    .find(|&v| v > 0);
                    let at = ms.map(iso_from_ms);
                    let mut cwd = None;
                    if let Some(repos) = parsed.as_ref().and_then(|p| p.get("trackedGitRepos")).and_then(|v| v.as_array()) {
                        for repo in repos {
                            let cand = if repo.is_string() {
                                Some(repo)
                            } else {
                                repo.get("repoPath")
                                    .or_else(|| repo.get("rootPath"))
                                    .or_else(|| repo.get("path"))
                                    .or_else(|| repo.get("fsPath"))
                            };
                            if let Some(valid) = sessions::directory(cand) {
                                cwd = Some(valid);
                                break;
                            }
                        }
                    }
                    if cwd.is_none() {
                        if let Some(uri_val) = parsed
                            .as_ref()
                            .and_then(|p| p.get("workspaceIdentifier"))
                            .and_then(|w| w.get("uri"))
                        {
                            if let Some(uri_str) = uri_val.as_str().filter(|s| s.starts_with("file:")) {
                                if let Ok(p) = antigravity::file_url_to_path(uri_str) {
                                    cwd = sessions::directory(Some(&json!(p)));
                                }
                            } else if let Some(uri_obj) = uri_val.as_object() {
                                cwd = sessions::directory(uri_obj.get("fsPath"));
                                if cwd.is_none() {
                                    if let Some(ext) = uri_obj.get("external").and_then(|v| v.as_str()).filter(|s| s.starts_with("file:")) {
                                        if let Ok(p) = antigravity::file_url_to_path(ext) {
                                            cwd = sessions::directory(Some(&json!(p)));
                                        }
                                    }
                                }
                                if cwd.is_none() {
                                    cwd = sessions::directory(uri_obj.get("path"));
                                }
                            }
                        }
                    }
                    let ws_id = row
                        .get("workspaceId")
                        .and_then(|v| v.as_str())
                        .or_else(|| {
                            parsed
                                .as_ref()
                                .and_then(|p| p.get("workspaceIdentifier"))
                                .and_then(|w| w.get("id"))
                                .and_then(|v| v.as_str())
                        })
                        .filter(|s| !s.is_empty() && *s != "empty-window");
                    if cwd.is_none() {
                        if let Some(wid) = ws_id {
                            let ws_json = path::join(&[&app_data, "Cursor", "User", "workspaceStorage", wid, "workspace.json"]);
                            if let Ok(ws_text) = std::fs::read_to_string(&ws_json) {
                                if let Ok(ws_val) = serde_json::from_str::<Value>(&ws_text) {
                                    if let Some(uri) = ws_val.get("folder").and_then(|v| v.as_str()).filter(|s| s.starts_with("file:")) {
                                        if let Ok(p) = antigravity::file_url_to_path(uri) {
                                            cwd = sessions::directory(Some(&json!(p)));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    fresh_global.insert(cid.to_owned(), (title, at, cwd));
                }
                Ok(())
            })
            .is_ok();
            if read_ok {
                if let Ok(mut g) = cache.lock() {
                    g.global = Some((db_path.clone(), global_stamp, fresh_global.clone()));
                }
                by_id = fresh_global;
            }
        }
    }
    let ws_root = path::join(&[&app_data, "Cursor", "User", "workspaceStorage"]);
    if let Ok(entries) = std::fs::read_dir(&ws_root) {
        struct WsTask {
            ws_key: String,
            combined_stamp: String,
            ws_json_path: std::path::PathBuf,
            ws_db: std::path::PathBuf,
            ws_db_str: String,
        }
        let mut live_ws_keys = HashSet::new();
        let mut cached_all: Vec<Vec<(String, ComposerEntry)>> = Vec::new();
        let mut pending: Vec<WsTask> = Vec::new();
        let cache_snapshot = cache.lock().ok();
        for entry in entries.flatten().take(512) {
            let ws_dir = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&ws_dir) else { continue };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let ws_json_path = ws_dir.join("workspace.json");
            let ws_db = ws_dir.join("state.vscdb");
            let ws_db_str = ws_db.to_string_lossy().to_string();
            let Ok(ws_json_meta) = std::fs::symlink_metadata(&ws_json_path) else { continue };
            let Some(ws_db_stamp) = cursor_db_stamp(&ws_db_str) else { continue };
            let combined_stamp = format!("{}:{}|{ws_db_stamp}", ws_json_meta.len(), mtime_ms(&ws_json_meta));
            let ws_key = ws_dir.to_string_lossy().to_string();
            live_ws_keys.insert(ws_key.clone());

            if let Some(rows) = cache_snapshot.as_ref().and_then(|g| {
                g.workspaces
                    .get(&ws_key)
                    .filter(|(st, _)| st == &combined_stamp)
                    .map(|(_, rows)| rows.clone())
            }) {
                cached_all.push(rows);
            } else {
                pending.push(WsTask {
                    ws_key,
                    combined_stamp,
                    ws_json_path,
                    ws_db,
                    ws_db_str,
                });
            }
        }
        drop(cache_snapshot);

        // Parse uncached Cursor workspace DBs in parallel across available cores.
        let mut fresh_ws: Vec<(String, String, Vec<(String, ComposerEntry)>)> = Vec::new();
        if !pending.is_empty() {
            let parse_one = |task: &WsTask| -> (u64, Option<(String, String, Vec<(String, ComposerEntry)>)>) {
                let mut local_audit = Audit::new();
                let Ok(ws_text) = std::fs::read_to_string(&task.ws_json_path) else {
                    return (0, None);
                };
                let Ok(ws_val) = serde_json::from_str::<Value>(&ws_text) else {
                    return (0, None);
                };
                let Some(uri) = ws_val.get("folder").and_then(|v| v.as_str()).filter(|s| s.starts_with("file:")) else {
                    return (0, None);
                };
                let Ok(local_path) = antigravity::file_url_to_path(uri) else {
                    return (0, None);
                };
                let Some(ws_cwd) = sessions::directory(Some(&json!(local_path))) else {
                    return (0, None);
                };
                let Ok(db_meta) = std::fs::symlink_metadata(&task.ws_db) else {
                    return (0, None);
                };
                if !db_meta.is_file() || db_meta.file_type().is_symlink() || db_meta.len() > 64 * 1024 * 1024 {
                    return (0, None);
                }
                let mut extracted: Vec<(String, ComposerEntry)> = Vec::new();
                let ws_ok = read_database(&task.ws_db_str, &mut local_audit, &mut |db| {
                    let rows = query(db, "SELECT value FROM ItemTable WHERE key = 'composer.composerData'")?;
                    for row in rows {
                        let Some(raw) = row.get("value").and_then(|v| v.as_str()) else { continue };
                        let Ok(parsed) = serde_json::from_str::<Value>(raw) else { continue };
                        let Some(all) = parsed.get("allComposers").and_then(|v| v.as_array()) else { continue };
                        for comp in all {
                            let Some(cid) = comp.get("composerId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                                continue;
                            };
                            let title = sessions::title(comp.get("name"));
                            let ms = [comp.get("lastUpdatedAt"), comp.get("createdAt")]
                                .into_iter()
                                .filter_map(parse_ts_ms)
                                .find(|&v| v > 0);
                            let at = ms.map(iso_from_ms);
                            extracted.push((cid.to_owned(), (title, at, Some(ws_cwd.clone()))));
                        }
                    }
                    Ok(())
                })
                .is_ok();
                if ws_ok {
                    (local_audit.reads, Some((task.ws_key.clone(), task.combined_stamp.clone(), extracted)))
                } else {
                    (local_audit.reads, None)
                }
            };

            if pending.len() <= 2 {
                for task in &pending {
                    let (reads, res) = parse_one(task);
                    audit.reads += reads;
                    if let Some(entry) = res {
                        fresh_ws.push(entry);
                    }
                }
            } else {
                let jobs: Vec<_> = pending
                    .into_iter()
                    .map(|task| {
                        move || {
                            let mut local_audit = Audit::new();
                            let Ok(raw_ws) = std::fs::read_to_string(&task.ws_json_path) else {
                                return (0u64, None);
                            };
                            let Ok(ws_val) = serde_json::from_str::<Value>(&raw_ws) else {
                                return (0u64, None);
                            };
                            let Some(uri) = ws_val.get("folder").and_then(|v| v.as_str()) else {
                                return (0u64, None);
                            };
                            let Ok(local_path) = antigravity::file_url_to_path(uri) else {
                                return (0u64, None);
                            };
                            let Some(ws_cwd) = sessions::directory(Some(&json!(local_path))) else {
                                return (0u64, None);
                            };
                            let Ok(db_meta) = std::fs::symlink_metadata(&task.ws_db) else {
                                return (0u64, None);
                            };
                            if !db_meta.is_file() || db_meta.file_type().is_symlink() || db_meta.len() > 64 * 1024 * 1024 {
                                return (0u64, None);
                            }
                            let mut extracted: Vec<(String, ComposerEntry)> = Vec::new();
                            let ws_ok = read_database(&task.ws_db_str, &mut local_audit, &mut |db| {
                                let rows = query(db, "SELECT value FROM ItemTable WHERE key = 'composer.composerData'")?;
                                for row in rows {
                                    let Some(raw) = row.get("value").and_then(|v| v.as_str()) else { continue };
                                    let Ok(parsed) = serde_json::from_str::<Value>(raw) else { continue };
                                    let Some(all) = parsed.get("allComposers").and_then(|v| v.as_array()) else { continue };
                                    for comp in all {
                                        let Some(cid) = comp.get("composerId").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
                                            continue;
                                        };
                                        let title = sessions::title(comp.get("name"));
                                        let ms = [comp.get("lastUpdatedAt"), comp.get("createdAt")]
                                            .into_iter()
                                            .filter_map(parse_ts_ms)
                                            .find(|&v| v > 0);
                                        let at = ms.map(iso_from_ms);
                                        extracted.push((cid.to_owned(), (title, at, Some(ws_cwd.clone()))));
                                    }
                                }
                                Ok(())
                            })
                            .is_ok();
                            if ws_ok {
                                (local_audit.reads, Some((task.ws_key, task.combined_stamp, extracted)))
                            } else {
                                (local_audit.reads, None)
                            }
                        }
                    })
                    .collect();
                for (reads, res) in run_on_scan_pool(jobs) {
                    audit.reads += reads;
                    if let Some(entry) = res {
                        fresh_ws.push(entry);
                    }
                }
            }
        }

        if let Ok(mut g) = cache.lock() {
            for (ws_key, combined_stamp, extracted) in &fresh_ws {
                g.workspaces.insert(ws_key.clone(), (combined_stamp.clone(), extracted.clone()));
            }
            g.workspaces.retain(|k, _| live_ws_keys.contains(k));
        }

        for ws_rows in cached_all.into_iter().chain(fresh_ws.into_iter().map(|(_, _, rows)| rows)) {
            for (cid, (title, at, cwd)) in ws_rows {
                let slot = by_id.entry(cid).or_insert((None, None, None));
                if slot.0.is_none() && title.is_some() {
                    slot.0 = title;
                }
                if slot.1.is_none() && at.is_some() {
                    slot.1 = at;
                }
                if slot.2.is_none() && cwd.is_some() {
                    slot.2 = cwd;
                }
            }
        }
    }
    by_id
}

fn cursor_sessions(selected_roots: &Value, salt: &str, audit: &mut Audit) -> Vec<Value> {
    let files = cursor_transcript_files(selected_roots);
    if files.is_empty() {
        return Vec::new();
    }
    let composer_meta = cursor_composer_metadata(selected_roots, audit);
    let mut seen = Vec::new();
    for file in files.iter().take(5000) {
        let base = path::basename(file);
        let Some(id) = base.strip_suffix(".jsonl").filter(|s| !s.is_empty()) else {
            continue;
        };
        let mtime_iso = fs_metadata(file)
            .ok()
            .map(|stat| mtime_ms(&stat))
            .filter(|&ms| ms.is_finite() && ms > 0.0)
            .map(|ms| iso_from_ms(ms.trunc() as i64));
        let comp = composer_meta.get(id);
        let at = comp
            .and_then(|(_, at, _)| at.clone())
            .or(mtime_iso);
        let Some(at) = at else {
            continue;
        };
        let cwd_val = comp.and_then(|(_, _, cwd)| cwd.as_ref()).map(|c| json!(c));
        let title_val = comp.and_then(|(title, _, _)| title.as_ref()).map(|t| json!(t));
        if let Some(mut meta) = observe("cursor", Some(&json!(id)), cwd_val.as_ref(), salt, title_val.as_ref()) {
            meta["at"] = json!(at);
            seen.push(meta);
        }
    }
    seen
}

fn index_stamps(agent: &str, selected_roots: &Value) -> Vec<Option<String>> {
    if agent == "antigravity" {
        return antigravity::summaries_stamps(selected_roots);
    }
    if agent == "continue" {
        return continue_indexes(selected_roots).iter().map(|file| file_stamp(file, agent).ok()).collect();
    }
    if agent == "cursor" {
        return cursor_transcript_files(selected_roots).iter().take(5000).map(|file| file_stamp(file, agent).ok()).collect();
    }
    if agent != "codex" {
        return Vec::new();
    }
    let roots: Vec<String> = selected_roots.get("codex").and_then(|v| v.as_array()).map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect()).unwrap_or_default();
    let mut out: Vec<Option<String>> = policy::thread_indexes(&roots).iter().map(|file| file_stamp(file, agent).ok()).collect();
    out.extend(policy::codex_state_dbs(&roots).iter().map(|file| file_stamp(file, agent).ok()));
    out
}

fn fold_key(value: &str) -> String {
    if cfg!(windows) {
        value.to_ascii_lowercase()
    } else {
        value.to_string()
    }
}

fn canonical_jsonl_files(files: &[String]) -> Vec<String> {
    let mut chosen: Vec<(String, u8)> = Vec::new();
    let mut by_stem: HashMap<String, usize> = HashMap::new();
    for file in files {
        let stem = file
            .strip_suffix(".zstd")
            .or_else(|| file.strip_suffix(".zst"))
            .unwrap_or(file);
        let key = fold_key(stem);
        let rank: u8 = if file.ends_with(".jsonl") {
            2
        } else if file.ends_with(".jsonl.zst") {
            1
        } else {
            0
        };
        if let Some(&idx) = by_stem.get(&key) {
            if rank > chosen[idx].1 {
                chosen[idx] = (file.clone(), rank);
            }
        } else {
            let idx = chosen.len();
            by_stem.insert(key, idx);
            chosen.push((file.clone(), rank));
        }
    }
    chosen.into_iter().map(|(file, _)| file).collect()
}

pub(crate) fn canonical(agent: &str, files: &[String]) -> Vec<String> {
    if agent == "deepseek" {
        extended::canonical_files(files)
    } else if agent == "antigravity" {
        antigravity::canonical(files)
    } else if agent == "codex" || agent == "claude" {
        canonical_jsonl_files(files)
    } else {
        files.to_vec()
    }
}

struct ListedFiles {
    detected: bool,
    files: Vec<String>,
    errors: Vec<String>,
}

fn list_files(agent: &str, selected_roots: &Value, audit: &mut Audit) -> ListedFiles {
    let mut detected = false;
    let mut files: Vec<String> = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut errors: Vec<String> = Vec::new();
    if let Some(Value::Array(roots)) = selected_roots.get(agent) {
        for root in roots.iter().filter_map(|v| v.as_str()) {
            if std::fs::metadata(root).is_ok() {
                detected = true;
            }
            let descend_fn: Option<&dyn Fn(&str, &str) -> bool> = if agent == "antigravity" {
                Some(&antigravity_descend_filter)
            } else {
                None
            };
            match policy::files_under(agent, root, audit, descend_fn) {
                Ok(listed) => {
                    for file in listed.files {
                        if seen_files.insert(file.clone()) {
                            files.push(file);
                        }
                    }
                    if listed.limited {
                        errors.push("SOURCE_LIMIT".to_string());
                    }
                    if listed.aliased {
                        errors.push("SOURCE_ALIAS_REJECTED".to_string());
                    }
                    if listed.unreadable {
                        errors.push("SOURCE_UNREADABLE".to_string());
                    }
                }
                Err(error) => errors.push(if re_upper_code().is_match(&error) { error } else { "SOURCE_UNREADABLE".to_string() }),
            }
        }
    }
    if agent == "cursor" && selected_roots.get("cursor").is_some() {
        if let Ok(sync_csv) = std::env::var("QUOTADOCK_CURSOR_SYNC_CSV") {
            let trimmed = sync_csv.trim();
            if !trimmed.is_empty() {
                if let Ok(meta) = std::fs::symlink_metadata(trimmed) {
                    if meta.is_file() && !meta.file_type().is_symlink() && seen_files.insert(trimmed.to_owned()) {
                        detected = true;
                        files.push(trimmed.to_owned());
                    }
                }
            }
        }
    }
    ListedFiles { detected, files, errors }
}

#[derive(Clone)]
pub struct SurveyEntry {
    pub agent: String,
    pub detected: bool,
    pub errors: Vec<String>,
    pub all: Vec<String>,
    pub files: Vec<String>,
    pub stamps: HashMap<String, Option<String>>,
    pub index: Vec<Option<String>>,
}

fn survey_one_agent(agent: String, selected_roots: &Value, audit: &mut Audit) -> SurveyEntry {
    let listed = list_files(&agent, selected_roots, audit);
    let mut stamps = HashMap::with_capacity(listed.files.len());
    for file in &listed.files {
        stamps.insert(file.clone(), file_stamp(file, &agent).ok());
    }
    SurveyEntry {
        files: canonical(&agent, &listed.files),
        all: listed.files,
        detected: listed.detected,
        errors: listed.errors,
        index: index_stamps(&agent, selected_roots),
        stamps,
        agent,
    }
}

pub fn survey_agents(
    selected_roots: &Value,
    audit: &mut Audit,
    only_agents: Option<&HashSet<String>>,
) -> Vec<SurveyEntry> {
    let target_agents: Vec<String> = sources()
        .into_iter()
        .filter(|a| only_agents.is_none_or(|set| set.contains(a)))
        .collect();
    if target_agents.len() <= 2 {
        return target_agents
            .into_iter()
            .map(|agent| survey_one_agent(agent, selected_roots, audit))
            .collect();
    }
    let roots_arc = std::sync::Arc::new(selected_roots.clone());
    let jobs: Vec<_> = target_agents
        .into_iter()
        .map(|agent| {
            let roots_ref = std::sync::Arc::clone(&roots_arc);
            move || {
                let mut local_audit = Audit::new();
                let entry = survey_one_agent(agent, &roots_ref, &mut local_audit);
                (local_audit.reads, entry)
            }
        })
        .collect();
    let results = run_on_scan_pool(jobs);
    let mut out = Vec::with_capacity(results.len());
    for (reads, entry) in results {
        audit.reads += reads;
        out.push(entry);
    }
    out
}

pub fn survey(selected_roots: &Value, audit: &mut Audit) -> Vec<SurveyEntry> {
    survey_agents(selected_roots, audit, None)
}

pub fn source_stamp(selected_roots: &Value, salt: &str, audit: &mut Audit, prepared: Option<&[SurveyEntry]>) -> String {
    let owned;
    let walk = match prepared {
        Some(walk) => walk,
        None => {
            owned = survey(selected_roots, audit);
            &owned
        }
    };
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    for entry in walk {
        hasher.update(stringify(&json!([entry.agent, selected_roots.get(&entry.agent).cloned().unwrap_or(json!([])), entry.detected, entry.errors, entry.index])).as_bytes());
        for file in &entry.all {
            let stamp = entry.stamps.get(file).cloned().flatten().unwrap_or_else(|| "unreadable".to_string());
            hasher.update(format!("\0{file}\0{stamp}").as_bytes());
        }
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Outcome {
    pub records: Option<Vec<Value>>,
    pub sessions: Vec<Value>,
    pub partial: bool,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub failure: Option<String>,
}

#[inline]
fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(haystack, needle).is_some()
}

fn head_hash_16(file: &mut std::fs::File, limit: u64) -> Result<[u8; 16], String> {
    use std::io::{Read, Seek, SeekFrom};
    let take_len = limit.min(4096) as usize;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let mut buf = vec![0u8; take_len];
    let mut filled = 0usize;
    while filled < take_len {
        let n = file
            .read(&mut buf[filled..])
            .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    if filled < take_len {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let digest = Sha256::digest(&buf[..filled]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    Ok(out)
}

pub(crate) fn antigravity_descend_filter(directory: &str, name: &str) -> bool {
    let dir_base = path::basename(directory);
    if dir_base == "brain" {
        return !name.starts_with('.');
    }
    if dir_base == ".system_generated" {
        return name == "logs";
    }
    if dir_base == "logs" {
        return false;
    }
    // Inside `brain/<conv-id>/`, ONLY `.system_generated` holds transcript logs.
    if let Some(parent) = std::path::Path::new(directory).parent().and_then(|p| p.to_str()) {
        if path::basename(parent) == "brain" {
            return name == ".system_generated";
        }
    }
    // Above `brain/` (e.g. user-added `~/.gemini/antigravity` or backup root): allow `brain`,
    // `conversations`, and custom layouts while pruning known media/cache noise directories.
    !matches!(
        name,
        "browser_recordings"
            | "implicit"
            | "code_tracker"
            | "annotations"
            | "knowledge"
            | "context_state"
            | "user_settings"
            | "scratch"
            | "browser_evidence"
            | ".user_uploaded"
            | "node_modules"
            | ".git"
    )
}

/// Validates that a streaming JSONL read was not corrupted by concurrent truncation or overwrite.
/// Pure append-only growth (`after.len() >= stat.len()` with identical prefix `head_hash`) is safe
/// because the reader is bounded to `stat.len()` bytes, eliminating false `SOURCE_BUSY` cache busts
/// while an AI agent is actively writing to its transcript.
fn verify_append_safe_after_read(
    check_handle: &mut std::fs::File,
    stat: &std::fs::Metadata,
    head_hash: Option<[u8; 16]>,
    head_len: u16,
    compressed: bool,
) -> Result<bool, String> {
    let after = check_handle.metadata().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if stat.len() == after.len() && mtime_ms(stat) == mtime_ms(&after) {
        return Ok(false);
    }
    if compressed || after.len() < stat.len() {
        return Err("SOURCE_BUSY".to_string());
    }
    if let Some(expected_hh) = head_hash {
        if head_len >= 64 {
            let current_hh = head_hash_16(check_handle, head_len as u64)
                .map_err(|_| "SOURCE_BUSY".to_string())?;
            if current_hh == expected_hh {
                return Ok(true);
            }
        }
    }
    Err("SOURCE_BUSY".to_string())
}

#[inline]
fn codex_needs_full_object(line: &[u8]) -> bool {
    const NEEDLES: [&[u8]; 9] = [
        b"token_usage_record",
        b"token_count",
        b"session_meta",
        b"turn_context",
        b"thread_settings_applied",
        b"user_message",
        b"task_started",
        b"agent_reasoning",
        b"item_completed",
    ];
    NEEDLES.iter().any(|needle| contains_bytes(line, needle))
}

#[derive(serde::Deserialize)]
struct CodexResponseProbe {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<Value>,
    payload: Option<CodexResponsePayload>,
}

#[derive(serde::Deserialize)]
struct CodexResponsePayload {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
}

fn parse_codex_file(
    file: &str,
    salt: &str,
    audit: &mut Audit,
    outcome: &mut Outcome,
    prev_tail: Option<&TailCheckpoint>,
    prev_records: Option<&[Value]>,
) -> Result<(Parsed, Option<TailCheckpoint>), String> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    const MAX_RAW_CODEX: u64 = 1024 * 1024 * 1024;
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let mut handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let mut check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let compressed = file.ends_with(".zst") || file.ends_with(".zstd");

    let mut resumed_offset = 0u64;
    let mut resumed_head_len = 0u16;
    let mut head_hash_val: Option<[u8; 16]> = None;
    let mut parser = if !compressed {
        if let (Some(cp), Some(prev_recs)) = (prev_tail, prev_records) {
            if let TailState::Codex(ref prev_state) = cp.state {
                let valid_head = cp.head_len >= 64
                    && cp.head_len <= 4096
                    && (cp.head_len as u64) <= cp.offset;
                if cp.offset >= 64 && valid_head && stat.len() >= cp.offset {
                    if let Ok(hh) = head_hash_16(&mut handle, cp.head_len as u64) {
                        if hh == cp.head_hash {
                            resumed_offset = cp.offset;
                            resumed_head_len = cp.head_len;
                            head_hash_val = Some(hh);
                            outcome.partial = cp.partial;
                            outcome.skipped = cp.skipped;
                            CodexParser::from_tail_state(salt, prev_state.clone(), prev_recs)
                        } else {
                            let _ = handle.seek(SeekFrom::Start(0));
                            CodexParser::new(salt, &path::basename(file))
                        }
                    } else {
                        let _ = handle.seek(SeekFrom::Start(0));
                        CodexParser::new(salt, &path::basename(file))
                    }
                } else {
                    CodexParser::new(salt, &path::basename(file))
                }
            } else {
                CodexParser::new(salt, &path::basename(file))
            }
        } else {
            CodexParser::new(salt, &path::basename(file))
        }
    } else {
        CodexParser::new(salt, &path::basename(file))
    };

    let next_head_len = stat.len().min(4096) as u16;
    if !compressed {
        if stat.len() >= 64 && (head_hash_val.is_none() || resumed_head_len < next_head_len) {
            head_hash_val = head_hash_16(&mut handle, next_head_len as u64).ok();
        }
        handle
            .seek(SeekFrom::Start(resumed_offset))
            .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    }

    let mut reader: Box<dyn BufRead> = if compressed {
        let mut decoder = zstd::stream::read::Decoder::new(handle)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        decoder
            .window_log_max(crate::zstd_frame::DEFAULT_ZSTD_WINDOW_LOG_MAX)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        Box::new(BufReader::with_capacity(256 * 1024, decoder.take(MAX_RAW_CODEX + 1)))
    } else {
        let snap_budget = stat.len().saturating_sub(resumed_offset);
        Box::new(BufReader::with_capacity(256 * 1024, handle.take(snap_budget)))
    };
    let mut line_buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut pending_tail: Vec<u8> = Vec::new();
    let mut total_read: u64 = resumed_offset;
    let mut complete_offset: u64 = resumed_offset;
    let mut saw_unterminated_tail = false;
    let feed_codex_line = |raw_line: &[u8], parser: &mut CodexParser, outcome: &mut Outcome| {
        let start = raw_line.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(raw_line.len());
        let end = raw_line[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &raw_line[start..end];
        if trimmed.is_empty() {
            return;
        }
        if codex_needs_full_object(trimmed) {
            match serde_json::from_slice::<Value>(trimmed) {
                Ok(obj) => parser.push_object(&obj),
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if contains_bytes(trimmed, b"response_item") {
            match serde_json::from_slice::<CodexResponseProbe>(trimmed) {
                Ok(probe) => {
                    if probe.kind.as_deref() == Some("response_item") {
                        let ptype = probe.payload.as_ref().and_then(|p| p.kind.as_deref()).unwrap_or("");
                        let role = probe.payload.as_ref().and_then(|p| p.role.as_deref()).unwrap_or("");
                        parser.push_response_item(parse_ts_ms(probe.timestamp.as_ref()), ptype, role);
                    }
                }
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if !(trimmed.first() == Some(&b'{') && trimmed.last() == Some(&b'}')) {
            if serde_json::from_slice::<serde::de::IgnoredAny>(trimmed).is_err() {
                outcome.partial = true;
                outcome.skipped += 1;
            }
        }
    };
    loop {
        line_buf.clear();
        let read_len = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|_| if compressed { "SOURCE_COMPRESSION_INVALID" } else { "SOURCE_SIZE_OR_LINK" }.to_string())?;
        if read_len == 0 {
            break;
        }
        total_read = total_read.saturating_add(read_len as u64);
        if compressed && total_read > MAX_RAW_CODEX {
            return Err("SOURCE_COMPRESSION_INVALID".to_string());
        }
        if line_buf.last() == Some(&b'\n') {
            complete_offset = total_read;
            feed_codex_line(&line_buf, &mut parser, outcome);
        } else {
            saw_unterminated_tail = true;
            pending_tail = std::mem::take(&mut line_buf);
            break;
        }
    }
    let appended = verify_append_safe_after_read(&mut check_handle, &stat, head_hash_val, next_head_len, compressed)?;
    // Only fold an unterminated trailing line when the file did NOT grow concurrently.
    // On an actively appended file, leave it untouched so `TailCheckpoint` matches `complete_offset` exactly.
    if !appended && !pending_tail.is_empty() {
        feed_codex_line(&pending_tail, &mut parser, outcome);
    }
    if !compressed && (!saw_unterminated_tail || appended) && complete_offset >= 64 && complete_offset >= next_head_len as u64 {
        if let Some(hh) = head_hash_val {
            let (parsed, tail_state) = parser.finish_with_tail();
            let cp = TailCheckpoint {
                offset: complete_offset,
                head_hash: hh,
                head_len: next_head_len,
                partial: outcome.partial,
                skipped: outcome.skipped,
                state: TailState::Codex(tail_state),
            };
            return Ok((parsed, Some(cp)));
        }
    }
    Ok((parser.finish(), None))
}

fn parse_antigravity_file(
    file: &str,
    salt: &str,
    audit: &mut Audit,
    outcome: &mut Outcome,
    prev_tail: Option<&TailCheckpoint>,
) -> Result<(Parsed, Option<TailCheckpoint>), String> {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let mut handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let mut check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let located = antigravity::locate(file);

    let mut resumed_offset = 0u64;
    let mut resumed_head_len = 0u16;
    let mut head_hash_val: Option<[u8; 16]> = None;
    let mut state = if let Some(cp) = prev_tail {
        if let TailState::Antigravity(ref prev_state) = cp.state {
            let valid_head = cp.head_len >= 64
                && cp.head_len <= 4096
                && (cp.head_len as u64) <= cp.offset;
            if cp.offset >= 64 && valid_head && stat.len() >= cp.offset {
                if let Ok(hh) = head_hash_16(&mut handle, cp.head_len as u64) {
                    if hh == cp.head_hash {
                        resumed_offset = cp.offset;
                        resumed_head_len = cp.head_len;
                        head_hash_val = Some(hh);
                        outcome.partial = cp.partial;
                        outcome.skipped = cp.skipped;
                        prev_state.clone()
                    } else {
                        let _ = handle.seek(SeekFrom::Start(0));
                        antigravity::AntigravityTailState::default()
                    }
                } else {
                    let _ = handle.seek(SeekFrom::Start(0));
                    antigravity::AntigravityTailState::default()
                }
            } else {
                antigravity::AntigravityTailState::default()
            }
        } else {
            antigravity::AntigravityTailState::default()
        }
    } else {
        antigravity::AntigravityTailState::default()
    };

    let next_head_len = stat.len().min(4096) as u16;
    if stat.len() >= 64 && (head_hash_val.is_none() || resumed_head_len < next_head_len) {
        head_hash_val = head_hash_16(&mut handle, next_head_len as u64).ok();
    }
    handle
        .seek(SeekFrom::Start(resumed_offset))
        .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;

    let snap_budget = stat.len().saturating_sub(resumed_offset);
    let mut reader = BufReader::with_capacity(256 * 1024, std::io::Read::take(handle, snap_budget));
    let mut line_buf: Vec<u8> = Vec::with_capacity(32 * 1024);
    let mut total_read = resumed_offset;
    let mut complete_offset = resumed_offset;
    let mut saw_unterminated_tail = false;
    let mut pending_tail: Vec<u8> = Vec::new();
    let feed_ag_line = |raw_line: &[u8], state: &mut crate::antigravity::AntigravityTailState, outcome: &mut Outcome| {
        let start = raw_line.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(raw_line.len());
        let end = raw_line[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &raw_line[start..end];
        if trimmed.is_empty() {
            return;
        }
        if contains_bytes(trimmed, b"PLANNER_RESPONSE")
            || (contains_bytes(trimmed, b"SYSTEM_MESSAGE") && contains_bytes(trimmed, b"sender="))
            || (contains_bytes(trimmed, b"GENERIC") && (contains_bytes(trimmed, b"conversationId") || contains_bytes(trimmed, b"conversation_id")))
        {
            match serde_json::from_slice::<Value>(trimmed) {
                Ok(obj) => state.push_object(&obj, &located.id),
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if contains_bytes(trimmed, b"\"USER_INPUT\"") {
            state.push_object(&json!({"type": "USER_INPUT"}), &located.id);
        } else if !(trimmed.first() == Some(&b'{') && trimmed.last() == Some(&b'}')) {
            if serde_json::from_slice::<serde::de::IgnoredAny>(trimmed).is_err() {
                outcome.partial = true;
                outcome.skipped += 1;
            }
        }
    };
    loop {
        line_buf.clear();
        let read_len = reader.read_until(b'\n', &mut line_buf).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
        if read_len == 0 {
            break;
        }
        total_read = total_read.saturating_add(read_len as u64);
        if line_buf.last() == Some(&b'\n') {
            complete_offset = total_read;
            feed_ag_line(&line_buf, &mut state, outcome);
        } else {
            saw_unterminated_tail = true;
            pending_tail = std::mem::take(&mut line_buf);
            break;
        }
    }
    let appended = verify_append_safe_after_read(&mut check_handle, &stat, head_hash_val, next_head_len, false)?;
    if !appended && !pending_tail.is_empty() {
        feed_ag_line(&pending_tail, &mut state, outcome);
    }
    let parsed = state.materialize(file, salt, audit);
    let checkpoint = ((!saw_unterminated_tail || appended) && complete_offset >= 64 && complete_offset >= next_head_len as u64)
        .then(|| {
            head_hash_val.map(|hh| TailCheckpoint {
                offset: complete_offset,
                head_hash: hh,
                head_len: next_head_len,
                partial: outcome.partial,
                skipped: outcome.skipped,
                state: TailState::Antigravity(state),
            })
        })
        .flatten();
    Ok((parsed, checkpoint))
}

#[derive(serde::Deserialize)]
struct ClaudeLineProbe {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    cwd: Option<String>,
    timestamp: Option<Value>,
}

fn parse_claude_file(
    file: &str,
    salt: &str,
    audit: &mut Audit,
    outcome: &mut Outcome,
    prev_tail: Option<&TailCheckpoint>,
    prev_records: Option<&[Value]>,
) -> Result<(Parsed, Option<TailCheckpoint>), String> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    const MAX_RAW_CLAUDE: u64 = 1024 * 1024 * 1024;
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let mut handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let mut check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let compressed = file.ends_with(".zst") || file.ends_with(".zstd");
    let fallback_session = path::basename(file);

    let mut resumed_offset = 0u64;
    let mut resumed_head_len = 0u16;
    let mut head_hash_val: Option<[u8; 16]> = None;
    let mut records: Vec<Value> = Vec::new();
    let mut state = if !compressed {
        if let (Some(cp), Some(prev_recs)) = (prev_tail, prev_records) {
            if let TailState::Claude(ref prev_state) = cp.state {
                let valid_head = cp.head_len >= 64
                    && cp.head_len <= 4096
                    && (cp.head_len as u64) <= cp.offset;
                if cp.offset >= 64 && valid_head && stat.len() >= cp.offset {
                    if let Ok(hh) = head_hash_16(&mut handle, cp.head_len as u64) {
                        if hh == cp.head_hash {
                            resumed_offset = cp.offset;
                            resumed_head_len = cp.head_len;
                            head_hash_val = Some(hh);
                            outcome.partial = cp.partial;
                            outcome.skipped = cp.skipped;
                            records = prev_recs.to_vec();
                            prev_state.clone()
                        } else {
                            let _ = handle.seek(SeekFrom::Start(0));
                            ClaudeTailState::default()
                        }
                    } else {
                        let _ = handle.seek(SeekFrom::Start(0));
                        ClaudeTailState::default()
                    }
                } else {
                    ClaudeTailState::default()
                }
            } else {
                ClaudeTailState::default()
            }
        } else {
            ClaudeTailState::default()
        }
    } else {
        ClaudeTailState::default()
    };

    let next_head_len = stat.len().min(4096) as u16;
    if !compressed {
        if stat.len() >= 64 && (head_hash_val.is_none() || resumed_head_len < next_head_len) {
            head_hash_val = head_hash_16(&mut handle, next_head_len as u64).ok();
        }
        handle
            .seek(SeekFrom::Start(resumed_offset))
            .map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    }

    let mut reader: Box<dyn BufRead> = if compressed {
        let mut decoder = zstd::stream::read::Decoder::new(handle)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        decoder
            .window_log_max(crate::zstd_frame::DEFAULT_ZSTD_WINDOW_LOG_MAX)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        Box::new(BufReader::with_capacity(256 * 1024, decoder.take(MAX_RAW_CLAUDE + 1)))
    } else {
        let snap_budget = stat.len().saturating_sub(resumed_offset);
        Box::new(BufReader::with_capacity(256 * 1024, handle.take(snap_budget)))
    };
    let mut line_buf: Vec<u8> = Vec::with_capacity(32 * 1024);
    let mut pending_tail: Vec<u8> = Vec::new();
    let mut total_read: u64 = resumed_offset;
    let mut complete_offset: u64 = resumed_offset;
    let mut saw_unterminated_tail = false;
    let feed_claude_line = |raw_line: &[u8], state: &mut ClaudeTailState, records: &mut Vec<Value>, outcome: &mut Outcome| {
        let start = raw_line.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(raw_line.len());
        let end = raw_line[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &raw_line[start..end];
        if trimmed.is_empty() {
            return;
        }
        if contains_bytes(trimmed, b"\"usage\"") || contains_bytes(trimmed, b"custom-title") || contains_bytes(trimmed, b"\"summary\"") {
            match serde_json::from_slice::<Value>(trimmed) {
                Ok(obj) => state.push_object(&obj, salt, &fallback_session, records),
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if contains_bytes(trimmed, b"\"sessionId\"")
            || contains_bytes(trimmed, b"\"cwd\"")
            || contains_bytes(trimmed, b"\"timestamp\"")
            || contains_bytes(trimmed, b"\"type\"")
        {
            match serde_json::from_slice::<ClaudeLineProbe>(trimmed) {
                Ok(probe) => {
                    let mut slim = Map::new();
                    if let Some(k) = probe.kind {
                        slim.insert("type".to_string(), Value::String(k));
                    }
                    if let Some(sid) = probe.session_id {
                        slim.insert("sessionId".to_string(), Value::String(sid));
                    }
                    if let Some(cwd) = probe.cwd {
                        slim.insert("cwd".to_string(), Value::String(cwd));
                    }
                    if let Some(ts) = probe.timestamp {
                        slim.insert("timestamp".to_string(), ts);
                    }
                    state.push_object(&Value::Object(slim), salt, &fallback_session, records);
                }
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if !(trimmed.first() == Some(&b'{') && trimmed.last() == Some(&b'}')) {
            if serde_json::from_slice::<serde::de::IgnoredAny>(trimmed).is_err() {
                outcome.partial = true;
                outcome.skipped += 1;
            }
        }
    };
    loop {
        line_buf.clear();
        let read_len = reader
            .read_until(b'\n', &mut line_buf)
            .map_err(|_| if compressed { "SOURCE_COMPRESSION_INVALID" } else { "SOURCE_SIZE_OR_LINK" }.to_string())?;
        if read_len == 0 {
            break;
        }
        total_read = total_read.saturating_add(read_len as u64);
        if compressed && total_read > MAX_RAW_CLAUDE {
            return Err("SOURCE_COMPRESSION_INVALID".to_string());
        }
        if line_buf.last() == Some(&b'\n') {
            complete_offset = total_read;
            feed_claude_line(&line_buf, &mut state, &mut records, outcome);
        } else {
            saw_unterminated_tail = true;
            pending_tail = std::mem::take(&mut line_buf);
            break;
        }
    }
    let appended = verify_append_safe_after_read(&mut check_handle, &stat, head_hash_val, next_head_len, compressed)?;
    if !appended && !pending_tail.is_empty() {
        feed_claude_line(&pending_tail, &mut state, &mut records, outcome);
    }
    let parsed = state.materialize(records);
    let checkpoint = (!compressed && (!saw_unterminated_tail || appended) && complete_offset >= 64 && complete_offset >= next_head_len as u64)
        .then(|| {
            head_hash_val.map(|hh| TailCheckpoint {
                offset: complete_offset,
                head_hash: hh,
                head_len: next_head_len,
                partial: outcome.partial,
                skipped: outcome.skipped,
                state: TailState::Claude(state),
            })
        })
        .flatten();
    Ok((parsed, checkpoint))
}

pub fn parse_file(agent: &str, file: &str, salt: &str, audit: &mut Audit) -> Outcome {
    parse_file_with_tail(agent, file, salt, audit, None, None).0
}

fn parse_file_with_tail(
    agent: &str,
    file: &str,
    salt: &str,
    audit: &mut Audit,
    prev_tail: Option<&TailCheckpoint>,
    prev_records: Option<&[Value]>,
) -> (Outcome, Option<TailCheckpoint>) {
    let mut outcome = Outcome::default();
    let mut next_tail: Option<TailCheckpoint> = None;
    let result = (|| -> Result<Parsed, String> {
        if file.ends_with(".db") || file.ends_with(".sqlite") {
            return parse_database(agent, file, salt, audit);
        }
        if agent == "codex" {
            let (p, cp) = parse_codex_file(file, salt, audit, &mut outcome, prev_tail, prev_records)?;
            next_tail = cp;
            return Ok(p);
        }
        if agent == "antigravity" {
            let (p, cp) = parse_antigravity_file(file, salt, audit, &mut outcome, prev_tail)?;
            next_tail = cp;
            return Ok(p);
        }
        if agent == "claude" && !file.ends_with(".json") {
            let (p, cp) = parse_claude_file(file, salt, audit, &mut outcome, prev_tail, prev_records)?;
            next_tail = cp;
            return Ok(p);
        }
        if re_csv_ext().is_match(file) {
            let bytes = read_bytes(file, audit)?;
            return extended::cursor_csv(&String::from_utf8_lossy(&bytes), salt);
        }
        let bytes = read_bytes(file, audit)?;
        let text = if agent == "deepseek" {
            extended::decode_deepseek(&bytes, file.ends_with(".zstd"), &mut || {
                outcome.partial = true;
                outcome.errors.push("DEEPSEEK_LOG_INCOMPLETE".to_string());
            })?
        } else if agent == "claude" && (file.ends_with(".zst") || file.ends_with(".zstd")) {
            extended::decode_deepseek(&bytes, true, &mut || {
                outcome.partial = true;
                outcome.skipped += 1;
            })?
        } else {
            String::from_utf8_lossy(&bytes).to_string()
        };
        let mut objects: Vec<Value> = Vec::new();
        if file.ends_with(".json") {
            objects.push(serde_json::from_str(&text).map_err(|_| "SOURCE_PARSE_FAILED".to_string())?);
        } else {
            for line in text.split('\n') {
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str(line) {
                    Ok(obj) => objects.push(obj),
                    Err(_) => {
                        outcome.partial = true;
                        outcome.skipped += 1;
                        if agent == "deepseek" {
                            break;
                        }
                    }
                }
            }
        }
        let mut parsed = if agent == "kilo" {
            batch1::cline(&objects, salt, file, "kilo")
        } else if agent == "qwen" {
            extra::qwen(&objects, salt)
        } else if agent == "qoder" {
            extra::qoder(&objects, salt, Some(&path::basename(file)))
        } else if agent == "kimi" {
            extra::kimi(&objects, salt, file)
        } else if ["copilot", "cline", "pi"].contains(&agent) {
            batch1::parse(agent, &objects, salt, file)
        } else if agent == "deepseek" {
            extended::deepseek(&objects, salt, file)?
        } else if agent == "antigravity" {
            antigravity::parse(&objects, file, salt, audit)
        } else {
            parse_objects(agent, &objects, salt, &path::basename(file))
        };
        if agent == "deepseek" {
            let header = objects.first();
            let mut ds_title: Option<String> = None;
            let mut ds_label: Option<String> = None;
            let mut ds_parent: Option<String> = None;
            let mut ds_is_sub = false;
            for ev in objects.iter().skip(1) {
                match ev.get("type").and_then(|v| v.as_str()) {
                    Some("session/title") => {
                        if let Some(clean) = sessions::title(ev.get("data").and_then(|d| d.get("title"))) {
                            ds_title = Some(clean);
                        }
                    }
                    Some("subagent/descriptor") => {
                        ds_is_sub = true;
                        if ds_label.is_none() {
                            ds_label = sessions::title(ev.get("data").and_then(|d| d.get("label")));
                        }
                        if ds_parent.is_none() {
                            ds_parent = ev
                                .get("data")
                                .and_then(|d| d.get("parentSessionId").or_else(|| d.get("parentId")).or_else(|| d.get("parent_id")))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned);
                        }
                    }
                    _ => {}
                }
            }
            let chosen = ds_title.or_else(|| ds_label.clone()).map(Value::String);
            let entry = header
                .filter(|h| h.get("type").and_then(|v| v.as_str()) == Some("session"))
                .and_then(|h| observe(agent, h.get("id"), h.get("cwd"), salt, chosen.as_ref()))
                .map(|e| {
                    if ds_is_sub || ds_parent.is_some() {
                        sessions::with_subagent(e, agent, ds_parent.as_deref(), ds_label.as_deref(), salt)
                    } else {
                        e
                    }
                });
            parsed.sessions = entry.map(|e| vec![e]).unwrap_or_default();
        }
        if agent == "gemini" {
            let cwd = policy::project_root(file, audit);
            let mut found = Map::new();
            for obj in &objects {
                let session = or(obj.get("sessionId"), obj.get("$set").and_then(|s| s.get("sessionId")));
                let g_title = obj.get("summary").filter(|v| v.is_string()).or_else(|| obj.get("title").filter(|v| v.is_string()));
                if let Some(entry) = observe(agent, session, cwd.as_ref().map(|c| json!(c)).as_ref(), salt, g_title) {
                    sessions::merge(&mut found, &[entry]);
                }
            }
            parsed.sessions = found.values().cloned().collect();
        }
        Ok(parsed)
    })();
    match result {
        Ok(parsed) => {
            for warning in parsed.warnings {
                outcome.errors.push(warning);
            }
            let records = parsed.records;
            let file_parent_dir = path::basename(&path::dirname(file));
            let subagent_parent_id = (file_parent_dir == "subagents").then(|| {
                let grand = path::basename(&path::dirname(&path::dirname(file)));
                (!grand.is_empty() && grand != "agent-transcripts" && grand != "projects").then_some(grand)
            }).flatten();
            let parsed_sessions: Vec<Value> = if let Some(ref pid) = subagent_parent_id {
                let file_base = path::basename(file);
                let role_hint = file_base
                    .strip_suffix(".jsonl")
                    .or_else(|| file_base.strip_suffix(".jsonl.zst"))
                    .or_else(|| file_base.strip_suffix(".jsonl.zstd"))
                    .unwrap_or(&file_base)
                    .to_owned();
                parsed.sessions.into_iter().map(|entry| {
                    let same_as_parent = entry.get("id").and_then(Value::as_str) == Some(pid.as_str());
                    if !same_as_parent && entry.get("parentKey").is_none() {
                        let role = role_hint.strip_prefix("agent-").unwrap_or(&role_hint);
                        sessions::with_subagent(entry, agent, Some(pid.as_str()), (!role.is_empty()).then_some(role), salt)
                    } else {
                        entry
                    }
                }).collect()
            } else {
                parsed.sessions
            };
            let keep_companion_metadata = (agent == "workbuddy" || agent == "codex") && (file.ends_with(".db") || file.ends_with(".sqlite"));
            if keep_companion_metadata {
                outcome.sessions = parsed_sessions;
            } else {
                let used: HashSet<String> = records.iter().filter_map(|r| r.get("sessionKey").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
                outcome.sessions = parsed_sessions.into_iter().filter(|entry| {
                    entry.get("key").and_then(|v| v.as_str()).is_some_and(|k| used.contains(k))
                        || entry.get("isSubagent").and_then(Value::as_bool) == Some(true)
                        || (agent == "qoder" && entry.get("at").and_then(|v| v.as_str()).is_some())
                }).collect();
            }
            outcome.records = Some(records);
        }
        Err(error) => {
            outcome.failure = Some(if re_upper_code().is_match(&error) { error } else { "SOURCE_PARSE_FAILED".to_string() });
            next_tail = None;
        }
    }
    (outcome, next_tail)
}

const SCAN_CACHE_VERSION: u32 = 11;
const SOURCE_SCAN_TIMEOUT_MS: i64 = 180_000;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct FileSummary {
    pub record_count: usize,
    pub min_ts: Option<String>,
    pub max_ts: Option<String>,
    pub field_known: [usize; 5],
    pub quality_issues: HashMap<String, u64>,
    pub has_non_measured: bool,
    pub has_shared_keys: bool,
    pub has_session_aggregate: bool,
    pub has_copilot_cli: bool,
    pub has_duplicate_ids: bool,
    #[serde(default)]
    pub session_keys: Vec<String>,
}

impl FileSummary {
    pub fn from_outcome(outcome: &Outcome) -> Self {
        let mut s = Self::default();
        let Some(ref records) = outcome.records else {
            return s;
        };
        let mut seen_ids = HashSet::with_capacity(records.len());
        let mut seen_sessions: HashSet<&str> = HashSet::new();
        const FIELDS: [&str; 5] = ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"];
        for rec in records {
            if let Some(id) = rec.get("id").and_then(Value::as_str) {
                if !seen_ids.insert(id) {
                    s.has_duplicate_ids = true;
                }
            }
            if let Some(sk) = rec.get("sessionKey").and_then(Value::as_str).filter(|k| !k.is_empty()) {
                if seen_sessions.insert(sk) {
                    s.session_keys.push(sk.to_owned());
                }
            }
            s.record_count += 1;
            if let Some(ts) = rec.get("timestamp").and_then(Value::as_str) {
                if s.min_ts.as_deref().is_none_or(|cur| ts < cur) {
                    s.min_ts = Some(ts.to_owned());
                }
                if s.max_ts.as_deref().is_none_or(|cur| ts > cur) {
                    s.max_ts = Some(ts.to_owned());
                }
            }
            let conflict = truthy(rec.get("usageConflict"));
            if !conflict {
                for (i, field) in FIELDS.iter().enumerate() {
                    if rec.get(*field).is_some_and(|v| !v.is_null()) {
                        s.field_known[i] += 1;
                    }
                }
            }
            let quality = rec.get("quality").and_then(Value::as_str).unwrap_or("");
            if quality != "measured" {
                s.has_non_measured = true;
                *s.quality_issues.entry(quality.to_owned()).or_default() += 1;
            }
            if rec.get("sharedKey").and_then(Value::as_str).is_some() {
                s.has_shared_keys = true;
            }
            if rec.get("accountingKind").and_then(Value::as_str) == Some("session-aggregate") {
                s.has_session_aggregate = true;
            }
            if rec.get("entry").and_then(Value::as_str) == Some("cli") {
                s.has_copilot_cli = true;
            }
        }
        s
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum TailState {
    Codex(CodexTailState),
    Claude(ClaudeTailState),
    Antigravity(antigravity::AntigravityTailState),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct TailCheckpoint {
    pub offset: u64,
    pub head_hash: [u8; 16],
    #[serde(default)]
    pub head_len: u16,
    pub partial: bool,
    pub skipped: usize,
    pub state: TailState,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedFile {
    pub stamp: String,
    pub outcome: Outcome,
    #[serde(default)]
    pub summary: Option<FileSummary>,
    #[serde(default)]
    pub tail: Option<TailCheckpoint>,
    /// True when `outcome.records` was evicted from RAM after persisting to `scan-cache-v2.db`
    /// (loaded lazily on demand via `ScanCache::load_full_entry`).
    #[serde(skip)]
    pub records_evicted: bool,
}

impl CachedFile {
    fn from_outcome(stamp: String, outcome: Outcome, tail: Option<TailCheckpoint>) -> Self {
        let summary = Some(FileSummary::from_outcome(&outcome));
        Self {
            stamp,
            outcome,
            summary,
            tail,
            records_evicted: false,
        }
    }

    fn light_clone(&self) -> Self {
        let summary = Some(self.summary_ref());
        let mut light_outcome = self.outcome.clone();
        light_outcome.records = None;
        Self {
            stamp: self.stamp.clone(),
            outcome: light_outcome,
            summary,
            tail: self.tail.clone(),
            records_evicted: true,
        }
    }

    fn summary_ref(&self) -> FileSummary {
        self.summary
            .clone()
            .unwrap_or_else(|| FileSummary::from_outcome(&self.outcome))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DiskScanCache {
    version: u32,
    salt: String,
    files: HashMap<String, CachedFile>,
}

pub struct ScanCache {
    pub salt: String,
    pub files: HashMap<String, CachedFile>,
    pub fingerprints: Option<HashMap<String, (String, String)>>,
    fingerprint_order: Vec<String>,
    pub listing: Option<String>,
    seen: HashSet<String>,
    pub dirty: bool,
    dirty_keys: HashSet<String>,
    removed_keys: HashSet<String>,
    unpersisted_keys: HashSet<String>,
    reset_db: bool,
    committed_sequence: Option<i64>,
    agent_index_stamps: HashMap<String, Vec<Option<String>>>,
    db: Option<crate::scan_cache_db::ScanCacheDb>,
    #[cfg(test)]
    max_row_bytes_override: Option<usize>,
}

impl ScanCache {
    pub fn new(salt: &str, fingerprints: bool) -> Self {
        ScanCache {
            salt: salt.to_string(),
            files: HashMap::new(),
            fingerprints: if fingerprints { Some(HashMap::new()) } else { None },
            fingerprint_order: Vec::new(),
            listing: None,
            seen: HashSet::new(),
            dirty: false,
            dirty_keys: HashSet::new(),
            removed_keys: HashSet::new(),
            unpersisted_keys: HashSet::new(),
            reset_db: false,
            committed_sequence: None,
            agent_index_stamps: HashMap::new(),
            db: None,
            #[cfg(test)]
            max_row_bytes_override: None,
        }
    }

    pub fn committed_sequence(&self) -> Option<i64> {
        self.committed_sequence
    }

    pub fn mark_committed(&mut self, seq: i64) {
        if !self.unpersisted_keys.is_empty() {
            self.committed_sequence = None;
            return;
        }
        if let Some(ref db) = self.db {
            if db.set_committed_seq(seq).is_ok() {
                self.committed_sequence = Some(seq);
            } else {
                self.committed_sequence = None;
            }
        } else {
            self.committed_sequence = Some(seq);
        }
    }

    /// Atomically persists pending cache mutations together with the committed `Store` sequence.
    pub fn commit_and_save(&mut self, dir: &std::path::Path, seq: i64) {
        let pending =
            self.dirty || !self.dirty_keys.is_empty() || !self.removed_keys.is_empty() || self.reset_db;
        if pending {
            self.committed_sequence = Some(seq);
            self.save_to_dir(dir);
        } else if !self.unpersisted_keys.is_empty() {
            self.committed_sequence = None;
        } else if let Some(ref db) = self.db {
            if db.set_committed_seq(seq).is_ok() {
                self.committed_sequence = Some(seq);
            } else {
                self.committed_sequence = None;
            }
        } else {
            self.committed_sequence = Some(seq);
        }
    }

    /// Loads the full `CachedFile` (including `outcome.records`) on demand when its in-memory
    /// records have been evicted to `scan-cache-v2.db`.
    fn load_full_entry(&self, key: &str) -> Option<CachedFile> {
        let hit = self.files.get(key)?;
        if !hit.records_evicted {
            return Some(hit.clone());
        }
        let db = self.db.as_ref()?;
        let (_stamp, raw) = db.get_payload_row(key).ok()??;
        let mut full = serde_json::from_slice::<CachedFile>(&raw).ok()?;
        full.records_evicted = false;
        Some(full)
    }

    pub fn load_from_dir(dir: &std::path::Path, salt: &str) -> Self {
        let mut cache = Self::new(salt, false);
        let db_path = dir.join(crate::scan_cache_db::SCAN_CACHE_DB_FILE);
        if let Ok(db) = crate::scan_cache_db::ScanCacheDb::open(&db_path) {
            match db.load_each_light(SCAN_CACHE_VERSION, salt, |key, _stamp, raw_json, is_light| {
                if let Ok(mut entry) = serde_json::from_slice::<CachedFile>(raw_json) {
                    if entry.summary.is_none() {
                        entry.summary = Some(FileSummary::from_outcome(&entry.outcome));
                    }
                    // Evict bulky historical `Vec<Value>` records from heap RAM; full payloads
                    // remain in `scan-cache-v2.db` for rare on-demand tail-resume or full fold.
                    entry.outcome.records = None;
                    entry.records_evicted = true;
                    let _ = is_light;
                    cache.files.insert(key, entry);
                    true
                } else {
                    false
                }
            }) {
                Ok(outcome) => {
                    if outcome.matched {
                        if outcome.dropped_rows > 0 {
                            // Partial cache must never claim full committed_sequence sync; force clean rebuild on save.
                            cache.committed_sequence = None;
                            cache.reset_db = true;
                            cache.dirty = true;
                        } else {
                            cache.committed_sequence = outcome.committed_sequence;
                        }
                    } else {
                        cache.reset_db = true;
                        cache.dirty = true;
                    }
                    cache.db = Some(db);
                }
                Err(_) => {
                    // Mid-scan SQLite error: drop partial rows, self-heal corrupt DB files, and rebuild cleanly.
                    cache.files.clear();
                    cache.committed_sequence = None;
                    cache.reset_db = true;
                    cache.dirty = true;
                    drop(db);
                    crate::scan_cache_db::ScanCacheDb::remove_db_files(&db_path);
                    cache.db = crate::scan_cache_db::ScanCacheDb::open(&db_path).ok();
                }
            }
            // Clean up legacy monolithic scan-cache-v1.zst once v2 SQLite cache is active.
            let legacy = dir.join("scan-cache-v1.zst");
            if legacy.exists() {
                let _ = std::fs::remove_file(&legacy);
            }
            return cache;
        }
        Self::load_from_file(&dir.join("scan-cache-v1.zst"), salt)
    }

    pub fn save_to_dir(&mut self, dir: &std::path::Path) {
        if !self.dirty && self.dirty_keys.is_empty() && self.removed_keys.is_empty() && !self.reset_db {
            return;
        }
        if self.db.is_none() {
            let db_path = dir.join(crate::scan_cache_db::SCAN_CACHE_DB_FILE);
            if let Ok(db) = crate::scan_cache_db::ScanCacheDb::open(&db_path) {
                self.db = Some(db);
                self.reset_db = true;
            }
        }
        let Some(ref mut db) = self.db else {
            self.save_to_file(&dir.join("scan-cache-v1.zst"));
            return;
        };
        let keys_to_write: Vec<String> = if self.reset_db {
            self.files.keys().cloned().collect()
        } else {
            self.dirty_keys.iter().cloned().collect()
        };
        // If resetting the DB while some entries have evicted records, hydrate those payloads
        // before the transaction deletes `file_cache`.
        let mut hydrated_for_reset: HashMap<String, CachedFile> = HashMap::new();
        if self.reset_db {
            for key in &keys_to_write {
                if self.files.get(key).is_some_and(|e| e.records_evicted) {
                    if let Ok(Some((_st, raw))) = db.get_payload_row(key) {
                        if let Ok(mut full) = serde_json::from_slice::<CachedFile>(&raw) {
                            full.records_evicted = false;
                            hydrated_for_reset.insert(key.clone(), full);
                        }
                    }
                }
            }
        }
        let deletes: Vec<String> = if self.reset_db {
            Vec::new()
        } else {
            self.removed_keys.iter().cloned().collect()
        };
        let still_unpersisted_outside_batch = if self.reset_db {
            false
        } else {
            self.unpersisted_keys
                .iter()
                .any(|k| !self.dirty_keys.contains(k) && !self.removed_keys.contains(k))
        };
        let seq_to_persist = if still_unpersisted_outside_batch {
            None
        } else {
            self.committed_sequence
        };
        #[cfg(test)]
        let max_row_bytes = self
            .max_row_bytes_override
            .unwrap_or(crate::scan_cache_db::MAX_DECOMPRESSED_ROW);
        #[cfg(not(test))]
        let max_row_bytes = crate::scan_cache_db::MAX_DECOMPRESSED_ROW;
        let files = &self.files;
        if let Ok(skipped_keys) = db.flush_changes_stream_dual_with_limit(
            SCAN_CACHE_VERSION,
            &self.salt,
            seq_to_persist,
            &keys_to_write,
            &deletes,
            self.reset_db,
            max_row_bytes,
            |key, json_buf, light_buf| {
                let entry = hydrated_for_reset.get(key).or_else(|| files.get(key))?;
                if entry.records_evicted {
                    return Some(Err(()));
                }
                if serde_json::to_writer(json_buf, entry).is_err() {
                    return Some(Err(()));
                }
                let light = entry.light_clone();
                let _ = serde_json::to_writer(light_buf, &light);
                Some(Ok(entry.stamp.clone()))
            },
        ) {
            let skipped_set: HashSet<&str> = skipped_keys.iter().map(String::as_str).collect();
            // Evict in-memory `outcome.records` for every written row (and oversized skipped rows too
            // so a >64 MiB log never stays permanently pinned in heap RAM; skipped rows stay tracked
            // in `unpersisted_keys` for reconciliation).
            for key in &keys_to_write {
                if let Some(entry) = self.files.get_mut(key) {
                    if entry.summary.is_none() {
                        entry.summary = Some(FileSummary::from_outcome(&entry.outcome));
                    }
                    entry.outcome.records = None;
                    entry.records_evicted = true;
                }
            }
            let _ = skipped_set;
            if self.reset_db {
                self.unpersisted_keys = skipped_keys.into_iter().collect();
            } else {
                for key in &keys_to_write {
                    self.unpersisted_keys.remove(key);
                }
                for key in &deletes {
                    self.unpersisted_keys.remove(key);
                }
                for key in skipped_keys {
                    self.unpersisted_keys.insert(key);
                }
            }
            if !self.unpersisted_keys.is_empty() {
                self.committed_sequence = None;
            }
            self.dirty = false;
            self.dirty_keys.clear();
            self.removed_keys.clear();
            self.reset_db = false;
        } else {
            self.committed_sequence = None;
        }
    }

    fn mark_upsert(&mut self, key: String, entry: CachedFile) {
        self.removed_keys.remove(&key);
        self.dirty_keys.insert(key.clone());
        self.files.insert(key, entry);
        self.committed_sequence = None;
        self.dirty = true;
    }

    fn mark_remove(&mut self, key: &str) -> bool {
        if self.files.remove(key).is_some() {
            self.dirty_keys.remove(key);
            self.removed_keys.insert(key.to_owned());
            self.committed_sequence = None;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn load_from_file(file_path: &std::path::Path, salt: &str) -> Self {
        const MAX_LEGACY_SCAN_CACHE_BYTES: u64 = 256 * 1024 * 1024;
        let mut cache = Self::new(salt, false);
        let Ok(file) = std::fs::File::open(file_path) else {
            return cache;
        };
        let Ok(mut decoder) = zstd::stream::read::Decoder::new(file) else {
            return cache;
        };
        if decoder
            .window_log_max(crate::zstd_frame::DEFAULT_ZSTD_WINDOW_LOG_MAX)
            .is_err()
        {
            return cache;
        }
        let mut limited = std::io::Read::take(decoder, MAX_LEGACY_SCAN_CACHE_BYTES + 1);
        let Ok(disk) = serde_json::from_reader::<_, DiskScanCache>(std::io::BufReader::with_capacity(256 * 1024, &mut limited)) else {
            return cache;
        };
        if limited.limit() == 0 {
            return cache;
        }
        if disk.version == SCAN_CACHE_VERSION && disk.salt == salt {
            cache.files = disk.files;
        }
        cache
    }

    pub fn save_to_file(&mut self, file_path: &std::path::Path) {
        if !self.dirty {
            return;
        }
        let disk = DiskScanCache {
            version: SCAN_CACHE_VERSION,
            salt: self.salt.clone(),
            files: self.files.clone(),
        };
        let Ok(json_bytes) = serde_json::to_vec(&disk) else {
            return;
        };
        let Ok(compressed) = zstd::stream::encode_all(json_bytes.as_slice(), 1) else {
            return;
        };
        if let Some(parent) = file_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = file_path.with_extension("zst.tmp");
        if std::fs::write(&tmp, &compressed).is_ok() {
            if std::fs::rename(&tmp, file_path).is_err() {
                let _ = std::fs::remove_file(file_path);
                let _ = std::fs::rename(&tmp, file_path);
            }
            self.dirty = false;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn remember(&mut self, key: &str, stamp: &str, signature: &str) {
        let fingerprints = self.fingerprints.as_mut().unwrap();
        if fingerprints.len() >= 100000 && !fingerprints.contains_key(key) {
            if let Some(first) = self.fingerprint_order.first().cloned() {
                fingerprints.remove(&first);
                self.fingerprint_order.remove(0);
            }
        }
        if !fingerprints.contains_key(key) {
            self.fingerprint_order.push(key.to_string());
        }
        fingerprints.insert(key.to_string(), (stamp.to_string(), signature.to_string()));
    }
}

fn outcome_signature(outcome: &Outcome) -> String {
    let value = json!({"records": outcome.records, "sessions": outcome.sessions, "partial": outcome.partial,
        "skipped": outcome.skipped, "errors": outcome.errors, "failure": outcome.failure});
    let mut hasher = Sha256::new();
    hasher.update(stringify(&value).as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn listing_signature(walk: &[SurveyEntry]) -> String {
    stringify(&Value::Array(walk.iter().map(|entry| json!([entry.agent, entry.detected, entry.errors, entry.index])).collect()))
}

fn parsed_file(agent: &str, file: &str, salt: &str, audit: &mut Audit, cache: Option<&mut ScanCache>, known_stamp: Option<Option<&str>>) -> Outcome {
    let cache = match cache {
        Some(cache) => cache,
        None => return parse_file(agent, file, salt, audit),
    };
    let key = format!("{agent}\0{file}");
    cache.seen.insert(key.clone());
    let stamp: Option<String> = match known_stamp {
        Some(known) => known.map(|s| s.to_string()),
        None => file_stamp(file, agent).ok(),
    };
    if let Some(hit) = cache.files.get(&key) {
        if let Some(stamp) = &stamp {
            if &hit.stamp == stamp {
                if let Some(full) = cache.load_full_entry(&key) {
                    return full.outcome;
                }
            }
        }
    }
    let prev_full = if cache
        .files
        .get(&key)
        .is_some_and(|hit| hit.tail.is_some())
    {
        cache.load_full_entry(&key)
    } else {
        None
    };
    let (prev_tail, prev_records) = prev_full
        .as_ref()
        .map(|hit| (hit.tail.as_ref(), hit.outcome.records.as_deref()))
        .unwrap_or((None, None));
    let (outcome, next_tail) = parse_file_with_tail(agent, file, salt, audit, prev_tail, prev_records);
    match (&outcome.failure, &stamp) {
        (Some(_), _) | (_, None) => {
            cache.mark_remove(&key);
            if let Some(fingerprints) = cache.fingerprints.as_mut() {
                fingerprints.remove(&key);
            }
        }
        (None, Some(stamp)) => {
            cache.mark_upsert(key.clone(), CachedFile::from_outcome(stamp.clone(), outcome.clone(), next_tail));
            if cache.fingerprints.is_some() {
                let signature = outcome_signature(&outcome);
                cache.remember(&key, stamp, &signature);
            }
        }
    }
    outcome
}

pub struct RefreshReport {
    pub changed: bool,
    pub failures: usize,
}

pub fn refresh_cache(selected_roots: &Value, salt: &str, audit: &mut Audit, cache: &mut ScanCache, prepared: Option<&[SurveyEntry]>) -> RefreshReport {
    if cache.salt != salt {
        cache.files.clear();
        if let Some(fingerprints) = cache.fingerprints.as_mut() {
            fingerprints.clear();
        }
        cache.fingerprint_order.clear();
        cache.salt = salt.to_string();
        cache.listing = None;
        cache.dirty = true;
        cache.dirty_keys.clear();
        cache.removed_keys.clear();
        cache.reset_db = true;
        cache.committed_sequence = None;
        cache.agent_index_stamps.clear();
    }
    let mut report = RefreshReport { changed: false, failures: 0 };
    let mut seen: HashSet<String> = HashSet::new();
    let owned;
    let walk = match prepared {
        Some(walk) => walk,
        None => {
            owned = survey(selected_roots, audit);
            &owned
        }
    };
    for entry in walk {
        let mut extra_files: Vec<(String, Option<String>)> = entry
            .files
            .iter()
            .map(|file| (file.clone(), entry.stamps.get(file).cloned().flatten()))
            .collect();
        if entry.agent == "codex" {
            let roots: Vec<String> = selected_roots
                .get("codex")
                .and_then(|v| v.as_array())
                .map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect())
                .unwrap_or_default();
            for db_file in policy::codex_state_dbs(&roots) {
                let db_stamp = file_stamp(&db_file, "codex").ok();
                extra_files.push((db_file, db_stamp));
            }
        }
        for (file, stamp) in &extra_files {
            let key = format!("{}\0{file}", entry.agent);
            seen.insert(key.clone());
            let hit_stamp = cache.files.get(&key).map(|h| h.stamp.clone());
            let fingerprint = cache.fingerprints.as_ref().and_then(|f| f.get(&key).cloned());
            if let Some(stamp) = stamp {
                if hit_stamp.as_deref() == Some(stamp.as_str()) || fingerprint.as_ref().map(|(s, _)| s == stamp).unwrap_or(false) {
                    continue;
                }
            }
            let prev_full = if cache.files.contains_key(&key) {
                cache.load_full_entry(&key)
            } else {
                None
            };
            let (prev_tail, prev_records) = prev_full
                .as_ref()
                .map(|hit| (hit.tail.as_ref(), hit.outcome.records.as_deref()))
                .unwrap_or((None, None));
            let (outcome, next_tail) = parse_file_with_tail(&entry.agent, file, salt, audit, prev_tail, prev_records);
            if outcome.failure.is_some() || stamp.is_none() {
                cache.mark_remove(&key);
                if let Some(fingerprints) = cache.fingerprints.as_mut() {
                    fingerprints.remove(&key);
                }
                report.failures += 1;
                report.changed = true;
                continue;
            }
            let stamp = stamp.clone().unwrap();
            let serialized = outcome_signature(&outcome);
            let changed = match &fingerprint {
                Some((_, old)) => old != &serialized,
                None => match &prev_full {
                    Some(hit) => outcome_signature(&hit.outcome) != serialized,
                    None => true,
                },
            };
            if changed {
                report.changed = true;
            }
            cache.mark_upsert(key.clone(), CachedFile::from_outcome(stamp.clone(), outcome, next_tail));
            if cache.fingerprints.is_some() {
                cache.remember(&key, &stamp, &serialized);
            }
        }
    }
    let signature = listing_signature(walk);
    if cache.listing.as_deref() != Some(signature.as_str()) {
        cache.listing = Some(signature);
        report.changed = true;
    }
    let keys: Vec<String> = cache.files.keys().cloned().collect();
    for key in keys {
        if !seen.contains(&key) {
            cache.mark_remove(&key);
            report.changed = true;
        }
    }
    if cache.fingerprints.is_some() {
        let keys: Vec<String> = cache.fingerprints.as_ref().unwrap().keys().cloned().collect();
        for key in keys {
            if !seen.contains(&key) {
                cache.fingerprints.as_mut().unwrap().remove(&key);
                report.changed = true;
            }
        }
    }
    report
}

pub struct ScanOptions<'a> {
    pub cache: Option<&'a mut ScanCache>,
    pub prepared: Option<&'a [SurveyEntry]>,
}

pub fn scan_sources(selected_roots: &Value, salt: &str, audit: &mut Audit, options: ScanOptions) -> Scan {
    scan_sources_incremental(selected_roots, salt, audit, options.cache, options.prepared, None).0
}

pub fn scan_sources_incremental(
    selected_roots: &Value,
    salt: &str,
    audit: &mut Audit,
    cache: Option<&mut ScanCache>,
    prepared: Option<&[SurveyEntry]>,
    committed_store_sequence: Option<i64>,
) -> (Scan, ScanDeltaInfo) {
    scan_sources_incremental_for_agents(
        selected_roots,
        salt,
        audit,
        cache,
        prepared,
        committed_store_sequence,
        None,
    )
}

pub fn scan_sources_incremental_for_agents(
    selected_roots: &Value,
    salt: &str,
    audit: &mut Audit,
    mut cache: Option<&mut ScanCache>,
    prepared: Option<&[SurveyEntry]>,
    committed_store_sequence: Option<i64>,
    dirty_agents: Option<&HashSet<String>>,
) -> (Scan, ScanDeltaInfo) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut salt_reset = false;
    if let Some(cache) = cache.as_mut() {
        if cache.salt != salt {
            cache.files.clear();
            if let Some(fingerprints) = cache.fingerprints.as_mut() {
                fingerprints.clear();
            }
            cache.fingerprint_order.clear();
            cache.salt = salt.to_string();
            cache.dirty = true;
            cache.dirty_keys.clear();
            cache.removed_keys.clear();
            cache.reset_db = true;
            cache.committed_sequence = None;
            cache.agent_index_stamps.clear();
            salt_reset = true;
        }
        cache.seen = HashSet::new();
    }
    let delta_sync_ready = !salt_reset
        && committed_store_sequence.is_some_and(|seq| {
            seq > 0
                && cache
                    .as_deref()
                    .and_then(|c| c.committed_sequence)
                    == Some(seq)
        });
    let mut result = Scan::new();
    let mut delta_info = ScanDeltaInfo::default();
    let mut physical: HashSet<String> = HashSet::new();
    // shared key -> (owner agent, owner id, owner record)
    let mut shared: HashMap<String, (String, String, Value)> = HashMap::new();
    // O(1) index into `result[agent].records` by `(agent, record_id)` for cross-agent sharedKey updates.
    let mut record_positions: HashMap<(String, String), usize> = HashMap::new();
    let owned;
    let walk = match prepared {
        Some(walk) => walk,
        None => {
            owned = survey(selected_roots, audit);
            &owned
        }
    };
    let mut any_timeout = false;
    let prune_to_dirty = delta_sync_ready
        && dirty_agents.is_some_and(|set| !set.is_empty());
    for entry in walk {
        let agent = entry.agent.clone();
        if prune_to_dirty && !dirty_agents.is_some_and(|set| set.contains(&agent)) {
            if let Some(cache_ref) = cache.as_deref_mut() {
                let prefix = format!("{agent}\0");
                let existing_keys: Vec<String> = cache_ref
                    .files
                    .keys()
                    .filter(|k| k.starts_with(&prefix))
                    .cloned()
                    .collect();
                for k in existing_keys {
                    cache_ref.seen.insert(k);
                }
            }
            continue;
        }
        let started = now_ms();
        let detected = entry.detected;
        let mut errors: Vec<String> = entry.errors.clone();
        let add_error = |errors: &mut Vec<String>, code: &str| {
            if !errors.iter().any(|e| e == code) {
                errors.push(code.to_string());
            }
        };
        let mut all_files = entry.files.clone();
        let mut mode_conflict = false;
        if agent == "cursor"
            && all_files.iter().any(|f| re_csv_ext().is_match(f))
            && all_files.iter().any(|f| re_ndjson_or_db_ext().is_match(f))
        {
            add_error(&mut errors, "CURSOR_SOURCE_MODE_CONFLICT");
            all_files.clear();
            mode_conflict = true;
        }
        if agent == "copilot"
            && all_files.iter().any(|f| path::basename(f) == "events.jsonl" && path::basename(&path::dirname(&path::dirname(f))) == "session-state")
            && all_files.iter().any(|f| f.split(['/', '\\']).any(|p| p == "otel"))
        {
            add_error(&mut errors, "COPILOT_SOURCE_MODE_CONFLICT");
            all_files.clear();
            mode_conflict = true;
        }
        let mut encoding_conflicts: HashSet<String> = HashSet::new();
        if agent == "deepseek" {
            let mut counts: HashMap<String, usize> = HashMap::new();
            for file in &all_files {
                *counts.entry(path::dirname(file)).or_default() += 1;
            }
            for (dir, count) in counts {
                if count > 1 {
                    encoding_conflicts.insert(dir);
                    add_error(&mut errors, "DEEPSEEK_ENCODING_CONFLICT");
                }
            }
        }
        all_files.sort_by_key(|f| f.ends_with(".db"));

        let mut eligible_files: Vec<(String, Option<String>)> = Vec::new();
        let mut eligible_seen: HashSet<String> = HashSet::new();
        for file in &all_files {
            if encoding_conflicts.contains(&path::dirname(file)) {
                continue;
            }
            if physical.contains(file) || !eligible_seen.insert(file.clone()) {
                continue;
            }
            let stamp = match entry.stamps.get(file) {
                Some(known) => known.clone(),
                None => file_stamp(file, &agent).ok(),
            };
            eligible_files.push((file.clone(), stamp));
        }

        let codex_state_dbs: Vec<(String, Option<String>)> = if agent == "codex" {
            let roots: Vec<String> = selected_roots
                .get("codex")
                .and_then(|v| v.as_array())
                .map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect())
                .unwrap_or_default();
            policy::codex_state_dbs(&roots)
                .into_iter()
                .filter(|f| !physical.contains(f) && !eligible_seen.contains(f))
                .map(|f| {
                    let st = file_stamp(&f, "codex").ok();
                    (f, st)
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut misses: Vec<usize> = Vec::new();
        let mut codex_db_misses: Vec<usize> = Vec::new();
        let mut prev_detailed_sessions: HashSet<String> = HashSet::new();
        let mut current_agent_keys: HashSet<String> = HashSet::with_capacity(eligible_files.len() + codex_state_dbs.len());

        for (idx, (file, stamp)) in eligible_files.iter().enumerate() {
            let key = format!("{agent}\0{file}");
            current_agent_keys.insert(key.clone());
            if let Some(cache_ref) = cache.as_deref_mut() {
                cache_ref.seen.insert(key.clone());
                if let Some(hit) = cache_ref.files.get(&key) {
                    if agent == "codex" && !file.ends_with(".db") && !file.ends_with(".sqlite") {
                        let s = hit.summary_ref();
                        for sk in s.session_keys {
                            prev_detailed_sessions.insert(sk);
                        }
                    }
                    if let Some(st) = stamp.as_deref() {
                        if hit.stamp == st {
                            continue;
                        }
                    }
                }
                misses.push(idx);
            } else {
                misses.push(idx);
            }
        }
        for (idx, (db_file, stamp)) in codex_state_dbs.iter().enumerate() {
            let key = format!("{agent}\0{db_file}");
            current_agent_keys.insert(key.clone());
            if let Some(cache_ref) = cache.as_deref_mut() {
                cache_ref.seen.insert(key.clone());
                if let (Some(hit), Some(st)) = (cache_ref.files.get(&key), stamp.as_deref()) {
                    if hit.stamp == st {
                        continue;
                    }
                }
            }
            codex_db_misses.push(idx);
        }

        let agent_prefix = format!("{agent}\0");
        let agent_had_removed_file = cache.as_deref().is_some_and(|c| {
            c.files
                .keys()
                .any(|k| k.starts_with(&agent_prefix) && !current_agent_keys.contains(k))
        });
        let index_changed = cache
            .as_deref()
            .and_then(|c| c.agent_index_stamps.get(&agent))
            .is_none_or(|prev| prev != &entry.index);

        // Parse ONLY cache misses (in parallel when >=2 misses), largest files first to eliminate tail stalls.
        let mut agent_timed_out = false;
        let mut fresh_outcomes: HashMap<usize, Outcome> = HashMap::with_capacity(misses.len());
        if misses.len() >= 2 {
            // Schedule largest files first (estimated from stamp prefix "<len>:<mtime>") so no huge file sits at tail.
            misses.sort_by(|&a, &b| {
                let len_of = |idx: usize| -> u64 {
                    eligible_files[idx]
                        .1
                        .as_deref()
                        .and_then(|st| st.split(':').next())
                        .and_then(|n| n.parse::<u64>().ok())
                        .unwrap_or(0)
                };
                len_of(b).cmp(&len_of(a))
            });
            let timed_out = std::sync::Arc::new(AtomicBool::new(false));
            // Hydrate previous records ONLY for the few modified files that have a valid tail checkpoint.
            let mut hydrated_tails: HashMap<String, CachedFile> = HashMap::new();
            if let Some(cache_ro) = cache.as_deref() {
                for &file_idx in &misses {
                    let (ref file, _) = eligible_files[file_idx];
                    let key = format!("{agent}\0{file}");
                    if cache_ro
                        .files
                        .get(&key)
                        .is_some_and(|hit| hit.tail.is_some() && hit.records_evicted)
                    {
                        if let Some(full) = cache_ro.load_full_entry(&key) {
                            hydrated_tails.insert(key, full);
                        }
                    }
                }
            }
            let salt_owned = salt.to_owned();
            let jobs: Vec<_> = misses
                .iter()
                .enumerate()
                .map(|(pos, &file_idx)| {
                    let (ref file, _) = eligible_files[file_idx];
                    let key = format!("{agent}\0{file}");
                    let (prev_tail, prev_records) = hydrated_tails
                        .remove(&key)
                        .map(|hit| (hit.tail, hit.outcome.records))
                        .unwrap_or_else(|| {
                            cache
                                .as_deref()
                                .and_then(|c| c.files.get(&key))
                                .map(|hit| (hit.tail.clone(), hit.outcome.records.clone()))
                                .unwrap_or((None, None))
                        });
                    let agent_owned = agent.clone();
                    let file_owned = file.clone();
                    let salt_c = salt_owned.clone();
                    let timed_out_c = std::sync::Arc::clone(&timed_out);
                    move || {
                        if timed_out_c.load(Ordering::Relaxed)
                            || now_ms() - started > SOURCE_SCAN_TIMEOUT_MS
                        {
                            timed_out_c.store(true, Ordering::Relaxed);
                            return (pos, None);
                        }
                        let mut local_audit = Audit::new();
                        let (outcome, next_tail) = parse_file_with_tail(
                            &agent_owned,
                            &file_owned,
                            &salt_c,
                            &mut local_audit,
                            prev_tail.as_ref(),
                            prev_records.as_deref(),
                        );
                        (pos, Some((local_audit.reads, outcome, next_tail)))
                    }
                })
                .collect();
            let results = run_on_scan_pool(jobs);
            agent_timed_out = timed_out.load(Ordering::Relaxed);
            for (pos, maybe_res) in results {
                if let Some((reads, outcome, next_tail)) = maybe_res {
                    audit.reads += reads;
                    let file_idx = misses[pos];
                    let (ref file, ref stamp) = eligible_files[file_idx];
                    if let Some(cache_ref) = cache.as_deref_mut() {
                        let key = format!("{agent}\0{file}");
                        match (&outcome.failure, stamp) {
                            (Some(_), _) | (_, None) => {
                                cache_ref.mark_remove(&key);
                                if let Some(fingerprints) = cache_ref.fingerprints.as_mut() {
                                    fingerprints.remove(&key);
                                }
                            }
                            (None, Some(st)) => {
                                cache_ref.mark_upsert(
                                    key.clone(),
                                    CachedFile::from_outcome(st.clone(), outcome.clone(), next_tail),
                                );
                                if cache_ref.fingerprints.is_some() {
                                    let signature = outcome_signature(&outcome);
                                    cache_ref.remember(&key, st, &signature);
                                }
                            }
                        }
                    }
                    fresh_outcomes.insert(file_idx, outcome);
                }
            }
        } else if let Some(&file_idx) = misses.first() {
            if now_ms() - started > SOURCE_SCAN_TIMEOUT_MS {
                agent_timed_out = true;
            } else {
                let (ref file, ref stamp) = eligible_files[file_idx];
                let known_stamp = Some(stamp.as_deref());
                let outcome = parsed_file(&agent, file, salt, audit, cache.as_deref_mut(), known_stamp);
                fresh_outcomes.insert(file_idx, outcome);
            }
        }

        let mut fresh_codex_db_outcomes: HashMap<usize, Outcome> = HashMap::new();
        for &idx in &codex_db_misses {
            if now_ms() - started > SOURCE_SCAN_TIMEOUT_MS {
                agent_timed_out = true;
                break;
            }
            let (ref db_file, ref stamp) = codex_state_dbs[idx];
            let outcome = parsed_file(&agent, db_file, salt, audit, cache.as_deref_mut(), Some(stamp.as_deref()));
            fresh_codex_db_outcomes.insert(idx, outcome);
        }

        if agent_timed_out {
            any_timeout = true;
            add_error(&mut errors, "SOURCE_TIMEOUT");
        }

        // Fast incremental delta eligibility:
        // When `ScanCache` is synced to `Store`'s current sequence and no structural/cross-agent
        // complications exist for this agent, emit ONLY dirty files' records & sessions while
        // computing exact agent-wide status summary in O(F) from cached `FileSummary` structs
        // (zero cloning of tens of thousands of historical records!).
        // Preload Codex state DB entries once (avoiding double decompression in eligibility + delta).
        let mut loaded_codex_dbs: HashMap<String, CachedFile> = HashMap::new();
        let can_agent_delta = delta_sync_ready
            && !agent_timed_out
            && !mode_conflict
            && !agent_had_removed_file
            && encoding_conflicts.is_empty()
            && !matches!(agent.as_str(), "copilot" | "workbuddy" | "cursor" | "continue" | "qoder")
            && cache.as_deref().is_some_and(|c| {
                let mut dirty_detailed: HashSet<String> = HashSet::new();
                let eligible_ok = eligible_files.iter().enumerate().all(|(i, (file, _))| {
                    let key = format!("{agent}\0{file}");
                    if let Some(o) = fresh_outcomes.get(&i) {
                        if o.failure.is_some() {
                            return false;
                        }
                        let s = FileSummary::from_outcome(o);
                        if agent == "codex" && !file.ends_with(".db") && !file.ends_with(".sqlite") {
                            for sk in &s.session_keys {
                                dirty_detailed.insert(sk.clone());
                            }
                        }
                        !s.has_shared_keys && !s.has_session_aggregate && !s.has_duplicate_ids
                    } else if let Some(hit) = c.files.get(&key) {
                        if hit.outcome.failure.is_some() {
                            return false;
                        }
                        let s = hit.summary_ref();
                        !s.has_shared_keys && !s.has_session_aggregate && !s.has_duplicate_ids
                    } else {
                        false
                    }
                });
                if !eligible_ok {
                    return false;
                }
                if codex_state_dbs.is_empty() {
                    return true;
                }
                if !fresh_codex_db_outcomes.is_empty() {
                    return false;
                }
                let mut seen_db_ids: HashSet<String> = HashSet::new();
                codex_state_dbs.iter().all(|(db_file, _)| {
                    let key = format!("{agent}\0{db_file}");
                    let Some(hit) = c.load_full_entry(&key) else {
                        return false;
                    };
                    if hit.outcome.failure.is_some() {
                        return false;
                    }
                    let s = hit.summary_ref();
                    if s.has_shared_keys || s.has_duplicate_ids {
                        return false;
                    }
                    if let Some(ref recs) = hit.outcome.records {
                        for rec in recs {
                            if let Some(id) = rec.get("id").and_then(Value::as_str) {
                                if !seen_db_ids.insert(id.to_owned()) {
                                    return false;
                                }
                            }
                            if rec.get("accountingKind").and_then(Value::as_str) == Some("session-aggregate") {
                                if let Some(sk) = rec.get("sessionKey").and_then(Value::as_str) {
                                    if !prev_detailed_sessions.contains(sk) && dirty_detailed.contains(sk) {
                                        return false;
                                    }
                                }
                            }
                        }
                    }
                    loaded_codex_dbs.insert(key, hit);
                    true
                })
            });

        if can_agent_delta {
            let mut summary_override = AgentSummaryOverride::default();
            let mut delta_records: Vec<Value> = Vec::new();
            let mut seen_sessions = Map::new();
            let mut all_detailed_sessions: HashSet<String> = HashSet::new();
            let mut file_count = 0usize;
            let mut skipped = 0usize;
            let mut partial = false;
            let cache_ro = cache.as_deref().unwrap();

            for (idx, (file, _)) in eligible_files.iter().enumerate() {
                physical.insert(file.clone());
                file_count += 1;
                let key = format!("{agent}\0{file}");
                let (is_dirty, outcome_ref, file_sum) = if let Some(o) = fresh_outcomes.get(&idx) {
                    (true, o, FileSummary::from_outcome(o))
                } else if let Some(hit) = cache_ro.files.get(&key) {
                    (false, &hit.outcome, hit.summary_ref())
                } else {
                    continue;
                };
                if agent == "codex" && !file.ends_with(".db") && !file.ends_with(".sqlite") {
                    for sk in &file_sum.session_keys {
                        all_detailed_sessions.insert(sk.clone());
                    }
                }
                if outcome_ref.partial {
                    partial = true;
                }
                skipped += outcome_ref.skipped;
                for code in &outcome_ref.errors {
                    add_error(&mut errors, code);
                }
                summary_override.observed_records += file_sum.record_count;
                if let Some(ref mn) = file_sum.min_ts {
                    if summary_override.coverage_start.as_deref().is_none_or(|c| mn.as_str() < c) {
                        summary_override.coverage_start = Some(mn.clone());
                    }
                }
                if let Some(ref mx) = file_sum.max_ts {
                    if summary_override.coverage_end.as_deref().is_none_or(|c| mx.as_str() > c) {
                        summary_override.coverage_end = Some(mx.clone());
                    }
                }
                for i in 0..5 {
                    summary_override.field_known[i] += file_sum.field_known[i];
                }
                summary_override.has_non_measured |= file_sum.has_non_measured;
                for (q, cnt) in file_sum.quality_issues {
                    *summary_override.quality_issues.entry(q).or_default() += cnt;
                }
                if is_dirty {
                    sessions::merge(&mut seen_sessions, &outcome_ref.sessions);
                    if let Some(ref recs) = outcome_ref.records {
                        delta_records.extend(recs.iter().cloned());
                    }
                } else if index_changed && matches!(agent.as_str(), "codex" | "antigravity") {
                    sessions::merge(&mut seen_sessions, &outcome_ref.sessions);
                }
            }
            const SUMMARY_FIELDS: [&str; 5] = ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"];
            for (db_file, _) in &codex_state_dbs {
                physical.insert(db_file.clone());
                file_count += 1;
                let key = format!("{agent}\0{db_file}");
                let Some(hit) = loaded_codex_dbs.remove(&key).or_else(|| cache_ro.load_full_entry(&key)) else {
                    continue;
                };
                let outcome_ref = &hit.outcome;
                if outcome_ref.partial {
                    partial = true;
                }
                skipped += outcome_ref.skipped;
                for code in &outcome_ref.errors {
                    add_error(&mut errors, code);
                }
                if let Some(ref recs) = outcome_ref.records {
                    for rec in recs {
                        let sk = rec.get("sessionKey").and_then(Value::as_str).unwrap_or("");
                        if rec.get("accountingKind").and_then(Value::as_str) == Some("session-aggregate")
                            && all_detailed_sessions.contains(sk)
                        {
                            continue;
                        }
                        summary_override.observed_records += 1;
                        if let Some(ts) = rec.get("timestamp").and_then(Value::as_str) {
                            if summary_override.coverage_start.as_deref().is_none_or(|c| ts < c) {
                                summary_override.coverage_start = Some(ts.to_owned());
                            }
                            if summary_override.coverage_end.as_deref().is_none_or(|c| ts > c) {
                                summary_override.coverage_end = Some(ts.to_owned());
                            }
                        }
                        if !truthy(rec.get("usageConflict")) {
                            for (i, field) in SUMMARY_FIELDS.iter().enumerate() {
                                if rec.get(*field).is_some_and(|v| !v.is_null()) {
                                    summary_override.field_known[i] += 1;
                                }
                            }
                        }
                        let quality = rec.get("quality").and_then(Value::as_str).unwrap_or("");
                        if quality != "measured" {
                            summary_override.has_non_measured = true;
                            *summary_override.quality_issues.entry(quality.to_owned()).or_default() += 1;
                        }
                    }
                }
                if index_changed {
                    sessions::merge(&mut seen_sessions, &outcome_ref.sessions);
                }
            }

            if agent == "codex" && !seen_sessions.is_empty() {
                let roots: Vec<String> = selected_roots
                    .get("codex")
                    .and_then(|v| v.as_array())
                    .map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect())
                    .unwrap_or_default();
                let names = policy::thread_names(&roots, audit);
                if !names.is_empty() {
                    for session in seen_sessions.values_mut() {
                        let id = session.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        if let Some(name) = names.get(id) {
                            if let Some(title) = sessions::title(Some(&json!(name))) {
                                session["title"] = json!(title);
                            }
                        }
                    }
                }
            }
            if agent == "antigravity" && !seen_sessions.is_empty() {
                antigravity::apply_summaries_to_sessions(selected_roots, audit, &mut seen_sessions);
            }

            if let Some(cache_ref) = cache.as_deref_mut() {
                cache_ref.agent_index_stamps.insert(agent.clone(), entry.index.clone());
            }
            delta_info.agent_overrides.insert(agent.clone(), summary_override);
            result.insert(
                agent,
                AgentResult {
                    records: delta_records,
                    sessions: seen_sessions.into_values().collect(),
                    detected,
                    file_count,
                    skipped,
                    partial: partial || !errors.is_empty(),
                    errors,
                    duration_ms: (now_ms() - started) as f64,
                },
            );
            continue;
        }

        // Full-agent deterministic fold path (cold start, sharedKey, copilot CLI, deleted files, etc.).
        let mut records: HashMap<String, Value> = HashMap::new();
        let mut record_order: Vec<String> = Vec::new();
        let mut detailed_sessions: HashSet<String> = HashSet::new();
        let mut seen_sessions = Map::new();
        let mut file_count = 0usize;
        let mut skipped = 0usize;
        let mut partial = false;

        for (idx, (file, _)) in eligible_files.iter().enumerate() {
            let outcome = if let Some(o) = fresh_outcomes.remove(&idx) {
                o
            } else if let Some(full) = cache.as_deref().and_then(|c| c.load_full_entry(&format!("{agent}\0{file}"))) {
                full.outcome
            } else {
                continue;
            };
            file_count += 1;
            if outcome.partial {
                partial = true;
            }
            skipped += outcome.skipped;
            for code in &outcome.errors {
                add_error(&mut errors, code);
            }
            if let Some(failure) = &outcome.failure {
                add_error(&mut errors, failure);
                continue;
            }
            let parsed = outcome.records.unwrap_or_default();
            physical.insert(file.clone());
            sessions::merge(&mut seen_sessions, &outcome.sessions);
            for record in parsed {
                if let Some(shared_key) = record.get("sharedKey").and_then(|v| v.as_str()).map(|s| s.to_string()) {
                    if let Some((owner_agent, owner_id, owner)) = shared.get(&shared_key).cloned() {
                        if owner_agent != agent {
                            let choice = select_usage_snapshot(Some(&owner), &record);
                            let snapshot = keep_identity(&owner, &choice.record);
                            if let Some(previous) = result.get_mut(&owner_agent) {
                                if let Some(&pos) = record_positions.get(&(owner_agent.clone(), owner_id.clone())) {
                                    if let Some(row) = previous.records.get_mut(pos) {
                                        *row = snapshot.clone();
                                    }
                                } else {
                                    for row in previous.records.iter_mut() {
                                        if row.get("id").and_then(|v| v.as_str()) == Some(owner_id.as_str()) {
                                            *row = snapshot.clone();
                                        }
                                    }
                                }
                            }
                            shared.insert(shared_key.clone(), (owner_agent.clone(), owner_id, snapshot));
                            if choice.issue == Some(CONFLICT) {
                                add_error(&mut errors, CONFLICT);
                                if let Some(source) = result.get_mut(&owner_agent) {
                                    source.partial = true;
                                    if !source.errors.iter().any(|e| e == CONFLICT) {
                                        source.errors.push(CONFLICT.to_string());
                                    }
                                }
                            }
                            skipped += 1;
                            continue;
                        }
                    }
                }
                if agent == "workbuddy" || agent == "codex" {
                    let session_key = record.get("sessionKey").and_then(|v| v.as_str()).unwrap_or("");
                    if file.ends_with(".db") || file.ends_with(".sqlite") {
                        if detailed_sessions.contains(session_key) {
                            continue;
                        }
                    } else if !session_key.is_empty() {
                        detailed_sessions.insert(session_key.to_string());
                    }
                }
                let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let old = records.get(&id);
                let choice = select_usage_snapshot(old, &record);
                if choice.issue == Some(CONFLICT) {
                    add_error(&mut errors, CONFLICT);
                }
                if !records.contains_key(&id) {
                    record_order.push(id.clone());
                }
                records.insert(id.clone(), choice.record.clone());
                if let Some(shared_key) = record.get("sharedKey").and_then(|v| v.as_str()) {
                    shared.insert(shared_key.to_string(), (agent.clone(), id, choice.record));
                }
            }
        }
        if agent == "codex" {
            for (idx, (db_file, _)) in codex_state_dbs.iter().enumerate() {
                if physical.contains(db_file) {
                    continue;
                }
                let outcome = if let Some(o) = fresh_codex_db_outcomes.remove(&idx) {
                    o
                } else if let Some(full) = cache.as_deref().and_then(|c| c.load_full_entry(&format!("{agent}\0{db_file}"))) {
                    full.outcome
                } else {
                    continue;
                };
                file_count += 1;
                if outcome.partial {
                    partial = true;
                }
                skipped += outcome.skipped;
                for code in &outcome.errors {
                    add_error(&mut errors, code);
                }
                if let Some(failure) = &outcome.failure {
                    add_error(&mut errors, failure);
                    continue;
                }
                let parsed = outcome.records.unwrap_or_default();
                physical.insert(db_file.clone());
                sessions::merge(&mut seen_sessions, &outcome.sessions);
                for record in parsed {
                    let session_key = record.get("sessionKey").and_then(|v| v.as_str()).unwrap_or("");
                    if record.get("accountingKind").and_then(|v| v.as_str()) == Some("session-aggregate")
                        && detailed_sessions.contains(session_key)
                    {
                        continue;
                    }
                    let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let old = records.get(&id);
                    let choice = select_usage_snapshot(old, &record);
                    if choice.issue == Some(CONFLICT) {
                        add_error(&mut errors, CONFLICT);
                    }
                    if !records.contains_key(&id) {
                        record_order.push(id.clone());
                    }
                    records.insert(id, choice.record);
                }
            }
        }
        if agent == "codex" && !seen_sessions.is_empty() {
            let roots: Vec<String> = selected_roots.get("codex").and_then(|v| v.as_array()).map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect()).unwrap_or_default();
            let names = policy::thread_names(&roots, audit);
            if !names.is_empty() {
                for session in seen_sessions.values_mut() {
                    let id = session.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    if let Some(name) = names.get(id) {
                        if let Some(title) = sessions::title(Some(&json!(name))) {
                            session["title"] = json!(title);
                        }
                    }
                }
            }
        }
        if agent == "antigravity" && !seen_sessions.is_empty() {
            antigravity::apply_summaries_to_sessions(selected_roots, audit, &mut seen_sessions);
        }
        if let Some(cache_ref) = cache.as_deref_mut() {
            cache_ref.agent_index_stamps.insert(agent.clone(), entry.index.clone());
        }
        let mut retained: Vec<Value> = record_order
            .iter()
            .map(|id| records[id].clone())
            .filter(|record| {
                record.get("accountingKind").and_then(|v| v.as_str()) != Some("session-aggregate")
                    || !record.get("sessionKey").and_then(|v| v.as_str()).map(|k| detailed_sessions.contains(k)).unwrap_or(false)
            })
            .collect();
        if agent == "copilot" && retained.iter().any(|r| r.get("entry").and_then(|v| v.as_str()) == Some("cli")) {
            let intervals = batch1::copilot_intervals(&retained);
            for code in intervals.warnings {
                add_error(&mut errors, &code);
            }
            retained = intervals.records;
        }
        let retained_keys: HashSet<String> = retained
            .iter()
            .filter_map(|r| r.get("sessionKey").and_then(|v| v.as_str()).map(str::to_owned))
            .collect();
        let listed_raw = if agent == "continue" {
            continue_sessions(selected_roots, salt, audit)
        } else if agent == "cursor" {
            cursor_sessions(selected_roots, salt, audit)
        } else if agent == "qoder" {
            seen_sessions
                .values()
                .filter(|entry| {
                    entry.get("key").and_then(|v| v.as_str()).is_some_and(|k| !retained_keys.contains(k))
                        && entry.get("at").and_then(|v| v.as_str()).is_some()
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let mut sessions_out: Vec<Value> = seen_sessions
            .values()
            .filter(|entry| entry.get("key").and_then(|v| v.as_str()).is_some_and(|k| retained_keys.contains(k)))
            .cloned()
            .collect();
        let existing_keys: HashSet<String> = sessions_out
            .iter()
            .filter_map(|entry| entry.get("key").and_then(|v| v.as_str()).map(str::to_owned))
            .collect();
        let mut added_listed = 0usize;
        for entry in listed_raw {
            let key = entry.get("key").and_then(|v| v.as_str()).unwrap_or("");
            if existing_keys.contains(key) {
                if let Some(existing) = sessions_out.iter_mut().find(|item| item.get("key").and_then(|v| v.as_str()) == Some(key)) {
                    if existing.get("title").map(|v| v.is_null()).unwrap_or(true) && !entry.get("title").map(|v| v.is_null()).unwrap_or(true) {
                        existing["title"] = entry["title"].clone();
                    }
                    if existing.get("cwd").map(|v| v.is_null()).unwrap_or(true) && !entry.get("cwd").map(|v| v.is_null()).unwrap_or(true) {
                        existing["cwd"] = entry["cwd"].clone();
                    }
                }
            } else {
                sessions_out.push(entry);
                added_listed += 1;
            }
        }
        for (pos, rec) in retained.iter().enumerate() {
            if let Some(id) = rec.get("id").and_then(|v| v.as_str()) {
                record_positions.insert((agent.clone(), id.to_owned()), pos);
            }
        }
        result.insert(
            agent.clone(),
            AgentResult {
                records: retained,
                sessions: sessions_out,
                detected: detected || added_listed > 0,
                file_count,
                skipped,
                partial: partial || !errors.is_empty(),
                errors,
                duration_ms: (now_ms() - started) as f64,
            },
        );
    }
    if let Some(cache) = cache.as_mut() {
        cache.listing = Some(listing_signature(walk));
        if !any_timeout {
            let keys: Vec<String> = cache.files.keys().cloned().collect();
            for key in keys {
                if !cache.seen.contains(&key) {
                    cache.mark_remove(&key);
                }
            }
            if cache.fingerprints.is_some() {
                let keys: Vec<String> = cache.fingerprints.as_ref().unwrap().keys().cloned().collect();
                for key in keys {
                    if !cache.seen.contains(&key) {
                        cache.fingerprints.as_mut().unwrap().remove(&key);
                    }
                }
            }
        }
    }
    (result, delta_info)
}

#[cfg(test)]
mod scan_cache_tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn scan_cache_persists_and_reloads_compressed_entries() {
        let dir = tempdir().unwrap();
        let cache_file = dir.path().join("scan-cache-v1.zst");
        let mut cache = ScanCache::new("salt-a", false);
        cache.files.insert(
            "codex\0demo.jsonl".to_string(),
            CachedFile::from_outcome(
                "123:456".to_string(),
                Outcome {
                    records: Some(vec![json!({"id": "r1", "totalTokens": 42})]),
                    sessions: vec![json!({"key": "k1", "id": "s1"})],
                    partial: false,
                    skipped: 0,
                    errors: Vec::new(),
                    failure: None,
                },
                None,
            ),
        );
        cache.dirty = true;
        cache.save_to_file(&cache_file);
        assert!(!cache.dirty);
        assert!(cache_file.is_file());

        let loaded = ScanCache::load_from_file(&cache_file, "salt-a");
        assert_eq!(loaded.files.len(), 1);
        assert_eq!(loaded.files["codex\0demo.jsonl"].stamp, "123:456");

        let wrong_salt = ScanCache::load_from_file(&cache_file, "salt-b");
        assert!(wrong_salt.files.is_empty());
    }

    #[test]
    fn workbuddy_rounding_clamps_small_delta_only_when_total_matches() {
        let off_by_one = json!({
            "prompt_tokens": 169122,
            "completion_tokens": 19,
            "total_tokens": 169141,
            "completion_tokens_details": { "reasoning_tokens": 20 }
        });
        let cleaned = normalize_workbuddy_usage_rounding(&off_by_one);
        assert_eq!(cleaned["completion_tokens_details"]["reasoning_tokens"], json!(19));

        let real_mismatch = json!({
            "prompt_tokens": 1000,
            "completion_tokens": 10,
            "total_tokens": 1010,
            "completion_tokens_details": { "reasoning_tokens": 50 }
        });
        let untouched = normalize_workbuddy_usage_rounding(&real_mismatch);
        assert_eq!(untouched["completion_tokens_details"]["reasoning_tokens"], json!(50));
    }

    #[test]
    fn codex_and_claude_tail_resume_matches_full_parse_and_recovers_from_truncation() {
        let dir = tempdir().unwrap();
        let mut audit = Audit::new();

        // 1. Codex JSONL: 4 consecutive small (<4KB) appends verify head_len/head_hash advances cleanly.
        let codex_file = dir.path().join("rollout-2026-12-04T00-00-00-test.jsonl");
        let codex_turn1 = concat!(
            r#"{"timestamp":"2026-12-04T01:00:00.000Z","type":"session_meta","payload":{"id":"sess-tail-1","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T01:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T01:00:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":5,"total_tokens":130},"total_token_usage":{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":5,"total_tokens":130}}}}"#, "\n"
        );
        let codex_turn2 = concat!(
            r#"{"timestamp":"2026-12-04T01:05:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":50,"output_tokens":40,"reasoning_output_tokens":10,"total_tokens":240},"total_token_usage":{"input_tokens":300,"cached_input_tokens":70,"output_tokens":70,"reasoning_output_tokens":15,"total_tokens":370}}}}"#, "\n"
        );
        let codex_turn3 = concat!(
            r#"{"timestamp":"2026-12-04T01:10:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":150,"cached_input_tokens":10,"output_tokens":25,"reasoning_output_tokens":0,"total_tokens":175},"total_token_usage":{"input_tokens":450,"cached_input_tokens":80,"output_tokens":95,"reasoning_output_tokens":15,"total_tokens":545}}}}"#, "\n"
        );
        let codex_turn4 = concat!(
            r#"{"timestamp":"2026-12-04T01:15:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":80,"cached_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":100},"total_token_usage":{"input_tokens":530,"cached_input_tokens":80,"output_tokens":115,"reasoning_output_tokens":15,"total_tokens":645}}}}"#, "\n"
        );
        fs::write(&codex_file, codex_turn1).unwrap();
        let file_str = codex_file.to_string_lossy().to_string();
        let (out1, tail1) = parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, None, None);
        let t1 = tail1.as_ref().expect("codex parser must emit a tail checkpoint");
        assert_eq!(out1.records.as_ref().map(Vec::len), Some(1));
        assert_eq!(t1.head_len as usize, codex_turn1.len());

        // Append turns 2, 3, 4 consecutively while file stays < 4KB.
        let acc2 = format!("{codex_turn1}{codex_turn2}");
        fs::write(&codex_file, &acc2).unwrap();
        let (out2, tail2) =
            parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, tail1.as_ref(), out1.records.as_deref());
        let t2 = tail2.as_ref().unwrap();
        assert_eq!(t2.head_len as usize, acc2.len());
        assert_eq!(out2.records.as_ref().map(Vec::len), Some(2));

        let acc3 = format!("{acc2}{codex_turn3}");
        fs::write(&codex_file, &acc3).unwrap();
        let (out3, tail3) =
            parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, tail2.as_ref(), out2.records.as_deref());
        let t3 = tail3.as_ref().unwrap();
        assert_eq!(t3.head_len as usize, acc3.len());
        assert_eq!(out3.records.as_ref().map(Vec::len), Some(3));

        let acc4 = format!("{acc3}{codex_turn4}");
        fs::write(&codex_file, &acc4).unwrap();
        let (out4, tail4) =
            parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, tail3.as_ref(), out3.records.as_deref());
        let (out_full, _) = parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, None, None);
        assert!(tail4.is_some());
        assert_eq!(out4.records, out_full.records);
        // Verify TailCheckpoint does NOT duplicate records JSON.
        let cp_json = serde_json::to_string(tail4.as_ref().unwrap()).unwrap();
        assert!(!cp_json.contains("inputUncached"), "codex tail checkpoint must not duplicate parsed records");

        // Truncate/overwrite file -> head hash/size mismatch triggers clean full re-parse.
        fs::write(&codex_file, codex_turn1).unwrap();
        let (out_truncated, _) =
            parse_file_with_tail("codex", &file_str, "salt-tail", &mut audit, tail4.as_ref(), out4.records.as_deref());
        assert_eq!(out_truncated.records, out1.records);

        // 2. Claude JSONL: 3 consecutive <4KB appends verify tail resume matches fresh full parse.
        let claude_file = dir.path().join("claude-tail.jsonl");
        let claude_turn1 = concat!(
            r#"{"timestamp":"2026-12-04T02:00:00.000Z","sessionId":"cs-1","type":"assistant","cwd":"E:\\work","requestId":"req-1","message":{"id":"msg-1","model":"claude-sonnet-4-5","usage":{"input_tokens":50,"output_tokens":25,"cache_read_input_tokens":10,"cache_creation_input_tokens":5}}}"#, "\n"
        );
        let claude_turn2 = concat!(
            r#"{"timestamp":"2026-12-04T02:02:00.000Z","sessionId":"cs-1","type":"assistant","cwd":"E:\\work","requestId":"req-2","message":{"id":"msg-2","model":"claude-sonnet-4-5","usage":{"input_tokens":80,"output_tokens":45,"cache_read_input_tokens":30,"cache_creation_input_tokens":0}}}"#, "\n"
        );
        let claude_turn3 = concat!(
            r#"{"timestamp":"2026-12-04T02:04:00.000Z","sessionId":"cs-1","type":"assistant","cwd":"E:\\work","requestId":"req-3","message":{"id":"msg-3","model":"claude-sonnet-4-5","usage":{"input_tokens":60,"output_tokens":35,"cache_read_input_tokens":20,"cache_creation_input_tokens":0}}}"#, "\n"
        );
        fs::write(&claude_file, claude_turn1).unwrap();
        let claude_str = claude_file.to_string_lossy().to_string();
        let (c_out1, c_tail1) =
            parse_file_with_tail("claude", &claude_str, "salt-tail", &mut audit, None, None);
        assert!(c_tail1.is_some(), "claude parser must emit a tail checkpoint");
        assert_eq!(c_out1.records.as_ref().map(Vec::len), Some(1));

        fs::write(&claude_file, format!("{claude_turn1}{claude_turn2}")).unwrap();
        let (c_out2, c_tail2) =
            parse_file_with_tail("claude", &claude_str, "salt-tail", &mut audit, c_tail1.as_ref(), c_out1.records.as_deref());
        fs::write(&claude_file, format!("{claude_turn1}{claude_turn2}{claude_turn3}")).unwrap();
        let (c_resumed, c_tail3) =
            parse_file_with_tail("claude", &claude_str, "salt-tail", &mut audit, c_tail2.as_ref(), c_out2.records.as_deref());
        let (c_full, _) = parse_file_with_tail("claude", &claude_str, "salt-tail", &mut audit, None, None);
        assert_eq!(c_resumed.records, c_full.records);
        let c_cp_json = serde_json::to_string(c_tail3.as_ref().unwrap()).unwrap();
        assert!(!c_cp_json.contains("inputUncached"), "claude tail checkpoint must not duplicate parsed records");
    }

    #[test]
    fn antigravity_tail_resume_matches_full_parse_and_desensitizes_checkpoint() {
        let dir = tempdir().unwrap();
        let conv_dir = dir.path().join("11111111-2222-3333-4444-555555555555").join(".system_generated").join("logs");
        fs::create_dir_all(&conv_dir).unwrap();
        let ag_file = conv_dir.join("transcript.jsonl");
        let secret_prompt = "TOP_SECRET_USER_PROMPT_SHOULD_NEVER_PERSIST";
        let secret_thought = "TOP_SECRET_CHAIN_OF_THOUGHT_TEXT";
        let secret_arg = "TOP_SECRET_TOOL_ARG_VALUE";
        let line1 = format!(
            r#"{{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini-3-pro","created_at":"2026-12-04T01:00:00Z","input_tokens":100,"output_tokens":40,"cache_read_tokens":20,"content":"{secret_prompt}","thinking":"{secret_thought}","tool_calls":[{{"name":"read_file","args":{{"Path":"{secret_arg}"}}}}]}}"#
        );
        let line2 = r#"{"step_index":2,"type":"PLANNER_RESPONSE","model":"gemini-3-pro","created_at":"2026-12-04T01:01:00Z","input_tokens":150,"output_tokens":60,"cache_read_tokens":30,"content":"SECOND_SECRET_RESPONSE_BODY"}"#;
        let line3 = r#"{"step_index":3,"type":"PLANNER_RESPONSE","model":"gemini-3-pro","created_at":"2026-12-04T01:02:00Z","input_tokens":200,"output_tokens":80,"cache_read_tokens":40,"content":"THIRD_SECRET_RESPONSE_BODY"}"#;
        fs::write(&ag_file, format!("{line1}\n")).unwrap();
        let ag_str = ag_file.to_string_lossy().to_string();
        let mut audit = Audit::new();
        let (out1, tail1) = parse_file_with_tail("antigravity", &ag_str, "salt-ag", &mut audit, None, None);
        assert!(tail1.is_some());
        assert_eq!(out1.records.as_ref().map(Vec::len), Some(1));

        fs::write(&ag_file, format!("{line1}\n{line2}\n")).unwrap();
        let (_out2, tail2) = parse_file_with_tail("antigravity", &ag_str, "salt-ag", &mut audit, tail1.as_ref(), None);
        fs::write(&ag_file, format!("{line1}\n{line2}\n{line3}\n")).unwrap();
        let (out3, tail3) = parse_file_with_tail("antigravity", &ag_str, "salt-ag", &mut audit, tail2.as_ref(), None);
        let (out_full, _) = parse_file_with_tail("antigravity", &ag_str, "salt-ag", &mut audit, None, None);
        assert_eq!(out3.records, out_full.records);

        let serialized = serde_json::to_string(tail3.as_ref().unwrap()).unwrap();
        assert!(!serialized.contains(secret_prompt));
        assert!(!serialized.contains(secret_thought));
        assert!(!serialized.contains(secret_arg));
        assert!(!serialized.contains("SECOND_SECRET_RESPONSE_BODY"));
        assert!(!serialized.contains("THIRD_SECRET_RESPONSE_BODY"));
    }

    #[test]
    fn scan_cache_salt_mismatch_purges_stale_rows_and_uncommitted_save_clears_seq() {
        let dir = tempdir().unwrap();
        let codex_dir = dir.path().join("codex-sessions");
        fs::create_dir_all(&codex_dir).unwrap();
        let file1 = codex_dir.join("rollout-2026-12-04T00-00-00-a.jsonl");
        let file2 = codex_dir.join("rollout-2026-12-04T00-00-01-b.jsonl");
        let body_a = concat!(
            r#"{"timestamp":"2026-12-04T03:00:00.000Z","type":"session_meta","payload":{"id":"inc-a","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":120}}}}"#, "\n"
        );
        let body_b = concat!(
            r#"{"timestamp":"2026-12-04T03:10:00.000Z","type":"session_meta","payload":{"id":"inc-b","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":0,"total_tokens":250}}}}"#, "\n"
        );
        fs::write(&file1, body_a).unwrap();

        let roots = json!({ "codex": [codex_dir.to_string_lossy().to_string()] });
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let mut audit = Audit::new();

        // 1. Commit file1 at sequence 10.
        let mut cache = ScanCache::load_from_dir(&cache_dir, "salt-one");
        let _ = scan_sources_incremental(&roots, "salt-one", &mut audit, Some(&mut cache), None, None);
        cache.commit_and_save(&cache_dir, 10);

        // 2. Add file2 and save WITHOUT committing (simulates crash/failure before Store commit).
        fs::write(&file2, body_b).unwrap();
        let mut cache_crash = ScanCache::load_from_dir(&cache_dir, "salt-one");
        assert_eq!(cache_crash.committed_sequence(), Some(10));
        let _ = scan_sources_incremental(&roots, "salt-one", &mut audit, Some(&mut cache_crash), None, Some(10));
        assert_eq!(cache_crash.committed_sequence(), None, "dirty upsert must clear committed_sequence");
        cache_crash.save_to_dir(&cache_dir);

        // 3. Reload after crash: committed_sequence MUST be None so full fold runs and never drops file2!
        let mut cache_restart = ScanCache::load_from_dir(&cache_dir, "salt-one");
        assert_eq!(cache_restart.committed_sequence(), None);
        let (scan_recovered, delta_recovered) = scan_sources_incremental(
            &roots,
            "salt-one",
            &mut audit,
            Some(&mut cache_restart),
            None,
            Some(10),
        );
        assert!(delta_recovered.agent_overrides.is_empty(), "must fall back to full fold when uncommitted");
        assert_eq!(scan_recovered["codex"].records.len(), 2, "must emit BOTH file1 and uncommitted file2");

        // 4. Salt change must set reset_db and purge old salt's rows on save.
        let mut cache_new_salt = ScanCache::load_from_dir(&cache_dir, "salt-two");
        assert!(cache_new_salt.files.is_empty());
        assert!(cache_new_salt.reset_db);
        cache_new_salt.save_to_dir(&cache_dir);
        let cache_verify_empty = ScanCache::load_from_dir(&cache_dir, "salt-two");
        assert!(cache_verify_empty.files.is_empty(), "stale rows from salt-one must be purged");
    }

    #[test]
    fn codex_delta_fast_path_works_with_clean_state_sqlite() {
        let dir = tempdir().unwrap();
        let codex_home = dir.path().join(".codex");
        let sessions_dir = codex_home.join("sessions");
        fs::create_dir_all(&sessions_dir).unwrap();

        // Create a Codex state_5.sqlite containing one thread with detailed JSONL (sess-live)
        // and one archive-only thread (sess-archive-only).
        let state_db = codex_home.join("state_5.sqlite");
        {
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, model TEXT, cwd TEXT, created_at_ms INTEGER);
                 INSERT INTO threads VALUES ('sess-live', 120, 'gpt-5.4', 'E:\\work', 1733281200000);
                 INSERT INTO threads VALUES ('sess-archive-only', 500, 'gpt-5.4', 'E:\\work', 1733280000000);",
            )
            .unwrap();
        }
        let live_file = sessions_dir.join("rollout-2026-12-04T03-00-00-live.jsonl");
        let turn1 = concat!(
            r#"{"timestamp":"2026-12-04T03:00:00.000Z","type":"session_meta","payload":{"id":"sess-live","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":120}}}}"#, "\n"
        );
        let turn2 = concat!(
            r#"{"timestamp":"2026-12-04T03:05:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":50,"cached_input_tokens":0,"output_tokens":10,"reasoning_output_tokens":0,"total_tokens":60}}}}"#, "\n"
        );
        fs::write(&live_file, turn1).unwrap();

        let roots = json!({ "codex": [sessions_dir.to_string_lossy().to_string()] });
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let mut audit = Audit::new();
        let mut cache = ScanCache::load_from_dir(&cache_dir, "salt-codex-db");
        let (cold_scan, cold_delta) = scan_sources_incremental(&roots, "salt-codex-db", &mut audit, Some(&mut cache), None, None);
        assert!(cold_delta.agent_overrides.is_empty());
        // 1 detailed record (sess-live) + 1 aggregate record (sess-archive-only); sess-live aggregate is suppressed.
        assert_eq!(cold_scan["codex"].records.len(), 2);
        cache.commit_and_save(&cache_dir, 5);

        // Append turn 2 to sess-live.jsonl while state_5.sqlite is clean -> MUST hit delta fast path!
        fs::write(&live_file, format!("{turn1}{turn2}")).unwrap();
        let mut cache2 = ScanCache::load_from_dir(&cache_dir, "salt-codex-db");
        let (delta_scan, delta_info) = scan_sources_incremental(&roots, "salt-codex-db", &mut audit, Some(&mut cache2), None, Some(5));
        let ov = delta_info.agent_overrides.get("codex").expect("codex with clean state_*.sqlite must hit delta fast path");
        // Delta emits ONLY the dirty file's 2 records; observed_records totals 2 (live) + 1 (archive-only) = 3!
        assert_eq!(delta_scan["codex"].records.len(), 2);
        assert_eq!(ov.observed_records, 3);
    }

    #[test]
    fn incremental_scan_cache_db_and_delta_ingest_match_full_ingest() {
        let dir = tempdir().unwrap();
        let codex_dir = dir.path().join("codex-sessions");
        fs::create_dir_all(&codex_dir).unwrap();
        let file1 = codex_dir.join("rollout-2026-12-04T00-00-00-a.jsonl");
        let file2 = codex_dir.join("rollout-2026-12-04T00-00-01-b.jsonl");
        let body_a = concat!(
            r#"{"timestamp":"2026-12-04T03:00:00.000Z","type":"session_meta","payload":{"id":"inc-a","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":120}}}}"#, "\n"
        );
        let body_b = concat!(
            r#"{"timestamp":"2026-12-04T03:10:00.000Z","type":"session_meta","payload":{"id":"inc-b","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":0,"total_tokens":250}}}}"#, "\n"
        );
        fs::write(&file1, body_a).unwrap();

        let roots = json!({ "codex": [codex_dir.to_string_lossy().to_string()] });
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let mut audit = Audit::new();
        let mut cache = ScanCache::load_from_dir(&cache_dir, "salt-inc");
        let (scan1, delta1) = scan_sources_incremental(
            &roots,
            "salt-inc",
            &mut audit,
            Some(&mut cache),
            None,
            None,
        );
        assert_eq!(scan1["codex"].records.len(), 1);
        assert!(delta1.agent_overrides.is_empty(), "cold scan emits full records without delta override");
        cache.mark_committed(1);
        cache.save_to_dir(&cache_dir);

        // Reload cache from SQLite and add a second file -> incremental delta should ONLY emit file2's record
        // while summary override totals BOTH files!
        fs::write(&file2, body_b).unwrap();
        let mut cache2 = ScanCache::load_from_dir(&cache_dir, "salt-inc");
        let (scan2, delta2) = scan_sources_incremental(
            &roots,
            "salt-inc",
            &mut audit,
            Some(&mut cache2),
            None,
            Some(1),
        );
        assert_eq!(
            scan2["codex"].records.len(),
            1,
            "incremental scan emits only dirty file records"
        );
        assert_eq!(
            delta2.agent_overrides["codex"].observed_records,
            2,
            "summary override preserves total observed count across clean + dirty files"
        );
    }

    #[test]
    fn corrupt_or_unparseable_cache_row_clears_committed_seq_forces_full_fold_and_purges_on_save() {
        let dir = tempdir().unwrap();
        let codex_dir = dir.path().join("codex-sessions");
        fs::create_dir_all(&codex_dir).unwrap();
        let file1 = codex_dir.join("rollout-2026-12-04T00-00-00-a.jsonl");
        let file2 = codex_dir.join("rollout-2026-12-04T00-00-01-b.jsonl");
        let body_a = concat!(
            r#"{"timestamp":"2026-12-04T03:00:00.000Z","type":"session_meta","payload":{"id":"corrupt-a","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:00:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":20,"reasoning_output_tokens":0,"total_tokens":120}}}}"#, "\n"
        );
        let body_b = concat!(
            r#"{"timestamp":"2026-12-04T03:10:00.000Z","type":"session_meta","payload":{"id":"corrupt-b","cwd":"E:\\work"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:01.000Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#, "\n",
            r#"{"timestamp":"2026-12-04T03:10:02.000Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":200,"cached_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":0,"total_tokens":250}}}}"#, "\n"
        );
        fs::write(&file1, body_a).unwrap();
        fs::write(&file2, body_b).unwrap();

        let roots = json!({ "codex": [codex_dir.to_string_lossy().to_string()] });
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let mut audit = Audit::new();
        let mut cache = ScanCache::load_from_dir(&cache_dir, "salt-corrupt");
        let (scan1, _) = scan_sources_incremental(&roots, "salt-corrupt", &mut audit, Some(&mut cache), None, None);
        assert_eq!(scan1["codex"].records.len(), 2);
        cache.commit_and_save(&cache_dir, 10);
        drop(cache);

        // Corrupt file2's cached row (both payload and light_payload bad zstd) AND inject a bad-JSON row, then delete file2 on disk.
        let db_path = cache_dir.join(crate::scan_cache_db::SCAN_CACHE_DB_FILE);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            let key2 = format!("codex\0{}", file2.to_string_lossy());
            conn.execute(
                "UPDATE file_cache SET payload = ?1, light_payload = ?1 WHERE cache_key = ?2",
                rusqlite::params![b"corrupt-zstd-bytes".as_slice(), key2],
            )
            .unwrap();
            let bad_json = zstd::bulk::compress(b"{invalid-cached-file", 1).unwrap();
            conn.execute(
                "INSERT INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, ?3)",
                rusqlite::params!["codex\0ghost.jsonl", "1:1", bad_json.as_slice()],
            )
            .unwrap();
        }
        fs::remove_file(&file2).unwrap();

        // Reload MUST drop committed_sequence and force reset_db = true so delta fast path is NOT taken.
        let mut reloaded = ScanCache::load_from_dir(&cache_dir, "salt-corrupt");
        assert_eq!(reloaded.committed_sequence, None);
        assert!(reloaded.reset_db);
        let (scan2, delta2) = scan_sources_incremental(&roots, "salt-corrupt", &mut audit, Some(&mut reloaded), None, Some(10));
        assert!(
            delta2.agent_overrides.is_empty(),
            "incomplete cache load must fall back to full-agent fold rather than delta fast path"
        );
        assert_eq!(scan2["codex"].records.len(), 1);
        reloaded.commit_and_save(&cache_dir, 11);
        drop(reloaded);

        // Next reload must be completely clean (corrupt rows purged by reset_db).
        let clean = ScanCache::load_from_dir(&cache_dir, "salt-corrupt");
        assert_eq!(clean.committed_sequence, Some(11));
        assert!(!clean.reset_db);
        assert_eq!(clean.files.len(), 1);

        // Inject a SQLite column type mismatch mid-scan: load_from_dir must discard partial rows and self-heal DB.
        drop(clean);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "INSERT INTO file_cache(cache_key, stamp, payload) VALUES(?1, ?2, 999)",
                rusqlite::params!["codex\0type-err.jsonl", "1:9"],
            )
            .unwrap();
        }
        let healed = ScanCache::load_from_dir(&cache_dir, "salt-corrupt");
        assert!(healed.files.is_empty(), "mid-scan SQLite error must clear partially loaded files");
        assert_eq!(healed.committed_sequence, None);
        assert!(healed.reset_db);
    }

    #[test]
    fn load_from_file_rejects_oversized_legacy_zst_bomb() {
        let dir = tempdir().unwrap();
        let legacy = dir.path().join("scan-cache-v1.zst");
        // Write >256 MiB of compressed JSON whitespace inside the JSON object (compresses tightly).
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
        std::io::Write::write_all(&mut encoder, b"{\"version\":11,\"salt\":\"s\",\"files\":{").unwrap();
        let spaces = vec![b' '; 1024 * 1024];
        for _ in 0..260 {
            std::io::Write::write_all(&mut encoder, &spaces).unwrap();
        }
        std::io::Write::write_all(&mut encoder, b"}}").unwrap();
        let bomb = encoder.finish().unwrap();
        fs::write(&legacy, bomb).unwrap();

        let loaded = ScanCache::load_from_file(&legacy, "s");
        assert!(loaded.files.is_empty(), "oversized legacy scan-cache-v1.zst must be rejected cleanly");
    }

    #[test]
    fn unpersisted_oversized_row_blocks_committed_seq_across_ticks_until_cleared() {
        let dir = tempdir().unwrap();
        let cache_dir = dir.path().join("cache");
        fs::create_dir_all(&cache_dir).unwrap();

        let make_entry = |stamp: &str, padding_len: usize| -> CachedFile {
            let mut outcome = Outcome::default();
            if padding_len > 0 {
                outcome.errors.push("x".repeat(padding_len));
            }
            CachedFile::from_outcome(stamp.to_owned(), outcome, None)
        };

        let mut cache = ScanCache::load_from_dir(&cache_dir, "salt-unpersisted");
        cache.max_row_bytes_override = Some(512);
        cache.mark_upsert("codex\0small.jsonl".to_owned(), make_entry("1:1", 0));
        cache.mark_upsert("codex\0huge.jsonl".to_owned(), make_entry("1:2", 1024));

        // Tick 1: huge row skipped -> committed_sequence MUST be None in RAM and SQLite.
        cache.commit_and_save(&cache_dir, 10);
        assert_eq!(cache.committed_sequence(), None);
        assert!(cache.unpersisted_keys.contains("codex\0huge.jsonl"));
        assert_eq!(
            ScanCache::load_from_dir(&cache_dir, "salt-unpersisted").committed_sequence(),
            None
        );

        // Tick 2: unchanged refresh tick calling commit_and_save / mark_committed MUST NOT re-persist seq.
        cache.commit_and_save(&cache_dir, 10);
        assert_eq!(cache.committed_sequence(), None);
        cache.mark_committed(10);
        assert_eq!(cache.committed_sequence(), None);
        assert_eq!(
            ScanCache::load_from_dir(&cache_dir, "salt-unpersisted").committed_sequence(),
            None
        );

        // Tick 3: unrelated incremental file upsert MUST keep committed_sequence = None while huge row is unpersisted.
        cache.mark_upsert("codex\0other.jsonl".to_owned(), make_entry("1:3", 0));
        cache.commit_and_save(&cache_dir, 11);
        assert_eq!(cache.committed_sequence(), None);
        let reloaded3 = ScanCache::load_from_dir(&cache_dir, "salt-unpersisted");
        assert_eq!(reloaded3.committed_sequence(), None);
        assert!(reloaded3.files.contains_key("codex\0small.jsonl"));
        assert!(reloaded3.files.contains_key("codex\0other.jsonl"));
        assert!(!reloaded3.files.contains_key("codex\0huge.jsonl"));
        drop(reloaded3);

        // Tick 4: once the oversized row shrinks below the limit and persists cleanly, committed_sequence recovers.
        cache.mark_upsert("codex\0huge.jsonl".to_owned(), make_entry("1:4", 0));
        cache.commit_and_save(&cache_dir, 12);
        assert_eq!(cache.committed_sequence(), Some(12));
        assert!(cache.unpersisted_keys.is_empty());
        let reloaded4 = ScanCache::load_from_dir(&cache_dir, "salt-unpersisted");
        assert_eq!(reloaded4.committed_sequence(), Some(12));
        assert_eq!(reloaded4.files.len(), 3);
        drop(reloaded4);

        // Tick 5: also verify recovery via removal of an unpersisted row.
        cache.mark_upsert("codex\0huge2.jsonl".to_owned(), make_entry("1:5", 1024));
        cache.commit_and_save(&cache_dir, 13);
        assert_eq!(cache.committed_sequence(), None);
        assert!(cache.mark_remove("codex\0huge2.jsonl"));
        cache.commit_and_save(&cache_dir, 14);
        assert_eq!(cache.committed_sequence(), Some(14));
        assert!(cache.unpersisted_keys.is_empty());
        let reloaded5 = ScanCache::load_from_dir(&cache_dir, "salt-unpersisted");
        assert_eq!(reloaded5.committed_sequence(), Some(14));
        assert_eq!(reloaded5.files.len(), 3);
    }

    #[test]
    fn antigravity_descend_filter_supports_parent_root_and_prunes_noise() {
        assert!(antigravity_descend_filter("X:/home/.gemini/antigravity", "brain"));
        assert!(!antigravity_descend_filter("X:/home/.gemini/antigravity", "browser_recordings"));
        assert!(antigravity_descend_filter("X:/home/.gemini/antigravity/brain", "conv-123"));
        assert!(!antigravity_descend_filter("X:/home/.gemini/antigravity/brain", ".hidden"));
        assert!(antigravity_descend_filter("X:/home/.gemini/antigravity/brain/conv-123", ".system_generated"));
        assert!(!antigravity_descend_filter("X:/home/.gemini/antigravity/brain/conv-123", "browser_evidence"));
        assert!(antigravity_descend_filter("X:/home/.gemini/antigravity/brain/conv-123/.system_generated", "logs"));
        assert!(!antigravity_descend_filter("X:/home/.gemini/antigravity/brain/conv-123/.system_generated/logs", "sub"));
    }
}
