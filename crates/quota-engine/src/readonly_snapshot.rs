//! Pure read-only, zero-credential reader for persisted `quota-accounts.json` snapshots.
//!
//! Designed specifically for headless MCP / CLI / diagnostics readers:
//! - Never writes, mutates, or quarantines `quota-accounts.json`.
//! - Explicitly drops `sealedCredential` and strips any secret-looking keys recursively.
//! - Extracts normalized quota windows, lowest remaining percentage, credit balances,
//!   and low-quota / provider-error alerts.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::Path;

const MAX_QUOTA_SNAPSHOT_BYTES: u64 = 8 * 1024 * 1024;
const LOW_QUOTA_THRESHOLD_PCT: f64 = 20.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindowSummary {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaAccountPublicSummary {
    pub id: String,
    pub provider: String,
    pub alias: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_refresh_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lowest_remaining_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_text: Option<String>,
    pub windows: Vec<QuotaWindowSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaAlertItem {
    pub account_id: String,
    pub provider: String,
    pub alias: String,
    pub kind: String, // "low_quota" | "provider_error"
    pub severity: String, // "p0" | "p1"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaReadonlyOverview {
    pub available: bool,
    pub account_count: usize,
    pub healthy_count: usize,
    pub error_count: usize,
    pub low_quota_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lowest_remaining_pct: Option<f64>,
    pub accounts: Vec<QuotaAccountPublicSummary>,
    pub alerts: Vec<QuotaAlertItem>,
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("credential")
        || lower.contains("secret")
        || lower.contains("cookie")
        || lower.contains("password")
        || lower == "token"
        || lower.ends_with("_token")
        || lower.ends_with("token")
        || lower == "authorization"
        || lower.contains("apikey")
        || lower.contains("api_key")
}

fn strip_secrets(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut clean = Map::new();
            for (k, v) in map {
                if is_secret_key(k) {
                    continue;
                }
                clean.insert(k.clone(), strip_secrets(v));
            }
            Value::Object(clean)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(strip_secrets).collect()),
        other => other.clone(),
    }
}

