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
    let mut parsed = Parsed::new();
    let mut seen = Map::new();
    let mut current: Option<String> = None;
    let mut claude_anchors: HashMap<String, i64> = HashMap::new();
    let mut claude_msg_anchors: HashMap<(String, String), i64> = HashMap::new();
    for obj in objects {
        if !obj.is_object() {
            continue;
        }
        if agent == "claude" {
            let message = obj.get("message");
            let row_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let row_ts_ms = parse_ts_ms(obj.get("timestamp"));
            if let Some(Value::String(id)) = obj.get("sessionId") {
                current = Some(id.clone());
                note(agent, Some(&json!(id)), obj.get("cwd"), salt, None, &mut seen);
            }
            let sid = obj.get("sessionId").and_then(|v| v.as_str()).or(current.as_deref()).unwrap_or(fallback_session).to_string();
            if row_type == "custom-title" {
                let target = match obj.get("sessionId") {
                    Some(Value::String(id)) => json!(id),
                    _ => json!(current.clone().unwrap_or_else(|| fallback_session.to_string())),
                };
                note(agent, Some(&target), None, salt, obj.get("customTitle"), &mut seen);
                continue;
            }
            if row_type == "summary" {
                if let Some(summary) = obj.get("summary").filter(|v| v.is_string()) {
                    let target = match obj.get("sessionId") {
                        Some(Value::String(id)) => json!(id),
                        _ => json!(current.clone().unwrap_or_else(|| fallback_session.to_string())),
                    };
                    let has_title = observe(agent, Some(&target), None, salt, None)
                        .and_then(|entry| entry.get("key").and_then(|v| v.as_str()).map(str::to_owned))
                        .and_then(|key| seen.get(&key))
                        .and_then(|entry| entry.get("title"))
                        .and_then(|v| v.as_str())
                        .is_some_and(|t| !t.is_empty());
                    if !has_title {
                        note(agent, Some(&target), None, salt, Some(summary), &mut seen);
                    }
                }
                continue;
            }
            if row_type != "assistant" {
                if let Some(ts) = row_ts_ms {
                    claude_anchors.insert(sid, ts);
                }
                continue;
            }
            let raw_usage = match message.and_then(|m| m.get("usage")) {
                Some(usage) if truthy(Some(usage)) => usage,
                _ => continue,
            };
            if message.is_none_or(claude_synthetic) {
                continue;
            }
            let usage = claude_usage(raw_usage);
            let msg_id = message
                .and_then(|m| m.get("id"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let start = if let Some(mid) = msg_id {
                let key = (sid.clone(), mid.to_string());
                if let Some(&anchored) = claude_msg_anchors.get(&key) {
                    Some(anchored)
                } else if let Some(s) = claude_anchors.remove(&sid) {
                    claude_msg_anchors.insert(key, s);
                    Some(s)
                } else {
                    None
                }
            } else {
                claude_anchors.remove(&sid)
            };
            let duration_ms = row_ts_ms.and_then(|ts| start.map(|s| ts - s));
            let record = normalize(
                agent,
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
                parsed.records.push(record);
            }
        } else if agent == "workbuddy" {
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
    let mut seen = Vec::new();
    for file in continue_indexes(selected_roots) {
        let rows: Value = match read_bytes(&file, audit).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
            Some(rows) => rows,
            None => continue,
        };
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
                    seen.push(meta);
                }
            }
        }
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

fn cursor_composer_metadata(selected_roots: &Value, audit: &mut Audit) -> HashMap<String, (Option<String>, Option<String>, Option<String>)> {
    let mut by_id = HashMap::new();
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
    let Ok(stat) = std::fs::symlink_metadata(&db_path) else {
        return by_id;
    };
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return by_id;
    }
    let _ = read_database(&db_path, audit, &mut |db| {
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
            let title = parsed
                .as_ref()
                .and_then(|p| sessions::title(p.get("name")));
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
            by_id.insert(cid.to_owned(), (title, at, cwd));
        }
        Ok(())
    });
    // Also map composerId -> workspace folder via Cursor workspaceStorage/*/workspace.json + state.vscdb
    // (Cursor stores per-workspace composer lists under ItemTable key 'composer.composerData').
    let ws_root = path::join(&[&app_data, "Cursor", "User", "workspaceStorage"]);
    if let Ok(entries) = std::fs::read_dir(&ws_root) {
        for entry in entries.flatten().take(512) {
            let ws_dir = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&ws_dir) else { continue };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let ws_json_path = ws_dir.join("workspace.json");
            let Ok(ws_text) = std::fs::read_to_string(&ws_json_path) else { continue };
            let Ok(ws_val) = serde_json::from_str::<Value>(&ws_text) else { continue };
            let Some(uri) = ws_val.get("folder").and_then(|v| v.as_str()).filter(|s| s.starts_with("file:")) else {
                continue;
            };
            let Ok(local_path) = antigravity::file_url_to_path(uri) else { continue };
            let Some(ws_cwd) = sessions::directory(Some(&json!(local_path))) else { continue };
            let ws_db = ws_dir.join("state.vscdb");
            let Ok(db_meta) = std::fs::symlink_metadata(&ws_db) else { continue };
            if !db_meta.is_file() || db_meta.file_type().is_symlink() || db_meta.len() > 64 * 1024 * 1024 {
                continue;
            }
            let ws_db_str = ws_db.to_string_lossy().to_string();
            let _ = read_database(&ws_db_str, audit, &mut |db| {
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
                        let entry = by_id.entry(cid.to_owned()).or_insert((None, None, None));
                        if entry.0.is_none() && title.is_some() {
                            entry.0 = title;
                        }
                        if entry.1.is_none() && at.is_some() {
                            entry.1 = at;
                        }
                        if entry.2.is_none() {
                            entry.2 = Some(ws_cwd.clone());
                        }
                    }
                }
                Ok(())
            });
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
    let mut errors: Vec<String> = Vec::new();
    if let Some(Value::Array(roots)) = selected_roots.get(agent) {
        for root in roots.iter().filter_map(|v| v.as_str()) {
            if std::fs::metadata(root).is_ok() {
                detected = true;
            }
            match policy::files_under(agent, root, audit, None) {
                Ok(listed) => {
                    for file in listed.files {
                        if !files.contains(&file) {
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
    if agent == "cursor" {
        if let Ok(sync_csv) = std::env::var("QUOTADOCK_CURSOR_SYNC_CSV") {
            let trimmed = sync_csv.trim();
            if !trimmed.is_empty() {
                if let Ok(meta) = std::fs::symlink_metadata(trimmed) {
                    if meta.is_file() && !meta.file_type().is_symlink() && !files.contains(&trimmed.to_owned()) {
                        detected = true;
                        files.push(trimmed.to_owned());
                    }
                }
            }
        }
    }
    ListedFiles { detected, files, errors }
}

pub struct SurveyEntry {
    pub agent: String,
    pub detected: bool,
    pub errors: Vec<String>,
    pub all: Vec<String>,
    pub files: Vec<String>,
    pub stamps: HashMap<String, Option<String>>,
    pub index: Vec<Option<String>>,
}

pub fn survey(selected_roots: &Value, audit: &mut Audit) -> Vec<SurveyEntry> {
    let mut agents = Vec::new();
    for agent in sources() {
        let listed = list_files(&agent, selected_roots, audit);
        let mut stamps = HashMap::new();
        for file in &listed.files {
            stamps.insert(file.clone(), file_stamp(file, &agent).ok());
        }
        agents.push(SurveyEntry {
            files: canonical(&agent, &listed.files),
            all: listed.files,
            detected: listed.detected,
            errors: listed.errors,
            index: index_stamps(&agent, selected_roots),
            stamps,
            agent,
        });
    }
    agents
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
    haystack.len() >= needle.len() && haystack.windows(needle.len()).any(|w| w == needle)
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

fn parse_codex_file(file: &str, salt: &str, audit: &mut Audit, outcome: &mut Outcome) -> Result<Parsed, String> {
    use std::io::{BufRead, BufReader, Read};
    const MAX_RAW_CODEX: u64 = 1024 * 1024 * 1024;
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let compressed = file.ends_with(".zst") || file.ends_with(".zstd");
    let mut reader: Box<dyn BufRead> = if compressed {
        let mut decoder = zstd::stream::read::Decoder::new(handle)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        decoder
            .window_log_max(29)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        Box::new(BufReader::with_capacity(256 * 1024, decoder.take(MAX_RAW_CODEX + 1)))
    } else {
        Box::new(BufReader::with_capacity(256 * 1024, handle))
    };
    let mut parser = CodexParser::new(salt, &path::basename(file));
    let mut line_buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut total_read: u64 = 0;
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
        let start = line_buf.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(line_buf.len());
        let end = line_buf[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &line_buf[start..end];
        if trimmed.is_empty() {
            continue;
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
        } else if serde_json::from_slice::<serde::de::IgnoredAny>(trimmed).is_err() {
            outcome.partial = true;
            outcome.skipped += 1;
        }
    }
    let after = check_handle.metadata().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if stat.len() != after.len() || mtime_ms(&stat) != mtime_ms(&after) {
        return Err("SOURCE_BUSY".to_string());
    }
    Ok(parser.finish())
}

fn parse_antigravity_file(file: &str, salt: &str, audit: &mut Audit, outcome: &mut Outcome) -> Result<Parsed, String> {
    use std::io::{BufRead, BufReader};
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let mut reader = BufReader::with_capacity(256 * 1024, handle);
    let mut line_buf: Vec<u8> = Vec::with_capacity(32 * 1024);
    let mut objects: Vec<Value> = Vec::new();
    loop {
        line_buf.clear();
        let read_len = reader.read_until(b'\n', &mut line_buf).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
        if read_len == 0 {
            break;
        }
        let start = line_buf.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(line_buf.len());
        let end = line_buf[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &line_buf[start..end];
        if trimmed.is_empty() {
            continue;
        }
        if contains_bytes(trimmed, b"PLANNER_RESPONSE")
            || (contains_bytes(trimmed, b"SYSTEM_MESSAGE") && contains_bytes(trimmed, b"sender="))
            || (contains_bytes(trimmed, b"GENERIC") && (contains_bytes(trimmed, b"conversationId") || contains_bytes(trimmed, b"conversation_id")))
        {
            match serde_json::from_slice::<Value>(trimmed) {
                Ok(obj) => objects.push(obj),
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else if contains_bytes(trimmed, b"\"USER_INPUT\"") {
            objects.push(json!({"type": "USER_INPUT"}));
        } else if !(trimmed.first() == Some(&b'{') && trimmed.last() == Some(&b'}')) {
            if serde_json::from_slice::<serde::de::IgnoredAny>(trimmed).is_err() {
                outcome.partial = true;
                outcome.skipped += 1;
            }
        }
    }
    let after = check_handle.metadata().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if stat.len() != after.len() || mtime_ms(&stat) != mtime_ms(&after) {
        return Err("SOURCE_BUSY".to_string());
    }
    Ok(antigravity::parse(&objects, file, salt, audit))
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

fn parse_claude_file(file: &str, salt: &str, audit: &mut Audit, outcome: &mut Outcome) -> Result<Parsed, String> {
    use std::io::{BufRead, BufReader, Read};
    const MAX_RAW_CLAUDE: u64 = 1024 * 1024 * 1024;
    let stat = std::fs::symlink_metadata(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() || stat.len() > 512 * 1024 * 1024 {
        return Err("SOURCE_SIZE_OR_LINK".to_string());
    }
    let handle = std::fs::File::open(file).map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    let check_handle = handle.try_clone().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    audit.reads += 1;
    let compressed = file.ends_with(".zst") || file.ends_with(".zstd");
    let mut reader: Box<dyn BufRead> = if compressed {
        let mut decoder = zstd::stream::read::Decoder::new(handle)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        decoder
            .window_log_max(29)
            .map_err(|_| "SOURCE_COMPRESSION_INVALID".to_string())?;
        Box::new(BufReader::with_capacity(256 * 1024, decoder.take(MAX_RAW_CLAUDE + 1)))
    } else {
        Box::new(BufReader::with_capacity(256 * 1024, handle))
    };
    let mut line_buf: Vec<u8> = Vec::with_capacity(32 * 1024);
    let mut objects: Vec<Value> = Vec::new();
    let mut total_read: u64 = 0;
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
        let start = line_buf.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(line_buf.len());
        let end = line_buf[start..].iter().rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).map(|i| start + i + 1).unwrap_or(start);
        let trimmed = &line_buf[start..end];
        if trimmed.is_empty() {
            continue;
        }
        if contains_bytes(trimmed, b"\"usage\"") || contains_bytes(trimmed, b"custom-title") || contains_bytes(trimmed, b"\"summary\"") {
            match serde_json::from_slice::<Value>(trimmed) {
                Ok(obj) => objects.push(obj),
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        } else {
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
                    objects.push(Value::Object(slim));
                }
                Err(_) => {
                    outcome.partial = true;
                    outcome.skipped += 1;
                }
            }
        }
    }
    let after = check_handle.metadata().map_err(|_| "SOURCE_SIZE_OR_LINK".to_string())?;
    if stat.len() != after.len() || mtime_ms(&stat) != mtime_ms(&after) {
        return Err("SOURCE_BUSY".to_string());
    }
    Ok(parse_objects("claude", &objects, salt, &path::basename(file)))
}

pub fn parse_file(agent: &str, file: &str, salt: &str, audit: &mut Audit) -> Outcome {
    let mut outcome = Outcome::default();
    let result = (|| -> Result<Parsed, String> {
        if file.ends_with(".db") || file.ends_with(".sqlite") {
            return parse_database(agent, file, salt, audit);
        }
        if agent == "codex" {
            return parse_codex_file(file, salt, audit, &mut outcome);
        }
        if agent == "antigravity" {
            return parse_antigravity_file(file, salt, audit, &mut outcome);
        }
        if agent == "claude" && !file.ends_with(".json") {
            return parse_claude_file(file, salt, audit, &mut outcome);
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
        }
    }
    outcome
}

const SCAN_CACHE_VERSION: u32 = 9;
const SOURCE_SCAN_TIMEOUT_MS: i64 = 180_000;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedFile {
    pub stamp: String,
    pub outcome: Outcome,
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
        }
    }

    pub fn load_from_file(file_path: &std::path::Path, salt: &str) -> Self {
        let mut cache = Self::new(salt, false);
        let Ok(file) = std::fs::File::open(file_path) else {
            return cache;
        };
        let Ok(mut decoder) = zstd::stream::read::Decoder::new(file) else {
            return cache;
        };
        let _ = decoder.window_log_max(27);
        let Ok(disk) = serde_json::from_reader::<_, DiskScanCache>(std::io::BufReader::with_capacity(256 * 1024, decoder)) else {
            return cache;
        };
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
                return hit.outcome.clone();
            }
        }
    }
    let outcome = parse_file(agent, file, salt, audit);
    match (&outcome.failure, &stamp) {
        (Some(_), _) | (_, None) => {
            if cache.files.remove(&key).is_some() {
                cache.dirty = true;
            }
            if let Some(fingerprints) = cache.fingerprints.as_mut() {
                fingerprints.remove(&key);
            }
        }
        (None, Some(stamp)) => {
            cache.files.insert(key.clone(), CachedFile { stamp: stamp.clone(), outcome: outcome.clone() });
            cache.dirty = true;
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
            let outcome = parse_file(&entry.agent, file, salt, audit);
            if outcome.failure.is_some() || stamp.is_none() {
                cache.files.remove(&key);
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
                None => match cache.files.get(&key) {
                    Some(hit) => outcome_signature(&hit.outcome) != serialized,
                    None => true,
                },
            };
            if changed {
                report.changed = true;
            }
            cache.files.insert(key.clone(), CachedFile { stamp: stamp.clone(), outcome });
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
            cache.files.remove(&key);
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let ScanOptions { mut cache, prepared } = options;
    if let Some(cache) = cache.as_mut() {
        if cache.salt != salt {
            cache.files.clear();
            if let Some(fingerprints) = cache.fingerprints.as_mut() {
                fingerprints.clear();
            }
            cache.fingerprint_order.clear();
            cache.salt = salt.to_string();
            cache.dirty = true;
        }
        cache.seen = HashSet::new();
    }
    let mut result = Scan::new();
    let mut physical: HashSet<String> = HashSet::new();
    // shared key -> (owner agent, owner id, owner record)
    let mut shared: HashMap<String, (String, String, Value)> = HashMap::new();
    let owned;
    let walk = match prepared {
        Some(walk) => walk,
        None => {
            owned = survey(selected_roots, audit);
            &owned
        }
    };
    let mut any_timeout = false;
    for entry in walk {
        let agent = entry.agent.clone();
        let mut records: HashMap<String, Value> = HashMap::new();
        let mut record_order: Vec<String> = Vec::new();
        let mut detailed_sessions: HashSet<String> = HashSet::new();
        let mut seen_sessions = Map::new();
        let mut file_count = 0usize;
        let mut skipped = 0usize;
        let mut partial = false;
        let started = now_ms();
        let detected = entry.detected;
        let mut errors: Vec<String> = entry.errors.clone();
        let add_error = |errors: &mut Vec<String>, code: &str| {
            if !errors.iter().any(|e| e == code) {
                errors.push(code.to_string());
            }
        };
        let mut all_files = entry.files.clone();
        if agent == "cursor"
            && all_files.iter().any(|f| re_csv_ext().is_match(f))
            && all_files.iter().any(|f| re_ndjson_or_db_ext().is_match(f))
        {
            add_error(&mut errors, "CURSOR_SOURCE_MODE_CONFLICT");
            all_files.clear();
        }
        if agent == "copilot"
            && all_files.iter().any(|f| path::basename(f) == "events.jsonl" && path::basename(&path::dirname(&path::dirname(f))) == "session-state")
            && all_files.iter().any(|f| f.split(['/', '\\']).any(|p| p == "otel"))
        {
            add_error(&mut errors, "COPILOT_SOURCE_MODE_CONFLICT");
            all_files.clear();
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

        // Separate eligible files into cache hits and uncached misses so uncached files
        // can be parsed in parallel across up to 4 worker threads while preserving exact
        // deterministic fold order.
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

        let mut outcomes: Vec<Option<Outcome>> = vec![None; eligible_files.len()];
        let mut misses: Vec<usize> = Vec::new();
        for (idx, (file, stamp)) in eligible_files.iter().enumerate() {
            let key = format!("{agent}\0{file}");
            if let Some(cache_ref) = cache.as_deref_mut() {
                cache_ref.seen.insert(key.clone());
                if let (Some(hit), Some(st)) = (cache_ref.files.get(&key), stamp.as_deref()) {
                    if hit.stamp == st {
                        outcomes[idx] = Some(hit.outcome.clone());
                        continue;
                    }
                }
            }
            misses.push(idx);
        }

        let mut agent_timed_out = false;
        if misses.len() >= 2 {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(1, 4)
                .min(misses.len());
            let cursor = AtomicUsize::new(0);
            let timed_out = AtomicBool::new(false);
            let miss_slots: Vec<std::sync::Mutex<Option<(u64, Outcome)>>> =
                (0..misses.len()).map(|_| std::sync::Mutex::new(None)).collect();
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    let cursor = &cursor;
                    let timed_out = &timed_out;
                    let miss_slots = &miss_slots;
                    let misses = &misses;
                    let eligible_files = &eligible_files;
                    let agent = &agent;
                    scope.spawn(move || {
                        loop {
                            if timed_out.load(Ordering::Relaxed) || now_ms() - started > SOURCE_SCAN_TIMEOUT_MS {
                                timed_out.store(true, Ordering::Relaxed);
                                break;
                            }
                            let pos = cursor.fetch_add(1, Ordering::Relaxed);
                            if pos >= misses.len() {
                                break;
                            }
                            let file_idx = misses[pos];
                            let (ref file, _) = eligible_files[file_idx];
                            let mut local_audit = Audit::new();
                            let outcome = parse_file(agent, file, salt, &mut local_audit);
                            if let Ok(mut slot) = miss_slots[pos].lock() {
                                *slot = Some((local_audit.reads, outcome));
                            }
                        }
                    });
                }
            });
            agent_timed_out = timed_out.load(Ordering::Relaxed);
            for (pos, slot_mutex) in miss_slots.into_iter().enumerate() {
                if let Some((reads, outcome)) = slot_mutex.into_inner().ok().flatten() {
                    audit.reads += reads;
                    let file_idx = misses[pos];
                    let (ref file, ref stamp) = eligible_files[file_idx];
                    if let Some(cache_ref) = cache.as_deref_mut() {
                        let key = format!("{agent}\0{file}");
                        match (&outcome.failure, stamp) {
                            (Some(_), _) | (_, None) => {
                                if cache_ref.files.remove(&key).is_some() {
                                    cache_ref.dirty = true;
                                }
                                if let Some(fingerprints) = cache_ref.fingerprints.as_mut() {
                                    fingerprints.remove(&key);
                                }
                            }
                            (None, Some(st)) => {
                                cache_ref.files.insert(key.clone(), CachedFile { stamp: st.clone(), outcome: outcome.clone() });
                                cache_ref.dirty = true;
                                if cache_ref.fingerprints.is_some() {
                                    let signature = outcome_signature(&outcome);
                                    cache_ref.remember(&key, st, &signature);
                                }
                            }
                        }
                    }
                    outcomes[file_idx] = Some(outcome);
                }
            }
        } else if let Some(&file_idx) = misses.first() {
            if now_ms() - started > SOURCE_SCAN_TIMEOUT_MS {
                agent_timed_out = true;
            } else {
                let (ref file, ref stamp) = eligible_files[file_idx];
                let known_stamp = Some(stamp.as_deref());
                let outcome = parsed_file(&agent, file, salt, audit, cache.as_deref_mut(), known_stamp);
                outcomes[file_idx] = Some(outcome);
            }
        }

        if agent_timed_out {
            any_timeout = true;
            add_error(&mut errors, "SOURCE_TIMEOUT");
        }

        for (idx, (file, _)) in eligible_files.iter().enumerate() {
            let Some(outcome) = outcomes[idx].take() else {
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
                                for row in previous.records.iter_mut() {
                                    if row.get("id").and_then(|v| v.as_str()) == Some(owner_id.as_str()) {
                                        *row = snapshot.clone();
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
            let roots: Vec<String> = selected_roots.get("codex").and_then(|v| v.as_array()).map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect()).unwrap_or_default();
            for db_file in policy::codex_state_dbs(&roots) {
                if now_ms() - started > SOURCE_SCAN_TIMEOUT_MS {
                    any_timeout = true;
                    add_error(&mut errors, "SOURCE_TIMEOUT");
                    break;
                }
                if physical.contains(&db_file) {
                    continue;
                }
                file_count += 1;
                let outcome = parsed_file(&agent, &db_file, salt, audit, cache.as_deref_mut(), None);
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
                physical.insert(db_file);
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
                    cache.files.remove(&key);
                    cache.dirty = true;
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
    result
}

#[cfg(test)]
mod scan_cache_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn scan_cache_persists_and_reloads_compressed_entries() {
        let dir = tempdir().unwrap();
        let cache_file = dir.path().join("scan-cache-v1.zst");
        let mut cache = ScanCache::new("salt-a", false);
        cache.files.insert(
            "codex\0demo.jsonl".to_string(),
            CachedFile {
                stamp: "123:456".to_string(),
                outcome: Outcome {
                    records: Some(vec![json!({"id": "r1", "totalTokens": 42})]),
                    sessions: vec![json!({"key": "k1", "id": "s1"})],
                    partial: false,
                    skipped: 0,
                    errors: Vec::new(),
                    failure: None,
                },
            },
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
}
