// Remaining first-batch local usage projections. No config/model guessing or IO.
use crate::js_json::stringify;
use crate::normalize::{digest, normalize, number, parse_ts_ms, timestamp};
use crate::parsed::{object, Parsed};
use crate::sessions::{self, observe};
use crate::usage_snapshot::select_usage_snapshot;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

fn id(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.is_empty() && text.encode_utf16().count() <= 512 && !text.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') => Some(text.clone()),
        _ => None,
    }
}

fn add(parsed: &mut Parsed, agent: &str, usage: &Value, info: &Value, salt: &str, semantics: &str) -> bool {
    if !crate::normalize::truthy(info.get("id").unwrap_or(&Value::Null)) {
        parsed.warn("SOURCE_ROW_INVALID");
        return false;
    }
    let record = normalize(agent, usage, info, salt, semantics);
    let mut record = match record {
        Some(record) => record,
        None => {
            parsed.warn("SOURCE_ROW_INVALID");
            return false;
        }
    };
    if usage.as_object().map(|m| m.values().any(|v| !v.is_null() && number(Some(v)).is_none())).unwrap_or(false) {
        record["quality"] = json!("partial");
        parsed.warn("SOURCE_ROW_INVALID");
    }
    parsed.records.push(record);
    true
}

struct Evidence {
    separate: bool,
    known: bool,
    total: Option<i64>,
}

// Resolve overlap only when the reported total proves it; a zero total is never
// treated as a hint.
fn output_info(input: Option<&Value>, output: Option<&Value>, read: Option<&Value>, write: Option<&Value>, reasoning: Option<&Value>, total: Option<&Value>, inclusive: bool) -> Evidence {
    let base = match (number(input), number(output)) {
        (Some(i), Some(o)) => Some(i + o + if inclusive { 0 } else { number(read).unwrap_or(0) + number(write).unwrap_or(0) }),
        _ => None,
    };
    let r = number(reasoning);
    let t = number(total);
    let separate = matches!(r, Some(r) if r > 0) && base.is_some() && matches!((t, base), (Some(t), Some(b)) if t == b + r.unwrap());
    let known = r == Some(0) || matches!((t, base), (Some(t), Some(b)) if t == b) || separate;
    Evidence { separate, known, total: t }
}

fn preserve_overlap(parsed: &mut Parsed, added: bool, evidence: &Evidence) {
    if !added || evidence.known {
        return;
    }
    let record = parsed.records.last_mut().unwrap();
    record["output"] = Value::Null;
    if record.get("quality").and_then(|v| v.as_str()) == Some("measured") {
        record["quality"] = json!("partial");
    }
    if let Some(total) = evidence.total {
        if total > 0 {
            record["totalTokens"] = json!(total);
        }
    }
    parsed.warn("USAGE_UNREPORTED");
}

pub fn qwen(objects: &[Value], salt: &str) -> Parsed {
    let mut parsed = Parsed::new();
    let mut occurrences: HashMap<String, i64> = HashMap::new();
    for row in objects {
        let u = match row.get("usageMetadata") {
            Some(u) if row.get("type").and_then(|v| v.as_str()) == Some("assistant") && object(Some(u)) => u,
            _ => continue,
        };
        let session = id(row.get("sessionId"));
        let time = timestamp(row.get("timestamp"));
        let (session, time) = match (session, time) {
            (Some(s), Some(t)) => (s, t),
            _ => {
                parsed.warn("SOURCE_ROW_INVALID");
                continue;
            }
        };
        let key = stringify(&json!([session, time]));
        let occurrence = occurrences.get(&key).copied().unwrap_or(0);
        occurrences.insert(key, occurrence + 1);
        let evidence = output_info(u.get("promptTokenCount"), u.get("candidatesTokenCount"), u.get("cachedContentTokenCount"), None, u.get("thoughtsTokenCount"), u.get("totalTokenCount"), true);
        let added = add(
            &mut parsed,
            "qwen",
            &json!({"input": u.get("promptTokenCount"), "output": u.get("candidatesTokenCount"), "cacheReadTokens": u.get("cachedContentTokenCount"),
                "reasoning": u.get("thoughtsTokenCount"), "totalTokens": u.get("totalTokenCount")}),
            &json!({"id": stringify(&json!([session, time, occurrence])), "session": session, "model": row.get("model"), "time": time,
                "entry": "cli", "outputExcludesReasoning": evidence.separate}),
            salt,
            "inclusive",
        );
        preserve_overlap(&mut parsed, added, &evidence);
        if let Some(meta) = observe("qwen", Some(&json!(session)), row.get("cwd"), salt, None) {
            parsed.sessions.push(meta);
        }
    }
    parsed
}