fn num_field(obj: &Map<String, Value>, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(v) = obj.get(*k) {
            if let Some(n) = v.as_f64() {
                if n.is_finite() {
                    return Some(n);
                }
            } else if let Some(s) = v.as_str() {
                if let Ok(n) = s.trim().parse::<f64>() {
                    if n.is_finite() {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

fn str_field(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(Value::as_str).map(str::trim) {
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

fn extract_window(obj: &Map<String, Value>, fallback_label: &str) -> Option<QuotaWindowSummary> {
    let used_pct = num_field(obj, &["usedPct", "usedPercent", "used_pct", "used_percent", "utilization"]);
    let rem_pct = num_field(obj, &["remainingPct", "remainingPercent", "remaining_pct", "remaining_percent", "leftPct"])
        .or_else(|| used_pct.map(|u| (100.0 - u).clamp(0.0, 100.0)));
    if rem_pct.is_none() && used_pct.is_none() {
        return None;
    }
    let label = str_field(obj, &["label", "name", "title", "window", "model", "id"])
        .unwrap_or_else(|| fallback_label.to_owned());
    let reset_at = str_field(obj, &["resetAt", "resetsAt", "reset_at", "resets_at", "resetTime"]);
    Some(QuotaWindowSummary {
        label,
        remaining_pct: rem_pct.map(|v| (v * 10.0).round() / 10.0),
        used_pct: used_pct.map(|v| (v * 10.0).round() / 10.0),
        reset_at,
    })
}

fn extract_balance_entry(obj: &Map<String, Value>) -> Option<String> {
    if obj.get("availability").and_then(Value::as_str) == Some("unavailable") {
        return None;
    }
    let rem = num_field(obj, &["remaining", "available", "balance", "amount", "usd"])?;
    let unit_raw = str_field(obj, &["unit"]).unwrap_or_default();
    let currency = str_field(obj, &["currency"]);
    if unit_raw == "currency" {
        let cur = currency.unwrap_or_else(|| "USD".to_owned());
        return Some(format!("{rem:.2} {cur}"));
    }
    let unit = if !unit_raw.is_empty() {
        unit_raw
    } else {
        currency.unwrap_or_else(|| "积分".to_owned())
    };
    if rem.fract().abs() < 1e-6 {
        Some(format!("{:.0} {unit}", rem))
    } else {
        Some(format!("{rem:.2} {unit}"))
    }
}

fn extract_windows_and_balance(quota: &Value) -> (Vec<QuotaWindowSummary>, Option<String>) {
    let clean = strip_secrets(quota);
    let mut windows = Vec::new();
    let mut balances: Vec<String> = Vec::new();

    if let Some(obj) = clean.as_object() {
        // Primary contract: AccountQuotaV2 (`pools[*].windows[*]` & `pools[*].balances[*]`).
        if let Some(pools) = obj.get("pools").and_then(Value::as_array) {
            let multi_pool = pools.len() > 1;
            for (p_idx, pool) in pools.iter().enumerate() {
                let Some(pool_obj) = pool.as_object() else {
                    continue;
                };
                let pool_label = str_field(pool_obj, &["label", "id"])
                    .unwrap_or_else(|| format!("池 #{}", p_idx + 1));
                if let Some(pool_wins) = pool_obj.get("windows").and_then(Value::as_array) {
                    for (w_idx, item) in pool_wins.iter().enumerate() {
                        let Some(item_obj) = item.as_object() else {
                            continue;
                        };
                        if item_obj.get("availability").and_then(Value::as_str) == Some("unavailable")
                            && num_field(item_obj, &["usedPercent", "remainingPercent", "usedPct", "remainingPct"]).is_none()
                        {
                            continue;
                        }
                        let fallback = format!("{pool_label} #{}", w_idx + 1);
                        if let Some(mut w) = extract_window(item_obj, &fallback) {
                            if multi_pool && !w.label.contains(&pool_label) && !pool_label.is_empty() {
                                w.label = format!("{pool_label} · {}", w.label);
                            }
                            windows.push(w);
                        }
                    }
                }
                if let Some(pool_bals) = pool_obj.get("balances").and_then(Value::as_array) {
                    for item in pool_bals {
                        if let Some(item_obj) = item.as_object() {
                            if let Some(text) = extract_balance_entry(item_obj) {
                                balances.push(text);
                            }
                        }
                    }
                }
            }
        }

        // Legacy/flat fallback (`windows`, `quotas`, `limits`, `buckets`, `models`).
        if windows.is_empty() {
            for arr_key in ["windows", "quotas", "limits", "buckets", "models"] {
                if let Some(arr) = obj.get(arr_key).and_then(Value::as_array) {
                    for (i, item) in arr.iter().enumerate() {
                        if let Some(item_obj) = item.as_object() {
                            if let Some(w) = extract_window(item_obj, &format!("{arr_key} #{}", i + 1)) {
                                windows.push(w);
                            }
                        }
                    }
                }
            }
        }
        if windows.is_empty() {
            if let Some(w) = extract_window(obj, "主额度窗口") {
                windows.push(w);
            }
        }
        if balances.is_empty() {
            if let Some(bal) = obj.get("balance").or_else(|| obj.get("credits")) {
                if let Some(n) = bal.as_f64() {
                    let unit = str_field(obj, &["currency", "unit"]).unwrap_or_else(|| "积分".to_owned());
                    balances.push(format!("{n:.2} {unit}"));
                } else if let Some(bobj) = bal.as_object() {
                    if let Some(text) = extract_balance_entry(bobj) {
                        balances.push(text);
                    }
                }
            }
        }
    }

    let balance_text = if balances.is_empty() {
        None
    } else {
        Some(balances.into_iter().take(3).collect::<Vec<_>>().join(" · "))
    };
    (windows, balance_text)
}

/// Reads `<quota_dir>/quota-accounts.json` purely read-only with strict credential stripping.
pub fn read_quota_overview_readonly(quota_dir: &Path) -> QuotaReadonlyOverview {
    let file = quota_dir.join("quota-accounts.json");
    let Ok(meta) = fs::symlink_metadata(&file) else {
        return QuotaReadonlyOverview::default();
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_QUOTA_SNAPSHOT_BYTES {
        return QuotaReadonlyOverview::default();
    }
    let Ok(raw) = fs::read(&file) else {
        return QuotaReadonlyOverview::default();
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&raw) else {
        return QuotaReadonlyOverview::default();
    };
    let Some(rows) = parsed.get("accounts").and_then(Value::as_array) else {
        return QuotaReadonlyOverview::default();
    };

    let mut accounts = Vec::new();
    let mut alerts = Vec::new();
    let mut healthy_count = 0usize;
    let mut error_count = 0usize;
    let mut low_quota_count = 0usize;
    let mut global_lowest: Option<f64> = None;

    for row in rows {
        let Some(obj) = row.as_object() else {
            continue;
        };
        let id = str_field(obj, &["id"]).unwrap_or_default();
        let provider = str_field(obj, &["provider"]).unwrap_or_else(|| "unknown".to_owned());
        let alias = str_field(obj, &["alias"]).unwrap_or_else(|| provider.clone());
        let plan = str_field(obj, &["plan"]).or_else(|| {
            obj.get("quota")
                .and_then(|q| q.pointer("/entitlement/plan"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        });
        let error_code = str_field(obj, &["errorCode", "error_code"]);
        let last_attempt = str_field(obj, &["lastAttempt", "last_attempt"]);
        let next_refresh_at = str_field(obj, &["nextRefreshAt", "next_refresh_at"]);

        let (windows, balance_text) = match obj.get("quota") {
            Some(q) if !q.is_null() => extract_windows_and_balance(q),
            _ => (Vec::new(), None),
        };
        let lowest_remaining_pct = windows
            .iter()
            .filter_map(|w| w.remaining_pct)
            .reduce(f64::min);

        if let Some(pct) = lowest_remaining_pct {
            global_lowest = Some(global_lowest.map_or(pct, |g| g.min(pct)));
        }

        if let Some(ref code) = error_code {
            error_count += 1;
            alerts.push(QuotaAlertItem {
                account_id: id.clone(),
                provider: provider.clone(),
                alias: alias.clone(),
                kind: "provider_error".to_owned(),
                severity: "p1".to_owned(),
                remaining_pct: lowest_remaining_pct,
                error_code: Some(code.clone()),
                summary: format!("{provider}（{alias}）额度采集报错：{code}"),
            });
        } else {
            healthy_count += 1;
        }

        if let Some(pct) = lowest_remaining_pct {
            if pct < LOW_QUOTA_THRESHOLD_PCT {
                low_quota_count += 1;
                alerts.push(QuotaAlertItem {
                    account_id: id.clone(),
                    provider: provider.clone(),
                    alias: alias.clone(),
                    kind: "low_quota".to_owned(),
                    severity: if pct < 5.0 { "p0".to_owned() } else { "p1".to_owned() },
                    remaining_pct: Some(pct),
                    error_code: None,
                    summary: format!("{provider}（{alias}）最低额度窗口仅剩 {pct:.1}%"),
                });
            }
        }

        accounts.push(QuotaAccountPublicSummary {
            id,
            provider,
            alias,
            plan,
            error_code,
            last_attempt,
            next_refresh_at,
            lowest_remaining_pct,
            balance_text,
            windows,
        });
    }

    QuotaReadonlyOverview {
        available: true,
        account_count: accounts.len(),
        healthy_count,
        error_count,
        low_quota_count,
        lowest_remaining_pct: global_lowest,
        accounts,
        alerts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn readonly_quota_overview_strips_credentials_and_emits_low_and_error_alerts() {
        let dir = std::env::temp_dir().join(format!(
            "helm-quota-ro-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let sample = serde_json::json!({
            "schemaVersion": "QuotaAccountsV1",
            "experimentalEnabled": false,
            "accounts": [
                {
                    "id": "acc-1",
                    "provider": "antigravity",
                    "alias": "账号 2",
                    "plan": "Pro",
                    "sealedCredential": "SUPER_SECRET_BYTES_DO_NOT_LEAK",
                    "quota": {
                        "accessToken": "gho_NEVER_LEAK",
                        "windows": [
                            { "label": "Gemini 每周", "remainingPct": 14.2, "resetAt": "2026-12-27T10:53:00Z" }
                        ]
                    }
                },
                {
                    "id": "acc-2",
                    "provider": "codex",
                    "alias": "Codex 主号",
                    "errorCode": "AUTH_401"
                }
            ]
        });
        fs::write(dir.join("quota-accounts.json"), serde_json::to_vec(&sample).unwrap()).unwrap();

        let ov = read_quota_overview_readonly(&dir);
        assert!(ov.available);
        assert_eq!(ov.account_count, 2);
        assert_eq!(ov.low_quota_count, 1);
        assert_eq!(ov.error_count, 1);
        assert_eq!(ov.lowest_remaining_pct, Some(14.2));
        assert_eq!(ov.alerts.len(), 2);

        let serialized = serde_json::to_string(&ov).unwrap();
        assert!(!serialized.contains("SUPER_SECRET"));
        assert!(!serialized.contains("gho_NEVER_LEAK"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_quota_overview_parses_real_account_quota_v2_pools_windows_and_string_balances() {
        let dir = std::env::temp_dir().join(format!(
            "helm-quota-ro-v2-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        let projected = crate::resource_contract::project_resources(&serde_json::json!({
            "schemaVersion": "AccountQuotaV2",
            "provider": "codex",
            "fetchedAt": "2026-12-26T12:00:00Z",
            "incomplete": false,
            "provenance": { "kind": "official-cli", "version": "1.0" },
            "entitlement": { "plan": "Pro", "state": "active" },
            "pools": [
                {
                    "id": "primary-pool",
                    "label": "Codex 主池",
                    "scope": "account",
                    "windows": [
                        {
                            "id": "w-5h",
                            "label": "5 小时窗口",
                            "unit": "percent",
                            "usedPercent": 87.5,
                            "availability": "available",
                            "role": "primary",
                            "cadence": "rolling",
                            "durationMins": 300,
                            "resetsAt": "2026-12-26T17:00:00Z"
                        }
                    ],
                    "balances": [
                        {
                            "id": "b-usd",
                            "label": "可用余额",
                            "unit": "currency",
                            "currency": "USD",
                            "remaining": "42.50",
                            "availability": "available",
                            "kind": "purchased"
                        }
                    ]
                }
            ]
        }))
        .expect("project_resources must accept real AccountQuotaV2 payload");

        let sample = serde_json::json!({
            "schemaVersion": "QuotaAccountsV1",
            "experimentalEnabled": false,
            "accounts": [{
                "id": "acc-v2",
                "provider": "codex",
                "alias": "Codex 生产号",
                "sealedCredential": "DPAPI_TOP_SECRET_V2",
                "quota": projected
            }]
        });
        fs::write(dir.join("quota-accounts.json"), serde_json::to_vec(&sample).unwrap()).unwrap();

        let ov = read_quota_overview_readonly(&dir);
        assert!(ov.available);
        assert_eq!(ov.account_count, 1);
        assert_eq!(ov.low_quota_count, 1);
        assert_eq!(ov.lowest_remaining_pct, Some(12.5));
        assert_eq!(ov.accounts[0].plan.as_deref(), Some("Pro"));
        assert_eq!(ov.accounts[0].balance_text.as_deref(), Some("42.50 USD"));
        assert_eq!(ov.accounts[0].windows.len(), 1);
        assert_eq!(ov.accounts[0].windows[0].label, "5 小时窗口");
        assert_eq!(ov.accounts[0].windows[0].remaining_pct, Some(12.5));
        assert_eq!(ov.alerts.len(), 1);
        assert_eq!(ov.alerts[0].severity, "p1");

        let serialized = serde_json::to_string(&ov).unwrap();
        assert!(!serialized.contains("DPAPI_TOP_SECRET_V2"));
        let _ = fs::remove_dir_all(&dir);
    }
}
