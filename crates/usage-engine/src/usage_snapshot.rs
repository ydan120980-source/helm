use crate::js_json::stringify;
use crate::normalize::truthy;
use serde_json::{json, Map, Value};

pub const FIELDS: [&str; 5] = ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"];
pub const CONFLICT: &str = "SOURCE_USAGE_CONFLICT";
pub const REGRESSION: &str = "SOURCE_USAGE_REGRESSION";

pub struct Selection {
    pub record: Value,
    pub issue: Option<&'static str>,
}

fn finite(record: &Value, field: &str) -> Option<f64> {
    record.get(field)?.as_f64().filter(|v| v.is_finite())
}

fn rank(record: &Value) -> i32 {
    let quality = record
        .get("measurementQuality")
        .filter(|v| truthy(v))
        .or_else(|| record.get("quality"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match quality {
        "measured" => 2,
        "partial" => 1,
        _ => 0,
    }
}

fn valid(record: &Value) -> bool {
    rank(record) > 0
}

fn informs(a: &Value, b: &Value) -> bool {
    let keeps = FIELDS.iter().all(|f| finite(b, f).is_none() || finite(a, f).is_some());
    let fills = FIELDS.iter().any(|f| finite(b, f).is_none() && finite(a, f).is_some());
    let str_eq = |r: &Value, k: &str, want: &str| r.get(k).and_then(|v| v.as_str()) == Some(want);
    let metadata = (str_eq(b, "model", "unknown") && !str_eq(a, "model", "unknown"))
        || (str_eq(b, "provider", "unknown") && !str_eq(a, "provider", "unknown"));
    keeps && (fills || metadata)
}

fn canonical(record: &Value) -> String {
    let mut items = vec![
        record.get("timestamp").cloned().unwrap_or(Value::Null),
        record.get("model").cloned().unwrap_or(Value::Null),
        record.get("provider").cloned().unwrap_or(Value::Null),
    ];
    for field in FIELDS {
        items.push(record.get(field).cloned().unwrap_or(Value::Null));
    }
    stringify(&Value::Array(items))
}

// JS `<` on strings compares UTF-16 code units, which orders astral characters
// below some BMP characters; byte order would disagree.
fn utf16_less(a: &str, b: &str) -> bool {
    let au: Vec<u16> = a.encode_utf16().collect();
    let bu: Vec<u16> = b.encode_utf16().collect();
    au < bu
}

fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

fn tier_rank(value: Option<&Value>) -> i32 {
    match value.and_then(|v| v.as_str()) {
        Some("standard") => 4,
        Some("ultrafast") => 3,
        Some("fast") => 2,
        Some("flex") => 1,
        _ => 0,
    }
}

fn merge_service_tier(a: Option<&Value>, b: Option<&Value>) -> Option<&'static str> {
    let ra = tier_rank(a);
    let rb = tier_rank(b);
    let chosen = if ra >= rb { if ra > 0 { a } else { None } } else { b };
    match chosen.and_then(|v| v.as_str()) {
        Some("standard") => Some("standard"),
        Some("ultrafast") => Some("ultrafast"),
        Some("fast") => Some("fast"),
        Some("flex") => Some("flex"),
        _ => None,
    }
}

fn conflict_flag(record: &Value) -> bool {
    record.get("usageConflict").map(truthy).unwrap_or(false)
}

pub fn select_usage_snapshot(previous: Option<&Value>, incoming: &Value) -> Selection {
    let previous = match previous {
        None => {
            return Selection { record: incoming.clone(), issue: if conflict_flag(incoming) { Some(CONFLICT) } else { None } };
        }
        Some(p) => p,
    };
    let total_i = incoming.get("totalTokens").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let total_p = previous.get("totalTokens").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let order = (valid(incoming) as i32 - valid(previous) as i32) as f64 + 0.0;
    let order = if order != 0.0 { order } else { total_i - total_p };
    fn merge_missing_meta(winner: &Value, loser: &Value) -> Value {
        let win_dur = finite(winner, "durationMs");
        let lose_dur = finite(loser, "durationMs");
        let eff_dur = win_dur.or(lose_dur);
        let need_dur = win_dur.is_none() && lose_dur.is_some();
        let win_ft = finite(winner, "firstTokenMs");
        let lose_ft = finite(loser, "firstTokenMs").filter(|&ft| eff_dur.is_none_or(|d| ft <= d));
        let need_ft = win_ft.is_none() && lose_ft.is_some();
        let win_req = finite(winner, "requestInputTokens");
        let lose_req = finite(loser, "requestInputTokens");
        let need_req = win_req.is_none() && lose_req.is_some();
        let win_cw = winner.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(0);
        let win_1h = winner.get("cacheWrite1h").and_then(|v| v.as_i64());
        let lose_1h = loser.get("cacheWrite1h").and_then(|v| v.as_i64()).filter(|&v| v > 0 && v <= win_cw);
        let need_1h = win_1h.is_none() && lose_1h.is_some();
        let merged_tier = merge_service_tier(winner.get("serviceTier"), loser.get("serviceTier"));
        let need_tier = merged_tier.is_some() && merged_tier != winner.get("serviceTier").and_then(|v| v.as_str());
        if !need_dur && !need_ft && !need_req && !need_1h && !need_tier {
            return winner.clone();
        }
        let mut record = winner.clone();
        if let Some(obj) = record.as_object_mut() {
            if need_dur {
                if let Some(v) = loser.get("durationMs") {
                    obj.insert("durationMs".into(), v.clone());
                }
            }
            if need_ft {
                if let Some(v) = loser.get("firstTokenMs") {
                    obj.insert("firstTokenMs".into(), v.clone());
                }
            }
            if need_req {
                if let Some(v) = loser.get("requestInputTokens") {
                    obj.insert("requestInputTokens".into(), v.clone());
                }
            }
            if let Some(v) = lose_1h.filter(|_| need_1h) {
                obj.insert("cacheWrite1h".into(), json!(v));
            }
            if let Some(tier) = merged_tier.filter(|_| need_tier) {
                obj.insert("serviceTier".into(), json!(tier));
            }
        }
        record
    }
    if order < 0.0 {
        return Selection {
            record: merge_missing_meta(previous, incoming),
            issue: if total_i < total_p {
                Some(REGRESSION)
            } else if conflict_flag(previous) {
                Some(CONFLICT)
            } else {
                None
            },
        };
    }
    if order > 0.0 {
        return Selection {
            record: merge_missing_meta(incoming, previous),
            issue: if conflict_flag(incoming) { Some(CONFLICT) } else { None },
        };
    }
    if !conflict_flag(previous)
        && !conflict_flag(incoming)
        && rank(incoming) == rank(previous)
        && strict_eq(incoming.get("timestamp"), previous.get("timestamp"))
        && strict_eq(incoming.get("model"), previous.get("model"))
        && strict_eq(incoming.get("provider"), previous.get("provider"))
        && FIELDS.iter().all(|f| strict_eq(incoming.get(*f), previous.get(*f)))
    {
        let p_dur = finite(previous, "durationMs");
        let i_dur = finite(incoming, "durationMs");
        let max_dur = match (p_dur, i_dur) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let dur_val = if max_dur == p_dur {
            previous.get("durationMs")
        } else {
            incoming.get("durationMs")
        };
        let p_ft = finite(previous, "firstTokenMs").filter(|&ft| max_dur.is_none_or(|d| ft <= d));
        let i_ft = finite(incoming, "firstTokenMs").filter(|&ft| max_dur.is_none_or(|d| ft <= d));
        let max_ft = match (p_ft, i_ft) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let ft_val = if max_ft == p_ft {
            previous.get("firstTokenMs")
        } else {
            incoming.get("firstTokenMs")
        };
        let p_req = finite(previous, "requestInputTokens");
        let i_req = finite(incoming, "requestInputTokens");
        let max_req = match (p_req, i_req) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let req_val = if max_req == p_req {
            previous.get("requestInputTokens")
        } else {
            incoming.get("requestInputTokens")
        };
        let eff_cw = previous.get("cacheWrite").and_then(|v| v.as_i64()).unwrap_or(0);
        let p_1h = previous.get("cacheWrite1h").and_then(|v| v.as_i64()).filter(|&v| v > 0 && v <= eff_cw);
        let i_1h = incoming.get("cacheWrite1h").and_then(|v| v.as_i64()).filter(|&v| v > 0 && v <= eff_cw);
        let max_1h = match (p_1h, i_1h) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let need_1h = max_1h.is_some() && max_1h != previous.get("cacheWrite1h").and_then(|v| v.as_i64());
        let merged_tier = merge_service_tier(previous.get("serviceTier"), incoming.get("serviceTier"));
        let need_tier = merged_tier.is_some() && merged_tier != previous.get("serviceTier").and_then(|v| v.as_str());
        let changed = max_dur != p_dur
            || max_ft != finite(previous, "firstTokenMs")
            || max_req != p_req
            || need_1h
            || need_tier;
        if changed {
            let mut record = previous.clone();
            if let Some(obj) = record.as_object_mut() {
                if max_dur != p_dur {
                    if let Some(v) = dur_val {
                        obj.insert("durationMs".into(), v.clone());
                    }
                }
                if max_ft != finite(previous, "firstTokenMs") {
                    match max_ft {
                        Some(_) => {
                            if let Some(v) = ft_val {
                                obj.insert("firstTokenMs".into(), v.clone());
                            }
                        }
                        None => {
                            obj.remove("firstTokenMs");
                        }
                    }
                }
                if max_req != p_req {
                    if let Some(v) = req_val {
                        obj.insert("requestInputTokens".into(), v.clone());
                    }
                }
                if need_1h {
                    if let Some(v) = max_1h {
                        obj.insert("cacheWrite1h".into(), json!(v));
                    }
                }
                if need_tier {
                    if let Some(t) = merged_tier {
                        obj.insert("serviceTier".into(), json!(t));
                    }
                }
            }
            return Selection { record, issue: None };
        }
        return Selection { record: previous.clone(), issue: None };
    }
    let conflict = rank(previous) > 0
        && rank(incoming) > 0
        && FIELDS.iter().any(|f| match (finite(previous, f), finite(incoming, f)) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        });
    if conflict || conflict_flag(previous) || conflict_flag(incoming) {
        let base = if rank(incoming) > rank(previous) { incoming } else { previous };
        let record = if conflict_flag(base) && base.get("quality").and_then(|v| v.as_str()) == Some("usage-conflict") {
            base.clone()
        } else {
            let mut map = base.as_object().cloned().unwrap_or_default();
            map.insert("usageConflict".into(), json!(true));
            let fallback = base
                .get("measurementQuality")
                .filter(|v| truthy(v))
                .or_else(|| base.get("quality").filter(|v| truthy(v)))
                .cloned();
            match fallback {
                Some(v) => map.insert("measurementQuality".into(), v),
                None => map.remove("measurementQuality"),
            };
            map.insert("quality".into(), json!("usage-conflict"));
            Value::Object(map)
        };
        return Selection { record, issue: Some(CONFLICT) };
    }
    if rank(incoming) != rank(previous) {
        return Selection { record: if rank(incoming) > rank(previous) { incoming.clone() } else { previous.clone() }, issue: None };
    }
    let better = informs(incoming, previous);
    let worse = informs(previous, incoming);
    if better != worse {
        return Selection { record: if better { incoming.clone() } else { previous.clone() }, issue: None };
    }
    Selection {
        record: if utf16_less(&canonical(incoming), &canonical(previous)) { incoming.clone() } else { previous.clone() },
        issue: None,
    }
}

pub fn keep_identity(owner: &Value, snapshot: &Value) -> Value {
    let mut map: Map<String, Value> = snapshot.as_object().cloned().unwrap_or_default();
    for key in ["id", "agent", "entry", "sessionKey"] {
        map.insert(key.into(), owner.get(key).cloned().unwrap_or(Value::Null));
    }
    Value::Object(map)
}