pub fn kilo(objects: &[Value], salt: &str) -> Parsed {
    let mut parsed = Parsed::new();
    for row in objects {
        let u = match row.get("tokens") {
            Some(u) if row.get("role").and_then(|v| v.as_str()) == Some("assistant") && object(Some(u)) => u,
            _ => continue,
        };
        let session = id(row.get("sessionID").filter(|v| !v.is_null()).or_else(|| row.get("session_id")));
        let message = id(row.get("id"));
        let time = row.get("time").and_then(|t| t.get("created")).filter(|v| !v.is_null()).or_else(|| row.get("timestamp"));
        let created_ms = parse_ts_ms(row.get("time").and_then(|t| t.get("created")));
        let completed_ms = parse_ts_ms(row.get("time").and_then(|t| t.get("completed")));
        let duration_ms = match (created_ms, completed_ms) {
            (Some(c), Some(e)) => Some(e - c),
            _ => None,
        };
        let evidence = output_info(u.get("input"), u.get("output"), u.get("cache").and_then(|c| c.get("read")), u.get("cache").and_then(|c| c.get("write")), u.get("reasoning"), u.get("total"), false);
        let added = add(
            &mut parsed,
            "kilo",
            &json!({"input": u.get("input"), "output": u.get("output"), "cacheReadTokens": u.get("cache").and_then(|c| c.get("read")),
                "cacheWriteTokens": u.get("cache").and_then(|c| c.get("write")), "reasoning": u.get("reasoning"), "totalTokens": u.get("total")}),
            &json!({"id": match (&session, &message) { (Some(s), Some(m)) => json!(stringify(&json!(["cli", s, m]))), _ => Value::Null },
                "session": session, "model": row.get("modelID"), "provider": row.get("providerID"), "time": time,
                "entry": "cli", "outputExcludesReasoning": evidence.separate, "durationMs": duration_ms}),
            salt,
            "exclusive",
        );
        preserve_overlap(&mut parsed, added, &evidence);
        if added {
            let record = parsed.records.last_mut().unwrap();
            record["sharedKey"] = json!(digest(salt, &stringify(&json!(["shared-opencode-schema/2", message, record["timestamp"], record["model"]]))));
            let message_text = message.clone().unwrap_or_else(|| "null".to_string());
            let mut ids: Vec<Value> = ["opencode", "mimo"].iter().map(|agent| json!(digest(salt, &format!("{agent}:{message_text}")))).collect();
            ids.push(record["id"].clone());
            record["sharedRecordIds"] = Value::Array(ids);
        }
        if let Some(meta) = observe("kilo", session.as_ref().map(|s| json!(s)).as_ref(), None, salt, None) {
            parsed.sessions.push(meta);
        }
    }
    parsed
}

pub fn kilo_database(data: &[Value], salt: &str) -> Parsed {
    let mut objects = Vec::new();
    let mut invalid = false;
    for row in data {
        let value: Value = match row.get("data").and_then(|v| v.as_str()).and_then(|text| serde_json::from_str(text).ok()) {
            Some(value) => value,
            None => {
                invalid = true;
                continue;
            }
        };
        if !object(Some(&value)) {
            invalid = true;
            continue;
        }
        objects.push(json!({"id": row.get("id"), "session_id": row.get("session_id"), "role": value.get("role"), "tokens": value.get("tokens"),
            "modelID": value.get("modelID"), "providerID": value.get("providerID"), "time": value.get("time")}));
    }
    let mut parsed = kilo(&objects, salt);
    if invalid {
        parsed.warn("SOURCE_ROW_INVALID");
    }
    parsed
}

