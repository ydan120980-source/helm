use crate::{
    resource_contract::{identifier, instant, javascript_iso, project_resources, valid_identifier},
    resource_state::date_millis,
};
use serde_json::{json, Map, Value};
use std::fmt;
use usage_engine::{js_json::ordered_keys, normalize::truthy};

const ROLES: [&str; 2] = ["primary", "secondary"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexProtocolError {
    Invalid,
    Limit,
}

impl fmt::Display for CodexProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Invalid => "CODEX_PROTOCOL_INVALID",
            Self::Limit => "CODEX_PROTOCOL_LIMIT",
        })
    }
}

impl std::error::Error for CodexProtocolError {}

fn label(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|label| label.encode_utf16().count() <= 160)
}

fn nonnegative(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn reset_time(value: &Value) -> Option<String> {
    iso_from_seconds(nonnegative(value)?)
}

fn iso_from_seconds(seconds: f64) -> Option<String> {
    let milliseconds = seconds * 1000.0;
    (0.0..=8_640_000_000_000_000.0)
        .contains(&milliseconds)
        .then(|| javascript_iso(milliseconds as i64))
}

fn reset_credits(value: &Value) -> Option<f64> {
    nonnegative(value).filter(|value| value.fract() == 0.0 && *value <= 9_007_199_254_740_991.0)
}

fn buckets(response: &Value) -> Vec<(&str, &Value)> {
    match response["rateLimitsByLimitId"].as_object() {
        Some(entries) if !entries.is_empty() => ordered_keys(entries)
            .into_iter()
            .map(|key| (key.as_str(), &entries[key]))
            .collect(),
        _ => vec![("codex", &response["rateLimits"])],
    }
}

/// Project the closed V1 cache and IPC contract from a Codex read response.
pub fn project_quota(response: &Value, fetched_at: &Value) -> Value {
    let windows: Vec<_> = buckets(response).into_iter().flat_map(|(id, bucket)| {
        ROLES.into_iter().filter_map(move |role| {
            let meter = &bucket[role];
            if !truthy(meter) {
                return None;
            }
            let used = nonnegative(&meter["usedPercent"]);
            let id_label = (id.encode_utf16().count() <= 160).then_some(id);
            Some(json!({"bucket":id_label.unwrap_or("codex"), "name":label(&bucket["limitName"]).or(id_label).unwrap_or("Codex"), "kind":role,
                "usedPercent":used, "remainingPercent":used.map(|used| (100.0 - used).max(0.0)),
                "durationMins":nonnegative(&meter["windowDurationMins"]), "resetsAt":reset_time(&meter["resetsAt"])}))
        })
    }).collect();
    json!({"schemaVersion":"AccountQuotaV1", "fetchedAt":fetched_at, "windows":windows,
        "resetCredits":reset_credits(&response["rateLimitResetCredits"]["availableCount"])})
}

pub fn project_cached_quota(quota: &Value) -> Option<Value> {
    if quota["schemaVersion"] != "AccountQuotaV1" {
        return None;
    }
    let windows = quota["windows"]
        .as_array()
        .filter(|windows| windows.len() <= 200)?;
    if windows.iter().any(Value::is_null) {
        return None;
    }
    let windows: Vec<_> = windows
        .iter()
        .map(|window| {
            let used = nonnegative(&window["usedPercent"]);
            let kind = if window["kind"] == "secondary" {
                "secondary"
            } else {
                "primary"
            };
            let resets_at = date_millis(&window["resetsAt"])
                .and_then(|time| iso_from_seconds(time as f64 / 1000.0));
            json!({"bucket":label(&window["bucket"]).unwrap_or("codex"),
            "name":label(&window["name"]).unwrap_or("codex"), "kind":kind, "usedPercent":used,
            "remainingPercent":used.map(|used| (100.0 - used).max(0.0)),
            "durationMins":nonnegative(&window["durationMins"]), "resetsAt":resets_at})
        })
        .collect();
    Some(
        json!({"schemaVersion":"AccountQuotaV1", "fetchedAt":label(&quota["fetchedAt"]),
        "windows":windows, "resetCredits":reset_credits(&quota["resetCredits"])}),
    )
}

fn resource_pool(id: &str, label: &Value) -> Value {
    json!({"id":id, "label":label, "scope":"unknown", "windows":[], "balances":[]})
}

fn create_pools(windows: &Value) -> Option<Map<String, Value>> {
    let mut pools = Map::new();
    for window in windows.as_array()? {
        let id = identifier(&window["bucket"])?;
        let pool = pools
            .entry(id)
            .or_insert_with(|| resource_pool(id, &window["name"]));
        pool["windows"].as_array_mut()?.push(json!({
            "id":window["kind"], "role":window["kind"], "unit":"percent",
            "usedPercent":window["usedPercent"], "durationMins":window["durationMins"],
            "resetsAt":window["resetsAt"], "requiresEntitlement":true,
        }));
    }
    Some(pools)
}

fn project_codex(
    pools: Map<String, Value>,
    fetched_at: &Value,
    plan: &Value,
    provenance: &str,
    credits: &Value,
) -> Option<Value> {
    project_resources(
        &json!({"schemaVersion":"AccountQuotaV2", "provider":"codex",
        "fetchedAt":fetched_at, "provenance":{"kind":provenance},
        "entitlement":{"plan":plan, "state":"unknown", "observedAt":fetched_at},
        "pools":pools.into_iter().map(|(_,value)| value).collect::<Vec<_>>(),
        "resetCredits":credits}),
    )
}

fn normalize_plan_type(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = raw.to_lowercase().replace('-', "_");
    let stripped = normalized
        .strip_suffix("_usage_based")
        .unwrap_or(&normalized);
    let stripped = stripped.strip_prefix("self_serve_").unwrap_or(stripped);
    let stripped = stripped.strip_suffix("_cbp").unwrap_or(stripped);
    let cleaned = stripped.replace("_cbp_", "_");
    let mapped = match cleaned.as_str() {
        "guest" => "Guest",
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "pro" => "Pro",
        "prolite" | "pro_lite" => "Pro Lite",
        "free_workspace" => "Free Workspace",
        "team" => "Team",
        "business" => "Business",
        "education" => "Education",
        "quorum" => "Quorum",
        "k12" => "K-12",
        "enterprise" => "Enterprise",
        "edu" => "Edu",
        _ => return Some(raw.to_owned()),
    };
    Some(mapped.to_owned())
}

fn spend_num(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64() {
        return n.is_finite().then_some(n);
    }
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn spend_control_pool(response: &Value) -> Option<Value> {
    let sc = response
        .get("spendControl")
        .or_else(|| response.get("spend_control"))
        .filter(|v| v.is_object());
    let row = [
        sc.and_then(|s| s.get("individualLimit")),
        sc.and_then(|s| s.get("individual_limit")),
        response.get("individualLimit"),
        response.get("individual_limit"),
        response.get("rateLimits").and_then(|r| r.get("individualLimit")),
        response.get("rateLimits").and_then(|r| r.get("individual_limit")),
    ]
    .into_iter()
    .flatten()
    .find(|v| v.is_object())?;
    let limit = spend_num(&row["limit"]).filter(|v| *v > 0.0)?;
    let used_pct_raw =
        spend_num(&row["usedPercent"]).or_else(|| spend_num(&row["used_percent"]));
    let rem_pct_raw =
        spend_num(&row["remainingPercent"]).or_else(|| spend_num(&row["remaining_percent"]));
    let used = spend_num(&row["used"]);
    let raw_pct = if let Some(p) = used_pct_raw {
        if !(0.0..=100.0).contains(&p) {
            return None;
        }
        p
    } else if let Some(r) = rem_pct_raw {
        if !(0.0..=100.0).contains(&r) {
            return None;
        }
        100.0 - r
    } else if let Some(u) = used {
        if u < 0.0 {
            return None;
        }
        ((u / limit) * 100.0).min(100.0)
    } else {
        return None;
    };
    let reset_raw = spend_num(&row["resetsAt"])
        .or_else(|| spend_num(&row["reset_at"]))
        .or_else(|| spend_num(&row["resets_at"]));
    let resets_at = reset_raw.filter(|r| *r > 0.0).and_then(|r| {
        let secs = if r > 1e12 { r / 1000.0 } else { r };
        iso_from_seconds(secs)
    });
    let reached = sc.is_some_and(|s| s["reached"] == true)
        || response["spendControlReached"] == true;
    Some(json!({
        "id": "spend-control",
        "label": "个人月度消费上限",
        "scope": "account",
        "windows": [{
            "id": "individual-limit",
            "label": "个人月度额度",
            "unit": "percent",
            "role": "other",
            "usedPercent": raw_pct,
            "resetsAt": resets_at,
            "availability": if reached { "unavailable" } else { "unknown" },
            "requiresEntitlement": true,
        }],
        "balances": [],
    }))
}

pub fn from_codex(
    response: &Value,
    fetched_at: &Value,
    plan: &Value,
) -> Result<Value, CodexProtocolError> {
    use CodexProtocolError::{Invalid, Limit};
    let limit_fields = ["rateLimits", "rateLimitsByLimitId"];
    if limit_fields.iter().all(|key| response.get(*key).is_none())
        || limit_fields
            .iter()
            .any(|key| !response[*key].is_null() && !response[*key].is_object())
    {
        return Err(Invalid);
    }
    let entries: Vec<_> = buckets(response)
        .into_iter()
        .filter(|(_, bucket)| !bucket.is_null())
        .collect();
    if entries.len() > 100
        || response["rateLimitsByLimitId"]
            .as_object()
            .is_some_and(|entries| entries.len() > 100)
    {
        return Err(Limit);
    }
    if response["rateLimitsByLimitId"]
        .as_object()
        .is_some_and(|buckets| buckets.values().any(Value::is_null))
        || entries.iter().any(|(id, bucket)| {
            !valid_identifier(id)
                || !bucket.is_object()
                || ["primary", "secondary", "credits"]
                    .iter()
                    .any(|role| !bucket[*role].is_null() && !bucket[*role].is_object())
        })
    {
        return Err(Invalid);
    }
    let legacy = project_quota(response, fetched_at);
    let mut pools = create_pools(&legacy["windows"]).ok_or(Invalid)?;
    let mut bucket_plan: Option<&str> = None;
    for (id, source) in entries {
        if bucket_plan.is_none() {
            bucket_plan = source["planType"].as_str().map(str::trim).filter(|s| !s.is_empty());
        }
        let pool = pools.entry(id).or_insert_with(|| {
            let id_value = json!(id);
            let name = if truthy(&source["limitName"]) {
                &source["limitName"]
            } else {
                &id_value
            };
            resource_pool(id, name)
        });
        for window in pool["windows"].as_array_mut().ok_or(Invalid)? {
            let meter = &source[window["role"].as_str().ok_or(Invalid)?];
            window["usedPercent"] = meter["usedPercent"].clone();
            window["durationMins"] = meter["windowDurationMins"].clone();
            if !meter["resetsAt"].is_null() && window["resetsAt"].is_null() {
                window["issues"] = json!(["INVALID_TIME"]);
            }
        }
        let credits = &source["credits"];
        if credits.is_object() {
            let availability = if credits["unlimited"] == true {
                "unlimited"
            } else if credits["hasCredits"] == false {
                "unavailable"
            } else if credits["hasCredits"] == true {
                "available"
            } else {
                "unknown"
            };
            pool["balances"].as_array_mut().ok_or(Invalid)?.push(json!({
                "id":"purchased-credits", "kind":"purchased", "unit":"credits",
                "remaining":credits["balance"], "availability":availability,
            }));
        }
    }
    if let Some(spend_pool) = spend_control_pool(response) {
        pools.entry("spend-control".to_owned()).or_insert(spend_pool);
    }
    fn non_empty(v: &Value) -> Option<&str> {
        v.as_str().map(str::trim).filter(|s| !s.is_empty())
    }
    let resolved_plan = if let Some(explicit) = non_empty(plan) {
        Value::String(explicit.to_owned())
    } else {
        normalize_plan_type(
            non_empty(&response["planType"])
                .or_else(|| non_empty(&response["plan_type"]))
                .or(bucket_plan),
        )
        .map(Value::String)
        .unwrap_or(Value::Null)
    };
    instant(fetched_at).ok_or(Invalid)?;
    project_codex(
        pools,
        fetched_at,
        &resolved_plan,
        "official-cli",
        &legacy["resetCredits"],
    )
    .ok_or(Invalid)
}

pub fn to_legacy(resources: &Value) -> Option<Value> {
    let pools = resources["pools"].as_array()?;
    let windows: Vec<_> = pools.iter().flat_map(|pool| {
        pool["windows"].as_array().into_iter().flatten().filter_map(move |window| {
            let role = window["role"].as_str()?;
            (window["unit"] == "percent" && ROLES.contains(&role)).then(|| {
                json!({"bucket":pool["id"], "name":pool["label"], "kind":role,
                    "usedPercent":window["usedPercent"], "remainingPercent":window["remainingPercent"],
                    "durationMins":window["durationMins"], "resetsAt":window["resetsAt"]})
            })
        })
    }).collect();
    Some(
        json!({"schemaVersion":"AccountQuotaV1", "fetchedAt":resources["fetchedAt"],
        "windows":windows, "resetCredits":resources["resetCredits"]}),
    )
}

pub fn restore_quota(raw: &Value, plan: &Value) -> Option<Value> {
    let resources = if raw["schemaVersion"] == "AccountQuotaV1" {
        let saved = project_cached_quota(raw)?;
        project_codex(
            create_pools(&saved["windows"])?,
            &saved["fetchedAt"],
            plan,
            "legacy-cache",
            &saved["resetCredits"],
        )?
    } else {
        project_resources(raw)?
    };
    (resources["provider"] == "codex").then_some(resources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d18_spend_control_plan_normalization_and_negative_rejection() {
        let fetched = json!("2026-11-24T08:00:00.000Z");
        let res = from_codex(
            &json!({
                "planType": "",
                "plan_type": "enterprise_cbp_usage-based",
                "rateLimits": {
                    "primary": { "usedPercent": 15, "windowDurationMins": 300, "resetsAt": 1893456000 }
                },
                "spendControl": {
                    "reached": true,
                    "individualLimit": { "used": 1000, "limit": 1000, "reset_at": 1893456000 }
                }
            }),
            &fetched,
            &Value::Null,
        )
        .expect("codex d18");
        assert_eq!(res["entitlement"]["plan"], "Enterprise");
        let sc = res["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "spend-control")
            .expect("spend-control pool");
        assert_eq!(sc["windows"][0]["usedPercent"], 100.0);
        assert_eq!(sc["windows"][0]["availability"], "unavailable");

        let neg = from_codex(
            &json!({
                "rateLimits": {
                    "primary": { "usedPercent": 10, "windowDurationMins": 300, "resetsAt": 1893456000 }
                },
                "spendControl": {
                    "individualLimit": { "used": -50, "limit": 1000 }
                }
            }),
            &fetched,
            &Value::Null,
        )
        .expect("negative spendControl rejected");
        assert!(neg["pools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["id"] != "spend-control"));
    }
}
