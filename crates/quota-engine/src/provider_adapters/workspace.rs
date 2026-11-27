use super::{
    fraction, percent, pool, scaled, scaled_amount, truthy, Draft, InvalidResponse, Parsed,
};
use crate::resource_contract::{amount, identifier};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(super) fn opencode_zen(raw: &Value) -> Parsed<'_> {
    let value = &raw["balanceMicroCents"];
    let negative = value.as_str().and_then(|text| text.strip_prefix('-'));
    let dollars = match negative {
        Some(unsigned) => usage_engine::amount::amount_str(unsigned)
            .and_then(|value| scaled_amount(&value, 8))
            .ok_or(InvalidResponse)?,
        None => scaled(value, 8)?,
    };
    let owed = negative.is_some() && dollars != "0";
    let mut balance =
        json!({"id":"balance", "kind":"purchased", "unit":"currency", "currency":"USD"});
    if owed {
        balance["label"] = json!("待结清金额（不是可用余额）");
        balance["used"] = json!(dollars);
        balance["availability"] = json!("unavailable");
    } else {
        balance["label"] = json!("预付按量余额");
        balance["remaining"] = json!(dollars);
    }
    Ok(Draft::new(
        vec![pool(
            "zen-payg",
            "Zen 按量余额 · 不含 Go 订阅或月预算",
            "workspace",
            vec![],
            vec![balance],
        )],
        true,
    ))
}

pub(super) fn opencode_go(raw: &Value) -> Parsed<'_> {
    let usage = &raw["usage"];
    if !usage.is_object() {
        return Err(InvalidResponse);
    }
    let mut windows = Vec::new();
    for (id, label, duration, cadence) in [
        ("rolling", "滚动窗口", Some(300), "rolling"),
        ("weekly", "每周窗口", Some(10080), "calendar"),
        ("monthly", "每月窗口", None, "calendar"),
    ] {
        let meter = &usage[id];
        if meter.is_null() {
            continue;
        }
        let used_percent = percent(&meter["percent"])?;
        let availability = match meter["status"].as_str() {
            Some("ok") => "unknown",
            Some("rate-limited") => "unavailable",
            _ => return Err(InvalidResponse),
        };
        windows.push(
            json!({"id":id, "label":label, "durationMins":duration, "cadence":cadence,
            "unit":"percent", "usedPercent":used_percent, "availability":availability,
            "resetsAt":meter["resetsAt"]}),
        );
    }
    Ok(Draft::new(
        vec![pool(
            "go",
            "Go 订阅窗口 · 不含按量余额",
            "unknown",
            windows,
            vec![],
        )],
        false,
    ))
}

pub(super) fn opencode_web(raw: &Value) -> Parsed<'_> {
    let access = &raw["access"];
    let meters = &access["meters"];
    if !meters.is_object() {
        return Err(InvalidResponse);
    }
    let mut windows = Vec::new();
    for (id, duration) in [
        ("fiveHour", Some(300)),
        ("week", Some(10080)),
        ("month", None),
    ] {
        let meter = &meters[id];
        if meter.is_null() {
            continue;
        }
        let resets_at = if truthy(&meter["resetsAt"]) {
            &meter["resetsAt"]
        } else if id == "month" {
            &access["endsAt"]
        } else {
            &Value::Null
        };
        let used = amount(&meter["usedMicroCents"]).ok_or(InvalidResponse)?;
        let total = amount(&meter["limitMicroCents"]).ok_or(InvalidResponse)?;
        windows.push(json!({"id":id, "unit":"currency", "currency":"USD",
            "total":scaled_amount(&total, 8),
            "used":scaled_amount(&used, 8), "remainingMode":"total-minus-used",
            "durationMins":duration, "resetsAt":resets_at}));
    }
    Ok(Draft::new(
        vec![pool(
            "console-go",
            "所选工作区 Go 订阅约束",
            "workspace",
            windows,
            vec![],
        )],
        true,
    ))
}

fn cursor_reset_iso(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.len() >= 10 && trimmed.len() <= 16 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
            let n = trimmed.parse::<i64>().ok()?;
            let ms = if trimmed.len() <= 10 { n * 1000 } else { n };
            return Some(usage_engine::time::iso_from_ms(ms));
        }
        return usage_engine::time::parse_iso(trimmed).map(|_| trimmed.to_owned());
    }
    if let Some(n) = value.as_f64().filter(|n| n.is_finite() && *n > 0.0) {
        let ms = if n < 1e11 { (n * 1000.0) as i64 } else { n as i64 };
        return Some(usage_engine::time::iso_from_ms(ms));
    }
    if let Some(obj) = value.as_object() {
        let secs = obj.get("seconds").and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })?;
        if secs <= 0 {
            return None;
        }
        let nanos = obj
            .get("nanos")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            .clamp(0, 999_999_999);
        return Some(usage_engine::time::iso_from_ms(secs * 1000 + nanos / 1_000_000));
    }
    None
}

