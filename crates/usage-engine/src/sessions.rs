// Session metadata: raw ID and working directory kept locally for the session
// list and resume command; never part of UsageSnapshotV1 (SESSIONS-LAYER1).
use crate::normalize::session_key;
use crate::pathx as path;
use regex::Regex;
use serde_json::{json, Map, Value};

fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn has_control(value: &str) -> bool {
    value.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}

pub fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn raw_id(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.is_empty() && utf16_len(text) <= 200 && !has_control(text) => Some(text.clone()),
        _ => None,
    }
}

pub fn directory_str(text: &str) -> Option<String> {
    if utf16_len(text) > 1024 || has_control(text) {
        return None;
    }
    let trimmed = js_trim(text);
    let win = path::is_absolute(trimmed) && !trimmed.starts_with("//") && !trimmed.starts_with("\\\\");
    let posix = trimmed.starts_with('/') && !trimmed.starts_with("//");
    if win || posix {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn directory(value: Option<&Value>) -> Option<String> {
    let text = match value {
        Some(Value::String(text)) => text,
        _ => return None,
    };
    directory_str(text)
}

pub fn title(value: Option<&Value>) -> Option<String> {
    let text = match value {
        Some(Value::String(text)) => text,
        _ => return None,
    };
    static CONTROL_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"[\x00-\x1f\x7f]+").unwrap());
    static SPACES_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let cleaned = CONTROL_RE.replace_all(text, " ");
    let line = SPACES_RE.replace_all(&cleaned, " ");
    let line = js_trim(&line);
    if line.is_empty() {
        return None;
    }
    Some(line.chars().take(120).collect())
}

pub fn subagent_role(value: Option<&Value>) -> Option<String> {
    title(value)
}

pub fn observe(agent: &str, session: Option<&Value>, cwd: Option<&Value>, salt: &str, name: Option<&Value>) -> Option<Value> {
    let id = raw_id(session)?;
    let key = session_key(agent, Some(&json!(id)), salt);
    Some(json!({"key": key, "id": id, "cwd": directory(cwd), "title": title(name)}))
}

pub fn with_subagent(
    mut entry: Value,
    agent: &str,
    parent_id: Option<&str>,
    role: Option<&str>,
    salt: &str,
) -> Value {
    let Some(obj) = entry.as_object_mut() else {
        return entry;
    };
    obj.insert("isSubagent".to_string(), json!(true));
    if let Some(pid) = parent_id.and_then(|s| raw_id(Some(&json!(s)))) {
        let pkey = session_key(agent, Some(&json!(pid)), salt);
        obj.insert("parentId".to_string(), json!(pid));
        obj.insert("parentKey".to_string(), json!(pkey));
    }
    if let Some(r) = role.and_then(|s| subagent_role(Some(&json!(s)))) {
        obj.insert("subagentRole".to_string(), json!(r));
    }
    entry
}