pub fn kimi(objects: &[Value], salt: &str, file: &str) -> Parsed {
    let mut parsed = Parsed::new();
    // JS splits by path.sep literally (backslash on Windows), not by both separators.
    let parts: Vec<&str> = file.split(std::path::MAIN_SEPARATOR).collect();
    let at = |back: usize| -> &str { parts.len().checked_sub(back).and_then(|i| parts.get(i)).copied().unwrap_or("") };
    let agent_layout = at(3) == "agents";
    let session = id(Some(&json!(if agent_layout { at(4) } else { at(2) })));
    let lane = if agent_layout { id(Some(&json!(at(2)))) } else { Some("main".to_string()) };
    let mut occurrences: HashMap<String, i64> = HashMap::new();
    for row in objects {
        let modern = row.get("type").and_then(|v| v.as_str()) == Some("usage.record");
        if modern && row.get("usageScope").and_then(|v| v.as_str()) != Some("turn") {
            continue;
        }
        if !modern && row.get("message").and_then(|m| m.get("type")).and_then(|v| v.as_str()) != Some("StatusUpdate") {
            continue;
        }
        let payload = row.get("message").and_then(|m| m.get("payload"));
        let u = if modern { row.get("usage") } else { payload.and_then(|p| p.get("token_usage")) };
        if !object(u) {
            continue;
        }
        let u = u.unwrap();
        let time = if modern {
            timestamp(row.get("time"))
        } else if row.get("timestamp").map(|v| v.is_number()).unwrap_or(false) {
            timestamp(Some(&json!(row["timestamp"].as_f64().unwrap() * 1000.0)))
        } else {
            None
        };
        let (session, lane, time) = match (&session, &lane, time) {
            (Some(s), Some(l), Some(t)) => (s.clone(), l.clone(), t),
            _ => {
                parsed.warn("SOURCE_ROW_INVALID");
                continue;
            }
        };
        let key = stringify(&json!([session, lane, time]));
        let occurrence = occurrences.get(&key).copied().unwrap_or(0);
        occurrences.insert(key, occurrence + 1);
        let message = if modern { None } else { id(payload.and_then(|p| p.get("message_id"))) };
        let model = if modern {
            row.get("model").and_then(|v| v.as_str()).filter(|m| !m.starts_with("__")).map(|m| json!(m))
        } else {
            None
        };
        let mut usage = json!({"input": if modern { u.get("inputOther") } else { u.get("input_other") }, "output": u.get("output"),
            "cacheReadTokens": if modern { u.get("inputCacheRead") } else { u.get("input_cache_read") },
            "cacheWriteTokens": if modern { u.get("inputCacheCreation") } else { u.get("input_cache_creation") }});
        if !modern {
            usage["totalTokens"] = u.get("total").cloned().unwrap_or(Value::Null);
        }
        add(
            &mut parsed,
            "kimi",
            &usage,
            &json!({"id": stringify(&json!([session, lane, if modern { "code" } else { "cli" }, message.clone().unwrap_or_else(|| time.clone()), if message.is_some() { 0 } else { occurrence }])),
                "session": session, "model": model, "time": time, "entry": "cli"}),
            salt,
            "exclusive",
        );
    }
    if let Some(meta) = observe("kimi", session.as_ref().map(|s| json!(s)).as_ref(), None, salt, None) {
        parsed.sessions.push(meta);
    }
    parsed
}

pub fn continue_rows(data: &[Value], salt: &str) -> Parsed {
    static CONTINUE_TS_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$").unwrap());
    let mut parsed = Parsed::new();
    for row in data {
        let time = row
            .get("timestamp")
            .and_then(|v| v.as_str())
            .filter(|t| CONTINUE_TS_RE.is_match(t))
            .map(|t| format!("{}Z", t.replace(' ', "T")));
        let id_value = match (row.get("id").and_then(|v| v.as_i64()), &time) {
            (Some(id), Some(time)) if id.abs() <= 9_007_199_254_740_991 => json!(stringify(&json!([id, time]))),
            _ => Value::Null,
        };
        let added = add(
            &mut parsed,
            "continue",
            &json!({"input": row.get("tokens_prompt"), "output": row.get("tokens_generated")}),
            &json!({"id": id_value, "model": row.get("model"), "provider": row.get("provider"), "time": time, "entry": "desktop"}),
            salt,
            "inclusive",
        );
        if added {
            if let Some(record) = parsed.records.last_mut() {
                record["quality"] = json!("partial");
                record["measurementBasis"] = json!("client-estimated");
            }
            parsed.warn("SOURCE_USAGE_ESTIMATED");
        }
    }
    parsed
}