fn cursor_usage_period(value: &Value) -> &'static str {
    if matches!(
        value.as_str(),
        Some("USAGE_PERIOD_TYPE_WEEKLY" | "INCLUDED_USAGE_PERIOD_WEEKLY" | "weekly")
    ) || value.as_i64() == Some(2)
    {
        "weekly"
    } else if matches!(
        value.as_str(),
        Some("USAGE_PERIOD_TYPE_MONTHLY" | "INCLUDED_USAGE_PERIOD_MONTHLY" | "monthly")
    ) || value.as_i64() == Some(1)
    {
        "monthly"
    } else {
        "unknown"
    }
}

pub(super) fn cursor(raw: &Value) -> Parsed<'_> {
    let individual = &raw["individualUsage"];
    let plan = &individual["plan"];
    let period_plan = &raw["_periodUsage"]["planUsage"];
    let plan_info = &raw["_planInfo"]["planInfo"];
    let prepaid = &raw["_prepaid"];
    let grok_config = &raw["_grokCredits"]["config"];
    let is_merged = raw["_planInfo"]["isMerged"] == true
        || grok_config["isUnifiedBillingUser"] == true;
    let resets_at = cursor_reset_iso(&plan_info["includedUsageResetsAt"])
        .or_else(|| cursor_reset_iso(&raw["_periodUsage"]["billingCycleEnd"]))
        .or_else(|| cursor_reset_iso(&raw["billingCycleEnd"]))
        .map(Value::String)
        .unwrap_or(Value::Null);
    let mut pools = Vec::new();
    let mut has_unified_pool = false;

    if grok_config.is_object() && !grok_config["creditUsagePercent"].is_null() {
        if let Ok(used_pct) = percent(&grok_config["creditUsagePercent"]) {
            let period_val = if !grok_config["currentPeriod"]["type"].is_null() {
                &grok_config["currentPeriod"]["type"]
            } else {
                &plan_info["includedUsagePeriod"]
            };
            let period = cursor_usage_period(period_val);
            let unified_reset = cursor_reset_iso(&grok_config["currentPeriod"]["end"])
                .map(Value::String)
                .unwrap_or_else(|| resets_at.clone());
            let (win_label, cadence, duration_mins) = match period {
                "weekly" => ("每周统一额度", "rolling", Some(10080)),
                "monthly" => ("每月统一额度", "calendar", None),
                _ => ("套餐统一额度", "unknown", None),
            };
            pools.push(pool(
                "unified-included",
                "统一套餐额度 · Cursor / Grok / Grok Bot",
                "account",
                vec![json!({
                    "id": "included",
                    "label": win_label,
                    "unit": "percent",
                    "usedPercent": used_pct,
                    "cadence": cadence,
                    "durationMins": duration_mins,
                    "resetsAt": unified_reset
                })],
                vec![],
            ));
            has_unified_pool = true;
        }
    }

    let raw_avail = if !prepaid["availableCents"].is_null() {
        &prepaid["availableCents"]
    } else {
        &grok_config["prepaidBalance"]["val"]
    };
    let is_prepaid_mode = prepaid["billingMode"] == "PREPAID_BILLING_MODE_PREPAID"
        || prepaid["billingMode"].as_i64() == Some(2)
        || !grok_config["prepaidBalance"]["val"].is_null();
    if !raw_avail.is_null() {
        if let Ok(remaining) = scaled(raw_avail, 2) {
            let used_month = (!prepaid["spentThisMonthCents"].is_null())
                .then(|| scaled(&prepaid["spentThisMonthCents"], 2).ok())
                .flatten();
            let has_nonzero_remaining = remaining.parse::<f64>().ok().is_some_and(|v| v > 0.0);
            let has_nonzero_spent = used_month
                .as_deref()
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|v| v > 0.0);
            if is_prepaid_mode || has_nonzero_remaining || has_nonzero_spent {
                let mut bal = json!({
                    "id": "prepaid",
                    "label": "可用预付余额",
                    "kind": "purchased",
                    "unit": "currency",
                    "currency": "USD",
                    "remaining": remaining
                });
                if has_nonzero_spent {
                    if let Some(u) = used_month {
                        bal["used"] = json!(u);
                    }
                }
                pools.push(pool(
                    "prepaid-credits",
                    "按量预付余额 · 第三方模型",
                    "account",
                    vec![],
                    vec![bal],
                ));
            }
        }
    }

    if !has_unified_pool {
        let auto_label = if is_merged {
            "Cursor / Grok / Composer"
        } else {
            "Auto / Composer"
        };
        let pick_pct = |field: &str| -> &Value {
            let from_period = &period_plan[field];
            let from_legacy = &plan[field];
            if from_period.as_f64().is_some_and(|v| v > 0.0) || from_legacy.is_null() {
                from_period
            } else {
                from_legacy
            }
        };
        for (id, field, label) in [
            ("auto", "autoPercentUsed", auto_label),
            ("api", "apiPercentUsed", "其他模型额度"),
            (
                "reported-total",
                "totalPercentUsed",
                "套餐总用量（不可与分项相加）",
            ),
        ] {
            let used = pick_pct(field);
            if !used.is_null() {
                pools.push(pool(
                    id,
                    label,
                    "account",
                    vec![json!({"id":"reported", "unit":"percent",
                    "usedPercent":percent(used)?, "resetsAt":resets_at})],
                    vec![],
                ));
            }
        }
    }

    let mut budget_entries: Vec<(&str, &Value, &str, &str)> = Vec::new();
    if !has_unified_pool {
        budget_entries.push(("plan-budget", plan, "account", "套餐金额额度（历史口径）"));
    }
    budget_entries.extend([
        (
            "personal-cap",
            &individual["overall"],
            "account",
            "个人消费上限",
        ),
        (
            "team-pool",
            &raw["teamUsage"]["pooled"],
            "workspace",
            "团队共享额度（不可与个人相加）",
        ),
        (
            "on-demand",
            &individual["onDemand"],
            "account",
            "按需消费上限 · 非预付余额",
        ),
        (
            "team-on-demand",
            &raw["teamUsage"]["onDemand"],
            "workspace",
            "团队按需消费上限 · 非预付余额",
        ),
    ]);

    for (id, meter, scope, label) in budget_entries {
        if meter["used"].is_null() && meter["limit"].is_null() {
            continue;
        }
        if (id == "on-demand" || id == "team-on-demand") && meter["enabled"] == false {
            continue;
        }
        let cents = |key| {
            meter
                .get(key)
                .filter(|value| !value.is_null())
                .map(|value| scaled(value, 2))
                .transpose()
        };
        let used = cents("used")?;
        let total = cents("limit")?;
        if total.is_none()
            && used
                .as_deref()
                .is_none_or(|value| value.parse::<f64>().ok() == Some(0.0))
        {
            continue;
        }
        pools.push(pool(
            id,
            label,
            scope,
            vec![json!({"id":"budget", "label":label, "unit":"currency",
            "currency":"USD", "total":total, "used":used,
            "remainingMode":"total-minus-used", "resetsAt":resets_at})],
            vec![],
        ));
    }
    let resolved_plan = plan_info["planName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!(s))
        .or_else(|| raw.get("membershipType").cloned());
    Ok(Draft {
        plan: resolved_plan,
        ..Draft::new(pools, true)
    })
}