// A later file fills a missing directory but never replaces one; a later title
// replaces an earlier one (a rename is appended after the title it replaces).
pub fn merge(map: &mut Map<String, Value>, entries: &[Value]) {
    for entry in entries {
        let key = entry.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let entry_at = entry.get("at").and_then(|v| v.as_str());
        let old_ref = map.get(&key);
        let mut next = match old_ref {
            Some(old) => json!({
                "key": key,
                "id": old.get("id").cloned().unwrap_or(Value::Null),
                "cwd": old.get("cwd").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| entry.get("cwd").cloned().unwrap_or(Value::Null)),
                "title": entry.get("title").filter(|v| !v.is_null()).cloned().or_else(|| old.get("title").cloned()).unwrap_or(Value::Null)
            }),
            None => json!({
                "key": key,
                "id": entry.get("id").cloned().unwrap_or(Value::Null),
                "cwd": entry.get("cwd").cloned().unwrap_or(Value::Null),
                "title": entry.get("title").cloned().unwrap_or(Value::Null)
            }),
        };
        let old_at = old_ref.and_then(|old| old.get("at")).and_then(|v| v.as_str());
        let best_at = match (old_at, entry_at) {
            (Some(a), Some(b)) => Some(if b > a { b } else { a }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(at) = best_at {
            next["at"] = json!(at);
        }
        let explicit_main = entry.get("isSubagent").and_then(Value::as_bool) == Some(false)
            || old_ref
                .and_then(|o| o.get("isSubagent"))
                .and_then(Value::as_bool)
                == Some(false);
        if explicit_main {
            // Preserve explicit primary-session attribution through merge so store.rs can self-heal
            // previously poisoned subagent rows in statistics.db.
            next["isSubagent"] = json!(false);
        } else {
            let is_sub = entry.get("isSubagent").and_then(Value::as_bool).unwrap_or(false)
                || old_ref
                    .and_then(|o| o.get("isSubagent"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            if is_sub {
                next["isSubagent"] = json!(true);
            }
            if let Some(pk) = entry
                .get("parentKey")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .or_else(|| {
                    old_ref
                        .and_then(|o| o.get("parentKey"))
                        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                })
            {
                next["parentKey"] = pk.clone();
            }
            if let Some(pid) = entry
                .get("parentId")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .or_else(|| {
                    old_ref
                        .and_then(|o| o.get("parentId"))
                        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                })
            {
                next["parentId"] = pid.clone();
            }
            if let Some(role) = entry
                .get("subagentRole")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .or_else(|| {
                    old_ref
                        .and_then(|o| o.get("subagentRole"))
                        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                })
            {
                next["subagentRole"] = role.clone();
            }
        }
        map.insert(key, next);
    }
}

pub fn project_name(cwd: Option<&str>) -> Option<String> {
    let cwd = cwd.filter(|c| !c.is_empty())?;
    let parts: Vec<&str> = cwd.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    Some(parts.last().map(|p| p.to_string()).unwrap_or_else(|| cwd.to_string()))
}

fn resume_base(agent: &str, id: &str) -> Option<String> {
    match agent {
        "codex" => Some(format!("codex resume {id}")),
        "claude" => Some(format!("claude --resume {id}")),
        "opencode" => Some(format!("opencode -s {id}")),
        "gemini" => Some(format!("gemini --resume {id}")),
        "mimo" => Some(format!("mimo -s {id}")),
        "antigravity" => Some(format!("agy --conversation={id}")),
        _ => None,
    }
}

pub fn resume_command(agent: &str, session: Option<&Value>) -> Option<String> {
    let session = session?;
    let id = session.get("id").and_then(|v| v.as_str()).unwrap_or("");
    static SESSION_ID_RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,128}$").unwrap());
    if !SESSION_ID_RE.is_match(id) {
        return None;
    }
    let command = resume_base(agent, id)?;
    match session.get("cwd").and_then(|v| v.as_str()).filter(|c| !c.is_empty()) {
        Some(cwd) => {
            // PowerShell closes single-quoted strings on U+2018..U+201B too;
            // every quote character is doubled like the ASCII quote.
            let escaped: String = cwd.chars().flat_map(|c| if c == '\'' || ('\u{2018}'..='\u{201b}').contains(&c) { vec![c, c] } else { vec![c] }).collect();
            Some(format!("Set-Location -LiteralPath '{escaped}'; {command}"))
        }
        None => Some(command),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_preserves_explicit_primary_and_clears_stale_subagent_fields() {
        let mut map = Map::new();
        let poisoned = json!({
            "key": "k-main",
            "id": "conv-main",
            "cwd": "C:\\work\\helm",
            "title": "Main session",
            "isSubagent": true,
            "parentKey": "k-child",
            "parentId": "conv-child",
            "subagentRole": "reviewer"
        });
        let authoritative = json!({
            "key": "k-main",
            "id": "conv-main",
            "cwd": "C:\\work\\helm",
            "title": "Main session",
            "isSubagent": false
        });
        merge(&mut map, &[poisoned, authoritative]);
        let healed = map.get("k-main").expect("merged entry");
        assert_eq!(healed.get("isSubagent").and_then(Value::as_bool), Some(false));
        assert!(healed.get("parentKey").is_none());
        assert!(healed.get("parentId").is_none());
        assert!(healed.get("subagentRole").is_none());

        // Reverse order: explicit primary first, stale subagent second -> primary still wins.
        let mut reverse = Map::new();
        merge(
            &mut reverse,
            &[
                json!({ "key": "k-main", "id": "conv-main", "isSubagent": false }),
                json!({
                    "key": "k-main",
                    "id": "conv-main",
                    "isSubagent": true,
                    "parentKey": "k-child",
                    "parentId": "conv-child"
                }),
            ],
        );
        let healed_rev = reverse.get("k-main").expect("merged reverse entry");
        assert_eq!(healed_rev.get("isSubagent").and_then(Value::as_bool), Some(false));
        assert!(healed_rev.get("parentKey").is_none());
    }
}