fn clean_qoder_model(value: Option<&Value>) -> Option<String> {
    let raw = value.and_then(Value::as_str)?.trim();
    let stripped = if raw.len() >= 9 && raw[..9].eq_ignore_ascii_case("qoder-cn/") {
        &raw[9..]
    } else if raw.len() >= 6 && raw[..6].eq_ignore_ascii_case("qoder/") {
        &raw[6..]
    } else {
        raw
    };
    if stripped.is_empty()
        || stripped.eq_ignore_ascii_case("auto")
        || stripped.eq_ignore_ascii_case("<synthetic>")
    {
        return None;
    }
    Some(stripped.to_owned())
}

fn qoder_cache_write_1h(usage: &Value) -> i64 {
    usage
        .get("cache_creation")
        .and_then(|c| c.get("ephemeral_1h_input_tokens"))
        .and_then(|v| v.as_i64())
        .filter(|&v| v > 0 && v <= 9_007_199_254_740_991)
        .unwrap_or(0)
}

fn qoder_pick<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|k| obj.get(*k).filter(|v| !v.is_null()))
}

pub fn qoder(objects: &[Value], salt: &str, fallback_session: Option<&str>) -> Parsed {
    const ALL_TOKEN_KEYS: [&str; 20] = [
        "input_tokens",
        "inputTokens",
        "prompt_tokens",
        "promptTokenCount",
        "output_tokens",
        "outputTokens",
        "completion_tokens",
        "candidatesTokenCount",
        "cache_read_input_tokens",
        "cacheReadInputTokens",
        "cached_tokens",
        "cachedContentTokenCount",
        "cache_creation_input_tokens",
        "cacheCreationInputTokens",
        "thinking_tokens",
        "reasoning_tokens",
        "thoughtsTokenCount",
        "total_tokens",
        "totalTokens",
        "totalTokenCount",
    ];
    let mut parsed = Parsed::new();
    let mut seen = Map::new();
    let mut snapshots: IndexMap<String, Value> = IndexMap::new();
    let mut anchors: HashMap<String, i64> = HashMap::new();
    let mut occurrences: HashMap<String, i64> = HashMap::new();
    let mut session = fallback_session.and_then(|s| id(Some(&json!(s))));
    let mut cwd: Option<String> = None;
    let mut runtime_model: Option<String> = None;
    let mut runtime_provider: Option<String> = None;
    let mut last_business_model: Option<String> = None;

    let note = |seen: &mut Map<String, Value>,
                sid: Option<&str>,
                dir: Option<&str>,
                title: Option<&str>,
                at: Option<&str>| {
        let sid_v = sid.map(|s| json!(s));
        let dir_v = dir.map(|d| json!(d));
        let title_v = title.map(|t| json!(t));
        if let Some(mut meta) = observe("qoder", sid_v.as_ref(), dir_v.as_ref(), salt, title_v.as_ref()) {
            if let Some(ts) = at {
                meta["at"] = json!(ts);
            }
            sessions::merge(seen, &[meta]);
        }
    };

    for row in objects {
        if !object(Some(row)) {
            continue;
        }
        let row_session = id(row.get("sessionId").filter(|v| !v.is_null()).or_else(|| row.get("session_id")))
            .or_else(|| session.clone());
        if let Some(ref s) = row_session {
            session = Some(s.clone());
        }
        if let Some(dir) = row
            .get("cwd")
            .and_then(Value::as_str)
            .or_else(|| row.get("relocatedCwd").and_then(Value::as_str))
        {
            cwd = Some(dir.to_owned());
        }
        let row_time_val = row.get("timestamp").filter(|v| !v.is_null()).or_else(|| row.get("time"));
        let row_ts_ms = parse_ts_ms(row_time_val);
        let row_iso = timestamp(row_time_val);
        let row_type = row.get("type").and_then(Value::as_str).unwrap_or("");
        if row_type == "workspace-directories" {
            if let Some(first_dir) = row
                .get("directories")
                .and_then(Value::as_array)
                .and_then(|dirs| dirs.iter().filter_map(Value::as_str).find(|d| !d.trim().is_empty()))
            {
                cwd = Some(first_dir.to_owned());
            }
            note(&mut seen, row_session.as_deref(), cwd.as_deref(), None, row_iso.as_deref());
            continue;
        }
        if row_type == "runtime-config" {
            if let Some(m) = clean_qoder_model(row.get("model")) {
                runtime_model = Some(m);
            }
            if let Some(p) = row
                .get("provider")
                .filter(|v| !v.is_null())
                .or_else(|| row.get("providerId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                runtime_provider = Some(p.to_owned());
            }
            note(&mut seen, row_session.as_deref(), cwd.as_deref(), None, row_iso.as_deref());
            continue;
        }
        if row_type == "ai-title" || row_type == "custom-title" {
            let title = row
                .get("customTitle")
                .and_then(Value::as_str)
                .or_else(|| row.get("aiTitle").and_then(Value::as_str))
                .or_else(|| row.get("title").and_then(Value::as_str));
            note(&mut seen, row_session.as_deref(), cwd.as_deref(), title, row_iso.as_deref());
            continue;
        }
        if row_type == "user" {
            if let Some(bm) = clean_qoder_model(row.get("businessModelKey")) {
                last_business_model = Some(bm);
            }
            if let (Some(ref sid), Some(ts)) = (&row_session, row_ts_ms) {
                anchors.insert(sid.clone(), ts);
            }
            note(&mut seen, row_session.as_deref(), cwd.as_deref(), None, row_iso.as_deref());
            continue;
        }
        let is_completed = row_type == "model.response.completed";
        if row_type != "assistant" && !is_completed {
            if row_iso.is_some() {
                note(&mut seen, row_session.as_deref(), cwd.as_deref(), None, row_iso.as_deref());
            }
            continue;
        }
        let msg = row.get("message").filter(|v| object(Some(v)));
        let data = if is_completed {
            row.get("data").filter(|v| object(Some(v)))
        } else {
            None
        };
        let u = if is_completed {
            data
        } else {
            msg.and_then(|m| m.get("usage"))
                .filter(|v| object(Some(v)))
                .or_else(|| row.get("usage").filter(|v| object(Some(v))))
        };
        note(&mut seen, row_session.as_deref(), cwd.as_deref(), None, row_iso.as_deref());
        let model = clean_qoder_model(
            msg.and_then(|m| m.get("model"))
                .filter(|v| !v.is_null())
                .or_else(|| data.and_then(|d| d.get("model")).filter(|v| !v.is_null()))
                .or_else(|| row.get("model")),
        )
        .or_else(|| last_business_model.clone())
        .or_else(|| runtime_model.clone())
        .unwrap_or_else(|| "unknown".to_owned());
        let provider = data
            .and_then(|d| d.get("provider"))
            .filter(|v| !v.is_null())
            .or_else(|| row.get("provider").filter(|v| !v.is_null()))
            .or_else(|| row.get("providerId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| runtime_provider.clone());
        let has_positive = u.is_some_and(|u| {
            ALL_TOKEN_KEYS
                .iter()
                .any(|k| number(u.get(*k)).is_some_and(|n| n > 0))
        });
        let Some(u) = u.filter(|_| has_positive) else {
            parsed.warn("USAGE_UNREPORTED");
            continue;
        };
        let time = timestamp(row_time_val);
        let (Some(row_session), Some(time)) = (row_session, time) else {
            parsed.warn("SOURCE_ROW_INVALID");
            continue;
        };
        let start = anchors.remove(&row_session);
        let duration_ms = match (row_ts_ms, start) {
            (Some(ts), Some(st)) if ts >= st => Some(ts - st),
            _ => None,
        };
        let req_id = id(msg.and_then(|m| m.get("id")))
            .or_else(|| id(row.get("request_id")))
            .or_else(|| id(row.get("ids").and_then(|i| i.get("request_id"))))
            .or_else(|| id(row.get("uuid")));
        let record_id = if let Some(rid) = req_id {
            rid
        } else {
            let occ_key = stringify(&json!([row_session, time]));
            let occ = occurrences.get(&occ_key).copied().unwrap_or(0);
            occurrences.insert(occ_key, occ + 1);
            stringify(&json!([row_session, time, occ]))
        };
        let is_gemini_shape = qoder_pick(
            u,
            &[
                "promptTokenCount",
                "candidatesTokenCount",
                "cachedContentTokenCount",
                "thoughtsTokenCount",
                "totalTokenCount",
            ],
        )
        .is_some();
        let is_openai_shape = !is_gemini_shape
            && u.get("input_tokens").is_none_or(Value::is_null)
            && u.get("inputTokens").is_none_or(Value::is_null)
            && (u.get("prompt_tokens").is_some_and(|v| !v.is_null())
                || u.get("completion_tokens").is_some_and(|v| !v.is_null()));
        let mut scratch = Parsed::new();
        if is_gemini_shape {
            let evidence = output_info(
                u.get("promptTokenCount"),
                u.get("candidatesTokenCount"),
                u.get("cachedContentTokenCount"),
                None,
                u.get("thoughtsTokenCount"),
                u.get("totalTokenCount"),
                true,
            );
            let added = add(
                &mut scratch,
                "qoder",
                &json!({
                    "input": u.get("promptTokenCount"),
                    "output": u.get("candidatesTokenCount"),
                    "cacheReadTokens": u.get("cachedContentTokenCount"),
                    "reasoning": u.get("thoughtsTokenCount"),
                    "totalTokens": u.get("totalTokenCount"),
                }),
                &json!({
                    "id": record_id,
                    "session": row_session,
                    "model": model,
                    "provider": provider,
                    "time": time,
                    "entry": "cli",
                    "outputExcludesReasoning": evidence.separate,
                    "durationMs": duration_ms,
                }),
                salt,
                "inclusive",
            );
            preserve_overlap(&mut scratch, added, &evidence);
        } else if is_openai_shape {
            let cache_read = u
                .get("cached_tokens")
                .filter(|v| !v.is_null())
                .or_else(|| u.get("prompt_tokens_details").and_then(|d| d.get("cached_tokens")));
            let cache_write = u
                .get("cache_creation_input_tokens")
                .filter(|v| !v.is_null())
                .or_else(|| u.get("cache_write_tokens"));
            let reasoning = u
                .get("reasoning_tokens")
                .filter(|v| !v.is_null())
                .or_else(|| u.get("completion_tokens_details").and_then(|d| d.get("reasoning_tokens")));
            add(
                &mut scratch,
                "qoder",
                &json!({
                    "input": u.get("prompt_tokens"),
                    "output": u.get("completion_tokens"),
                    "cacheReadTokens": cache_read,
                    "cacheWriteTokens": cache_write,
                    "reasoning": reasoning,
                    "totalTokens": u.get("total_tokens"),
                }),
                &json!({
                    "id": record_id,
                    "session": row_session,
                    "model": model,
                    "provider": provider,
                    "time": time,
                    "entry": "cli",
                    "durationMs": duration_ms,
                }),
                salt,
                "inclusive",
            );
        } else {
            let write_val: Option<Value> = u
                .get("cache_creation_input_tokens")
                .filter(|v| !v.is_null())
                .or_else(|| u.get("cacheCreationInputTokens").filter(|v| !v.is_null()))
                .cloned()
                .or_else(|| {
                    u.get("cache_creation").filter(|v| object(Some(v))).map(|cc| {
                        let w5 = number(cc.get("ephemeral_5m_input_tokens")).unwrap_or(0);
                        let w1 = number(cc.get("ephemeral_1h_input_tokens")).unwrap_or(0);
                        json!(w5 + w1)
                    })
                });
            let added = add(
                &mut scratch,
                "qoder",
                &json!({
                    "input": qoder_pick(u, &["input_tokens", "inputTokens"]),
                    "output": qoder_pick(u, &["output_tokens", "outputTokens"]),
                    "cacheReadTokens": qoder_pick(u, &["cache_read_input_tokens", "cacheReadInputTokens"]),
                    "cacheWriteTokens": write_val,
                    "reasoning": qoder_pick(u, &["thinking_tokens", "reasoning_tokens", "reasoningTokens"]),
                    "totalTokens": qoder_pick(u, &["total_tokens", "totalTokens"]),
                }),
                &json!({
                    "id": record_id,
                    "session": row_session,
                    "model": model,
                    "provider": provider,
                    "time": time,
                    "entry": "cli",
                    "durationMs": duration_ms,
                }),
                salt,
                "exclusive",
            );
            if added {
                if let Some(rec) = scratch.records.last_mut() {
                    if let Some(inp) = rec.get("inputUncached").and_then(Value::as_i64) {
                        let cr = rec.get("cacheRead").and_then(Value::as_i64).unwrap_or(0);
                        let cw = rec.get("cacheWrite").and_then(Value::as_i64).unwrap_or(0);
                        rec["requestInputTokens"] = json!(inp + cr + cw);
                    }
                    let w1h = qoder_cache_write_1h(u);
                    if w1h > 0 {
                        let cw = rec.get("cacheWrite").and_then(Value::as_i64).unwrap_or(w1h);
                        rec["cacheWrite1h"] = json!(w1h.min(cw));
                    }
                }
            }
        }
        for code in &scratch.warnings {
            parsed.warn(code);
        }
        if let Some(rec) = scratch.records.into_iter().last() {
            if let Some(rec_id) = rec.get("id").and_then(Value::as_str).map(str::to_owned) {
                let choice = select_usage_snapshot(snapshots.get(&rec_id), &rec);
                if let Some(issue) = choice.issue {
                    parsed.warn(issue);
                }
                snapshots.insert(rec_id, choice.record);
            }
        }
    }
    parsed.records.extend(snapshots.into_values());
    parsed.sessions = seen.values().cloned().collect();
    parsed
}

pub fn qoder_database(data: &[Value], salt: &str) -> Parsed {
    let mut parsed = Parsed::new();
    let mut seen = Map::new();
    let mut invalid = false;
    for row in data {
        let token_info: Value = match row.get("token_info") {
            Some(Value::String(text)) => match serde_json::from_str(text) {
                Ok(v) => v,
                Err(_) => {
                    invalid = true;
                    continue;
                }
            },
            Some(v) if object(Some(v)) => v.clone(),
            _ => {
                invalid = true;
                continue;
            }
        };
        if !object(Some(&token_info)) {
            invalid = true;
            continue;
        }
        let prompt = number(qoder_pick(&token_info, &["prompt_tokens", "input_tokens"]));
        let completion = number(qoder_pick(&token_info, &["completion_tokens", "output_tokens"]));
        let cached = number(qoder_pick(&token_info, &["cached_tokens", "cache_read_input_tokens"]));
        let sid = id(row.get("session_id"));
        if let Some(ref s) = sid {
            if let Some(meta) = observe("qoder", Some(&json!(s)), None, salt, None) {
                sessions::merge(&mut seen, &[meta]);
            }
        }
        if prompt.unwrap_or(0) == 0 && completion.unwrap_or(0) == 0 {
            parsed.warn("USAGE_UNREPORTED");
            continue;
        }
        let mut model: Option<String> = None;
        if let Some(raw_model) = row.get("model_info").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            model = match serde_json::from_str::<Value>(raw_model) {
                Ok(Value::String(s)) => clean_qoder_model(Some(&Value::String(s))),
                Ok(v) if v.is_object() => clean_qoder_model(qoder_pick(
                    &v,
                    &["model_key", "modelKey", "model", "id", "name"],
                )),
                _ => clean_qoder_model(Some(&Value::String(raw_model.to_owned()))),
            };
        }
        let row_id_str = match row.get("id") {
            Some(Value::String(s)) => id(Some(&Value::String(s.clone()))),
            Some(Value::Number(n)) => id(Some(&Value::String(n.to_string()))),
            _ => None,
        };
        let rec_id = row_id_str.map(|r| json!(format!("ide:{r}"))).unwrap_or(Value::Null);
        add(
            &mut parsed,
            "qoder",
            &json!({
                "input": qoder_pick(&token_info, &["prompt_tokens", "input_tokens"]),
                "output": qoder_pick(&token_info, &["completion_tokens", "output_tokens"]),
                "cacheReadTokens": cached,
                "totalTokens": token_info.get("total_tokens"),
            }),
            &json!({
                "id": rec_id,
                "session": sid,
                "model": model.unwrap_or_else(|| "unknown".to_owned()),
                "time": row.get("gmt_create"),
                "entry": "desktop",
            }),
            salt,
            "inclusive",
        );
    }
    if invalid {
        parsed.warn("SOURCE_ROW_INVALID");
    }
    parsed.sessions = seen.values().cloned().collect();
    parsed
}