pub(super) fn gemini_code_assist(raw: &Value) -> Parsed<'_> {
    let mut pools = Vec::new();
    let mut ids = BTreeSet::new();
    for bucket in super::list(&raw["buckets"], 100)? {
        let model = identifier(&bucket["modelId"]).ok_or(InvalidResponse)?;
        let token_type = bucket["tokenType"]
            .as_str()
            .filter(|value| value.encode_utf16().count() <= 80)
            .ok_or(InvalidResponse)?;
        let mut digest = Sha256::new();
        digest.update(model);
        digest.update([0]);
        digest.update(token_type);
        let hash = format!("{:x}", digest.finalize());
        let id = &hash[..32];
        if !ids.insert(id.to_owned()) {
            return Err(InvalidResponse);
        }
        let mut windows = Vec::new();
        if let Some(remaining) = bucket.get("remainingFraction") {
            windows.push(json!({"id":"fraction", "label":"该模型额度比例", "unit":"percent",
                "usedPercent":(1.0 - fraction(remaining)?) * 100.0, "resetsAt":bucket["resetTime"]}));
        }
        if let Some(remaining) = bucket.get("remainingAmount") {
            amount(remaining).ok_or(InvalidResponse)?;
            let unit = match token_type {
                "REQUESTS" => "requests",
                "TOKENS" => "tokens",
                _ => "unknown",
            };
            windows.push(
                json!({"id":"amount", "label":"同一约束余量 · 不与比例相加", "unit":unit,
                "remaining":remaining, "resetsAt":bucket["resetTime"]}),
            );
        }
        let mut resource = pool(
            id,
            &format!("{model} · {token_type}"),
            "project",
            windows,
            vec![],
        );
        resource["modelIds"] = json!([model]);
        pools.push(resource);
    }
    Ok(Draft::new(pools, false))
}
