// Suggestions only. No edit, network, or implicit price resolution occurs here.
use crate::pricing::is_identifier;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const UNVERIFIED: [&str; 2] = ["reference-unverified", "official-thirdparty-unverified"];

pub fn signature(model: &str) -> Option<String> {
    if !is_identifier(&json!(model)) {
        return None;
    }
    let rules = &crate::model_rules::rules().alias_rules;
    let mut name = model.to_lowercase();
    if let Some(cut) = name.find('/') {
        if !rules.vendors.iter().any(|v| v == &name[..cut]) {
            return None;
        }
        name = name[cut + 1..].to_string();
    }
    if let Some(rest) = name.strip_prefix("antigravity-") {
        if rules.antigravity_families.iter().any(|prefix| rest.starts_with(prefix.as_str())) {
            name = rest.to_string();
        }
    }
    // Keep every version digit, release date and suffix.
    Some(name.replace(['.', '_', '-'], ""))
}

pub fn keyword_key(model: &str) -> Option<String> {
    if !is_identifier(&json!(model)) {
        return None;
    }
    let rules = &crate::model_rules::rules().alias_rules;
    let mut name = model.trim().to_lowercase();
    for _ in 0..2 {
        if let Some(cut) = name.find('/') {
            if rules.extra_vendors.iter().any(|v| v == &name[..cut]) {
                name = name[cut + 1..].to_string();
                continue;
            }
        }
        break;
    }
    for prefix in ["antigravity-", "agy-"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            if rules.antigravity_families.iter().any(|p| rest.starts_with(p.as_str())) {
                name = rest.to_string();
                break;
            }
        }
    }
    Some(name)
}

fn strip_channel_suffix(s: &str) -> String {
    let Some(pos) = s.rfind('-') else {
        return s.to_owned();
    };
    let tail = &s[pos + 1..];
    if tail.len() != 1 || !tail.bytes().all(|b| b.is_ascii_lowercase()) {
        return s.to_owned();
    }
    let prefix = &s[..pos];
    let tiers = &crate::model_rules::rules().alias_rules.channel_tiers;
    if tiers.iter().any(|tier| prefix.ends_with(tier.as_str())) {
        prefix.to_owned()
    } else {
        s.to_owned()
    }
}

pub fn keyword_signatures(model: &str) -> Vec<String> {
    let Some(base) = keyword_key(model) else {
        return Vec::new();
    };
    if base.is_empty() || base == "unknown" {
        return Vec::new();
    }
    let rules = &crate::model_rules::rules().alias_rules;
    let mut out = Vec::new();
    let mut push = |candidate: &str| {
        let key: String = candidate.chars().filter(|c| !matches!(c, '.' | '_' | ':' | '-')).collect();
        if !key.is_empty() && !out.contains(&key) {
            out.push(key);
        }
    };

    let mut trimmed = base;
    for _ in 0..2 {
        let stripped = rules
            .effort_suffixes
            .iter()
            .find_map(|suffix| trimmed.strip_suffix(suffix.as_str()));
        let Some(next) = stripped else { break };
        trimmed = next.to_owned();
        push(&trimmed);
    }

    let ch = strip_channel_suffix(&trimmed);
    if ch != trimmed {
        push(&ch);
    }

    if let Some(group) = rules
        .exact_groups
        .iter()
        .find(|g| g.matches.iter().any(|m| m == &ch))
    {
        for candidate in &group.candidates {
            push(candidate);
        }
    } else if let Some(stripped) = ch.strip_suffix("-free").or_else(|| ch.strip_suffix(":free")) {
        push(&format!("{stripped}-free"));
        push(&format!("{stripped}:free"));
        push(stripped);
    }

    if ch.starts_with("gemini-") {
        let tokens: Vec<&str> = ch.split('-').collect();
        let mut matched_token = false;
        for (tok, targets) in &rules.gemini_token_map {
            if tokens.contains(&tok.as_str()) {
                for target in targets {
                    push(target);
                }
                matched_token = true;
                break;
            }
        }
        if !matched_token
            && tokens
                .iter()
                .any(|t| rules.gemini_role_tokens.iter().any(|r| r == t))
        {
            for (tier, targets) in &rules.gemini_role_fallbacks {
                if tokens.contains(&tier.as_str()) {
                    for target in targets {
                        push(target);
                    }
                    break;
                }
            }
        }
    }

    push(&ch);
    out
}

fn finite(value: Option<&Value>) -> bool {
    value.and_then(|v| v.as_f64()).map(|v| v.is_finite()).unwrap_or(false)
}

pub fn suggest(observed: &[Value], catalog: &Value, overrides: &Value) -> Value {
    use std::collections::HashSet;
    if observed.is_empty() {
        return json!({});
    }
    let mut wanted_sigs: HashSet<String> = HashSet::new();
    let mut wanted_kws: HashSet<String> = HashSet::new();
    for row in observed {
        let model = row.get("model").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(id) = signature(model) {
            wanted_sigs.insert(id);
        }
        for kw in keyword_signatures(model) {
            wanted_kws.insert(kw);
        }
    }
    let mut index: HashMap<String, Vec<Value>> = HashMap::new();
    let mut kw_index: HashMap<String, Vec<Value>> = HashMap::new();
    let overrides_map = overrides.as_object();
    let mut process_target = |target: &str, rates: &Value, manual: bool| {
        if !finite(rates.get("inputUncached")) || !finite(rates.get("output")) {
            return;
        }
        if UNVERIFIED.contains(&rates.get("provenance").and_then(|v| v.as_str()).unwrap_or("")) {
            return;
        }
        let cut = target.find('/').unwrap_or(0);
        let provider = &target[..cut];
        let model = &target[cut + 1..];
        let sig_match = signature(model).filter(|id| wanted_sigs.contains(id));
        let kw_match = if wanted_kws.is_empty() {
            None
        } else {
            keyword_key(model)
                .map(|b| {
                    b.chars()
                        .filter(|c| !matches!(c, '.' | '_' | ':' | '-'))
                        .collect::<String>()
                })
                .filter(|kw| !kw.is_empty() && wanted_kws.contains(kw))
        };
        if sig_match.is_none() && kw_match.is_none() {
            return;
        }
        let candidate = json!({
            "target": target, "provider": provider, "model": model,
            "origin": if manual { json!("manual") } else { rates.get("provenance").cloned().unwrap_or(Value::Null) },
            "source": if manual { Value::Null } else { rates.get("source").cloned().unwrap_or(Value::Null) },
            "rates": Value::Object(["inputUncached", "output", "cacheRead", "cacheWrite"].iter().map(|f| {
                ((*f).to_owned(), if finite(rates.get(*f)) { json!(rates[*f].as_f64().unwrap() * 1e6) } else { Value::Null })
            }).collect::<Map<String, Value>>())
        });
        if let Some(id) = sig_match {
            if let Some(kw_id) = kw_match {
                index.entry(id).or_default().push(candidate.clone());
                kw_index.entry(kw_id).or_default().push(candidate);
            } else {
                index.entry(id).or_default().push(candidate);
            }
        } else if let Some(kw_id) = kw_match {
            kw_index.entry(kw_id).or_default().push(candidate);
        }
    };
    if let Some(cat_map) = catalog.as_object() {
        for (target, rates) in cat_map {
            if let Some(ov_rates) = overrides_map.and_then(|m| m.get(target)) {
                process_target(target, ov_rates, true);
            } else {
                process_target(target, rates, false);
            }
        }
    }
    if let Some(extra) = overrides_map {
        let cat_map = catalog.as_object();
        for (target, rates) in extra {
            if !cat_map.is_some_and(|m| m.contains_key(target)) {
                process_target(target, rates, true);
            }
        }
    }
    let mut out = Map::new();
    for row in observed {
        let provider = row.get("provider").and_then(|v| v.as_str()).unwrap_or("");
        let model = row.get("model").and_then(|v| v.as_str()).unwrap_or("");
        let key = format!("{provider}/{model}");
        let id = signature(model);
        let mut all: Vec<Value> = id
            .and_then(|id| index.get(&id).cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.get("target").and_then(|v| v.as_str()) != Some(key.as_str()))
            .collect();
        let mut matched_by_keyword = false;
        if all.is_empty() {
            for kw in keyword_signatures(model) {
                let found: Vec<Value> = kw_index
                    .get(&kw)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|c| c.get("target").and_then(|v| v.as_str()) != Some(key.as_str()))
                    .collect();
                if !found.is_empty() {
                    all = found;
                    matched_by_keyword = true;
                    break;
                }
            }
        }
        all.sort_by(|a, b| {
            let a_match = a.get("provider").and_then(|v| v.as_str()) == Some(provider);
            let b_match = b.get("provider").and_then(|v| v.as_str()) == Some(provider);
            b_match.cmp(&a_match).then_with(|| {
                crate::collate::compare(a.get("target").and_then(|v| v.as_str()).unwrap_or(""), b.get("target").and_then(|v| v.as_str()).unwrap_or(""))
            })
        });
        let total = all.len();
        let candidates: Vec<Value> = all
            .into_iter()
            .take(8)
            .map(|mut c| {
                let same_model = c.get("model").and_then(|v| v.as_str()).unwrap_or("").to_lowercase() == model.to_lowercase();
                c.as_object_mut().unwrap().insert(
                    "reason".into(),
                    json!(if matched_by_keyword {
                        "按关键词与模型族匹配；请核对费率"
                    } else if same_model {
                        "模型标识相同；请核对服务商与路由费率"
                    } else {
                        "仅大小写、分隔符或明确厂商前缀不同；版本、日期与后缀保持一致"
                    }),
                );
                c
            })
            .collect();
        out.insert(key, json!({"total": total, "ambiguous": total > 1, "candidates": candidates}));
    }
    Value::Object(out)
}