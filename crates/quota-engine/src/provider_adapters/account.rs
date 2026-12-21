use super::{
    epoch_date, fraction, is_number, list, percent, pool, scaled, string_or, truthy, AdapterError,
    Draft, InvalidResponse, Parsed,
};
use crate::resource_contract::{amount, instant, javascript_iso};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn sanitize_scope_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-') {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out
}

pub(super) fn claude(raw: &Value) -> Parsed<'_> {
    let mut pools = Vec::new();
    for (id, label, duration) in [
        ("five_hour", "5 小时订阅窗口", 300),
        ("seven_day", "7 天订阅窗口", 10080),
        ("seven_day_sonnet", "Sonnet 周窗口", 10080),
        ("seven_day_opus", "Opus 周窗口", 10080),
        ("seven_day_oauth_apps", "OAuth Apps 周窗口", 10080),
    ] {
        let meter = &raw[id];
        if !meter.is_null() {
            if !meter.is_object() {
                return Err(InvalidResponse);
            }
            if meter["utilization"].is_null() {
                continue;
            }
            let window = json!({"id":"window", "unit":"percent", "durationMins":duration,
                "usedPercent":percent(&meter["utilization"])?, "resetsAt":meter["resets_at"]});
            pools.push(pool(id, label, "account", vec![window], vec![]));
        }
    }
    for key in [
        "seven_day_routines",
        "seven_day_claude_routines",
        "claude_routines",
        "routines",
        "routine",
        "seven_day_cowork",
        "cowork",
    ] {
        let meter = &raw[key];
        if meter.is_null() {
            continue;
        }
        if !meter.is_object() {
            return Err(InvalidResponse);
        }
        if meter["utilization"].is_null() {
            continue;
        }
        let window = json!({"id":"window", "unit":"percent", "durationMins":10080,
            "usedPercent":percent(&meter["utilization"])?, "resetsAt":meter["resets_at"]});
        pools.push(pool(
            "seven_day_routines",
            "Routines 周窗口",
            "account",
            vec![window],
            vec![],
        ));
        break;
    }
    if let Some(extra) = raw.get("extra_usage").filter(|v| v.is_object()) {
        if extra["is_enabled"] == true {
            let used = extra
                .get("used_credits")
                .filter(|v| !v.is_null())
                .and_then(|v| scaled(v, 2).ok());
            let total = extra
                .get("monthly_limit")
                .filter(|v| !v.is_null())
                .and_then(|v| scaled(v, 2).ok());
            if let (Some(used), Some(total)) = (used, total) {
                let currency = extra["currency"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()))
                    .unwrap_or("USD");
                pools.push(pool(
                    "extra-usage",
                    "额外用量上限",
                    "account",
                    vec![json!({
                        "id": "monthly-cap",
                        "label": "月度上限",
                        "unit": "currency",
                        "currency": currency,
                        "total": total,
                        "used": used,
                        "remainingMode": "total-minus-used",
                        "resetsAt": Value::Null
                    })],
                    vec![],
                ));
            }
        }
    }
    if let Some(limits) = raw.get("limits").and_then(Value::as_array) {
        let mut seen_scoped = BTreeSet::new();
        for row in limits {
            if !row.is_object() || row["kind"].as_str() != Some("weekly_scoped") {
                continue;
            }
            let Some(display) = row["scope"]["model"]["display_name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let slug = row["scope"]["model"]["slug"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if slug == "all-models" || slug == "all" {
                continue;
            }
            let Ok(used) = percent(&row["percent"]) else {
                continue;
            };
            let suffix = if slug.is_empty() {
                sanitize_scope_slug(display)
            } else {
                slug
            };
            let id = format!("weekly-scoped-{suffix}");
            if !seen_scoped.insert(id.clone()) {
                continue;
            }
            let window = json!({"id":"window", "unit":"percent", "durationMins":10080,
                "usedPercent":used, "resetsAt":row["resets_at"]});
            pools.push(pool(
                &id,
                &format!("周窗口 · {display}"),
                "account",
                vec![window],
                vec![],
            ));
        }
    }
    Ok(Draft::new(pools, true))
}

pub(super) fn deepseek_api(raw: &Value) -> Parsed<'_> {
    let available = raw["is_available"].as_bool().ok_or(InvalidResponse)?;
    let entries = list(&raw["balance_infos"], 10)?;
    if entries.is_empty() {
        return Err(InvalidResponse);
    }
    let mut pools = Vec::new();
    let mut currencies = BTreeSet::new();
    for entry in entries {
        let currency = supported_currency(&entry["currency"])?;
        if !currencies.insert(currency) || amount(&entry["total_balance"]).is_none() {
            return Err(InvalidResponse);
        }
        // DeepSeek returns `is_available: false` when balance is 0.00 (meaning no funds to call API),
        // NOT because the service is down. Leave availability as "unknown" when total_balance == 0 so
        // resource_state classifies it as "exhausted" (余额已用尽) rather than "unavailable" (服务不可用).
        let zero_total = amount(&entry["total_balance"])
            .as_deref()
            .and_then(|val| usage_engine::amount::compare(val, "0"))
            == Some(0);
        let availability = if available {
            "available"
        } else if zero_total {
            "unknown"
        } else {
            "unavailable"
        };
        let mut balances = Vec::new();
        for (id, label, key, kind) in [
            ("total", "总可用余额", "total_balance", "unknown"),
            (
                "granted",
                "未到期赠送余额（总额组成）",
                "granted_balance",
                "promotional",
            ),
            (
                "topup",
                "充值余额（总额组成）",
                "topped_up_balance",
                "purchased",
            ),
        ] {
            if let Some(value) = entry.get(key) {
                amount(value).ok_or(InvalidResponse)?;
                balances.push(
                    json!({"id":id, "label":label, "kind":kind, "unit":"currency",
                    "currency":currency, "remaining":value, "availability":availability}),
                );
            }
        }
        pools.push(pool(
            currency,
            &format!("{currency} · 总额与组成不可相加"),
            "account",
            vec![],
            balances,
        ));
    }
    Ok(Draft::new(pools, false))
}

fn supported_currency(value: &Value) -> Result<&str, AdapterError> {
    value
        .as_str()
        .filter(|currency| matches!(*currency, "CNY" | "USD"))
        .ok_or(InvalidResponse)
}

pub(super) fn deepseek_web(raw: &Value) -> Parsed<'_> {
    let data = &raw["data"];
    if !is_number(&raw["code"], 0.0) || !is_number(&data["biz_code"], 0.0) {
        return Err(InvalidResponse);
    }
    let mut pools = Vec::new();
    for (field, kind, label) in [
        ("normal_wallets", "purchased", "充值钱包"),
        ("bonus_wallets", "promotional", "赠送钱包"),
    ] {
        for (index, wallet) in list(&data["biz_data"][field], 100)?.iter().enumerate() {
            let currency = supported_currency(&wallet["currency"])?;
            amount(&wallet["balance"]).ok_or(InvalidResponse)?;
            let balance = json!({"id":"balance", "kind":kind, "unit":"currency",
                "currency":currency, "remaining":wallet["balance"]});
            pools.push(pool(
                &format!("{field}-{index}"),
                &format!("{label} · {currency}"),
                "account",
                vec![],
                vec![balance],
            ));
        }
    }
    Ok(Draft::new(pools, true))
}

pub(super) fn gemini(raw: &Value) -> Parsed<'_> {
    let viewer = list(raw, 100)?
        .iter()
        .find_map(|item| item["data"].get("viewer"))
        .ok_or(InvalidResponse)?;
    if viewer.is_null() {
        return Err(AdapterError::AuthRequired);
    }
    let meters = list(&viewer["rpcs"]["getUsageInfo"]["pools"], 100)?;
    let mut pools = Vec::new();
    for (id, duration, label) in [
        ("GXU_FIVE_HOURLY", 300, "Gemini app · 5 小时"),
        ("GXU_WEEKLY", 10080, "Gemini app · 每周"),
    ] {
        if let Some(meter) = meters.iter().find(|item| item["poolType"] == id) {
            let window = json!({"id":"window", "unit":"percent", "durationMins":duration,
                "usedPercent":fraction(&meter["percentageUsed"])? * 100.0,
                "resetsAt":meter["gxu"]["windowRefreshesAt"]});
            pools.push(pool(id, label, "account", vec![window], vec![]));
        }
    }
    Ok(Draft::new(pools, true))
}

pub(super) fn zai(raw: &Value) -> Parsed<'_> {
    let code = &raw["code"];
    if is_number(code, 401.0) {
        return Err(AdapterError::AuthRequired);
    }
    if is_number(code, 403.0) {
        return Err(AdapterError::AccessDenied);
    }
    if raw["success"] == false
        || (raw.get("code").is_some() && !(is_number(code, 200.0) || is_number(code, 0.0)))
        || !raw["data"].is_object()
    {
        return Err(InvalidResponse);
    }
    let plan = raw["data"]
        .get("planName")
        .filter(|value| value.is_string())
        .or_else(|| raw["data"].get("level").filter(|value| value.is_string()))
        .cloned();
    let mut pools = Vec::new();
    let mut incomplete = false;
    let mut structured: Vec<(&'static str, &str, Value)> = Vec::new();
    for (index, meter) in list(&raw["data"]["limits"], 100)?.iter().enumerate() {
        if !meter.is_object() {
            return Err(InvalidResponse);
        }
        let Some(kind @ ("TOKENS_LIMIT" | "CREDIT_LIMIT" | "TIME_LIMIT")) = meter["type"].as_str()
        else {
            incomplete = true;
            continue;
        };
        let used_percent = percent(&meter["percentage"])?;
        let resets_at = meter["nextResetTime"].as_f64().and_then(epoch_date);
        if !meter["unit"].is_null() || !meter["number"].is_null() {
            let slot = if is_number(&meter["unit"], 3.0) && is_number(&meter["number"], 5.0) {
                ("five_hour", "5 小时订阅窗口", 300)
            } else if is_number(&meter["unit"], 6.0) && is_number(&meter["number"], 1.0) {
                ("weekly", "7 天订阅窗口", 10080)
            } else {
                incomplete = true;
                continue;
            };
            let entry_pool = pool(
                slot.0,
                slot.1,
                "account",
                vec![json!({"id":"window", "label":kind, "unit":"percent", "durationMins":slot.2,
                    "usedPercent":used_percent, "resetsAt":resets_at})],
                vec![],
            );
            if let Some(existing) = structured.iter_mut().find(|(id, _, _)| *id == slot.0) {
                if kind == "CREDIT_LIMIT" && existing.1 != "CREDIT_LIMIT" {
                    *existing = (slot.0, kind, entry_pool);
                }
            } else {
                structured.push((slot.0, kind, entry_pool));
            }
            continue;
        }
        let window = json!({"id":"window", "label":kind, "unit":"percent",
            "usedPercent":used_percent, "resetsAt":resets_at});
        pools.push(pool(
            &format!("limit-{index}"),
            kind,
            "account",
            vec![window],
            vec![],
        ));
    }
    for (_, _, entry_pool) in structured {
        pools.push(entry_pool);
    }
    Ok(Draft {
        plan,
        ..Draft::new(pools, incomplete)
    })
}

pub(super) fn zcode(raw: &Value) -> Parsed<'_> {
    check_auth_code(&raw["code"])?;
    let mut pools = Vec::new();
    for (index, bucket) in list(&raw["data"]["balances"], 100)?.iter().enumerate() {
        if !bucket.is_object() {
            return Err(InvalidResponse);
        }
        optional_amounts(
            bucket,
            &[
                "total_units",
                "used_units",
                "remaining_units",
                "available_units",
            ],
        )?;
        let unit = if bucket["unit_type"] == "token" {
            "tokens"
        } else {
            "unknown"
        };
        let expires_at = bucket["expires_at"]
            .as_f64()
            .and_then(|wire| epoch_date(if wire > 1e12 { wire } else { wire * 1000.0 }));
        let mut balances = vec![json!({"id":"book", "label":"账面额度（与可用额度不相加）",
            "unit":unit, "total":bucket["total_units"], "used":bucket["used_units"],
            "remaining":bucket["remaining_units"], "expiresAt":expires_at})];
        if !bucket["available_units"].is_null() {
            balances.push(
                json!({"id":"available", "label":"可用额度（同一资源包）", "unit":unit,
                "remaining":bucket["available_units"], "expiresAt":expires_at}),
            );
        }
        let label = format!("ZCode 额度桶 {}", index + 1);
        pools.push(pool(
            &format!("bucket-{index}"),
            string_or(&bucket["show_name"], &label),
            "account",
            vec![],
            balances,
        ));
    }
    Ok(Draft::new(pools, true))
}

pub(super) fn workbuddy_credit(raw: &Value) -> Parsed<'_> {
    amount(&raw["total_capacity_size"]).ok_or(InvalidResponse)?;
    amount(&raw["total_capacity_used"]).ok_or(InvalidResponse)?;
    let balance = json!({"id":"credits", "label":"当前周期积分", "unit":"credits",
        "total":raw["total_capacity_size"], "used":raw["total_capacity_used"],
        "remainingMode":"total-minus-used"});
    Ok(Draft::new(
        vec![pool(
            "personal-aggregate",
            "有效与用尽资源包聚合 · 不含逐包有效期",
            "account",
            vec![],
            vec![balance],
        )],
        false,
    ))
}

pub(super) fn workbuddy_desktop(raw: &Value, complete: bool) -> Parsed<'_> {
    check_auth_code(&raw["code"])?;
    let response = &raw["data"]["Response"];
    if truthy(&response["Error"]) {
        return Err(InvalidResponse);
    }
    let mut pools = Vec::new();
    for (index, item) in list(&response["Data"]["Accounts"], 1000)?
        .iter()
        .enumerate()
    {
        let capacity_type = item["CapacityType"]
            .as_f64()
            .filter(|num| *num >= 0.0 && num.fract() == 0.0)
            .ok_or(InvalidResponse)?;
        let monthly = capacity_type == 4.0;
        let (total, remaining, label) = if monthly {
            ("CycleCapacitySize", "CycleCapacityRemain", "周期积分")
        } else {
            ("CapacitySize", "CapacityRemain", "积分包")
        };
        optional_amounts(item, &[total, remaining])?;
        let ends = if !monthly && truthy(&item["ExpiredTime"]) {
            &item["ExpiredTime"]
        } else {
            &item["CycleEndTime"]
        };
        let mut credits = json!({"id":"credits", "label":label, "unit":"credits",
            "total":item[total], "remaining":item[remaining]});
        credits[if monthly { "resetsAt" } else { "expiresAt" }] = json!(package_time(ends));
        let (windows, balances) = if monthly {
            (vec![credits], vec![])
        } else {
            (vec![], vec![credits])
        };
        let label = format!("客户端资源包 {}", index + 1);
        pools.push(pool(
            &format!("package-{index}"),
            string_or(&item["PackageName"], &label),
            "account",
            windows,
            balances,
        ));
    }
    Ok(Draft::new(pools, !complete))
}

fn package_time(value: &Value) -> Option<String> {
    let time = value.as_str()?;
    let separators = [(4, b'-'), (7, b'-'), (10, b' '), (13, b':'), (16, b':')];
    if time.len() == 19
        && time.bytes().enumerate().all(|(index, byte)| {
            separators
                .iter()
                .find(|(i, _)| *i == index)
                .map_or_else(|| byte.is_ascii_digit(), |(_, mark)| byte == *mark)
        })
    {
        return Some(format!("{}T{}+08:00", &time[..10], &time[11..]));
    }
    instant(value).map(|_| time.to_owned())
}

pub(super) fn workbuddy_web(raw: &Value) -> Parsed<'_> {
    if !is_number(&raw["code"], 0.0) {
        return Err(InvalidResponse);
    }
    let mut pools = Vec::new();
    for (index, item) in list(&raw["data"]["Packages"], 100)?.iter().enumerate() {
        if item["CapacityUnit"] != "credits" {
            return Err(InvalidResponse);
        }
        amount(&item["CycleTotalCapacity"]).ok_or(InvalidResponse)?;
        amount(&item["CycleRemainCapacity"]).ok_or(InvalidResponse)?;
        optional_amounts(item, &["CycleFrozenCapacity"])?;
        let mut balances = vec![json!({"id":"credits", "label":"周期积分 · 冻结部分单列",
            "unit":"credits", "total":item["CycleTotalCapacity"], "remaining":item["CycleRemainCapacity"]})];
        if !item["CycleFrozenCapacity"].is_null() {
            balances.push(
                json!({"id":"frozen", "label":"冻结积分（与余量不可相加）", "unit":"credits",
                "remaining":item["CycleFrozenCapacity"], "availability":"unavailable"}),
            );
        }
        let label = format!("资源包 {}", index + 1);
        pools.push(pool(
            &format!("package-{index}"),
            string_or(&item["SubscriptionPackageName"], &label),
            "account",
            vec![],
            balances,
        ));
    }
    Ok(Draft::new(pools, true))
}

pub(super) fn mimo(raw: &Value) -> Parsed<'_> {
    let balance = &raw["balance"];
    let plan = &raw["plan"];
    let usage = &raw["usage"];
    if [balance, plan, usage]
        .iter()
        .any(|part| is_number(&part["code"], 401.0))
    {
        return Err(AdapterError::AuthRequired);
    }
    check_auth_code(&balance["code"])?;
    let money = &balance["data"];
    let currency = money["currency"]
        .as_str()
        .filter(|currency| {
            currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
        })
        .ok_or(InvalidResponse)?;
    amount(&money["balance"]).ok_or(InvalidResponse)?;
    let mut balances = Vec::new();
    for (id, label, key, kind) in [
        ("total", "总余额", "balance", "unknown"),
        (
            "cash",
            "付费组成（包含在总额中）",
            "cashBalance",
            "purchased",
        ),
        (
            "gift",
            "赠送组成（包含在总额中）",
            "giftBalance",
            "promotional",
        ),
    ] {
        let value = &money[key];
        if !value.is_null() {
            amount(value).ok_or(InvalidResponse)?;
            balances.push(
                json!({"id":id, "label":label, "kind":kind, "unit":"currency",
                "currency":currency, "remaining":value}),
            );
        }
    }
    let mut pools = vec![pool(
        "api-money",
        "普通 API 余额 · 总额与组成不相加",
        "account",
        vec![],
        balances,
    )];
    let detail = is_number(&plan["code"], 0.0)
        .then_some(&plan["data"])
        .filter(|data| data.is_object());
    let valid_until = detail.and_then(|data| data.get("currentPeriodEnd"));
    let expire = detail.is_some_and(|data| data["expired"] == true);
    let mut windows = Vec::new();
    if is_number(&usage["code"], 0.0) {
        let items = &usage["data"]["monthUsage"]["items"];
        if items.is_array() {
            for (index, item) in list(items, 100)?.iter().enumerate() {
                amount(&item["limit"]).ok_or(InvalidResponse)?;
                amount(&item["used"]).ok_or(InvalidResponse)?;
                windows.push(json!({"id":format!("credits-{index}"),
                    "label":string_or(&item["name"], "Token Plan Credits"), "unit":"credits",
                    "total":item["limit"], "used":item["used"], "remainingMode":"total-minus-used",
                    "requiresEntitlement":true, "resetsAt":valid_until}));
            }
        }
    }
    let incomplete = detail.is_none() || windows.is_empty();
    if !windows.is_empty() {
        pools.push(pool(
            "token-plan",
            "Token Plan Credits · 与 API 金额独立",
            "account",
            windows,
            vec![],
        ));
    }
    Ok(Draft {
        plan: detail.and_then(|data| data.get("planCode")).cloned(),
        valid_until,
        entitlement_state: if expire { "expired" } else { "unknown" },
        ..Draft::new(pools, incomplete)
    })
}

fn copilot_reset_instant(raw: &Value) -> Option<String> {
    if let Some(utc) = instant(&raw["quota_reset_date_utc"]) {
        return Some(utc);
    }
    if let Some(date) = raw["quota_reset_date"].as_str() {
        if let Some(direct) = instant(&raw["quota_reset_date"]) {
            return Some(direct);
        }
        let b = date.as_bytes();
        if b.len() == 10
            && b[4] == b'-'
            && b[7] == b'-'
            && b[0..4].iter().all(u8::is_ascii_digit)
            && b[5..7].iter().all(u8::is_ascii_digit)
            && b[8..10].iter().all(u8::is_ascii_digit)
        {
            return instant(&json!(format!("{date}T00:00:00.000Z")));
        }
    }
    None
}

pub(super) fn copilot_api(raw: &Value) -> Parsed<'_> {
    let plan = raw
        .get("copilot_plan")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!(s));
    let snapshots = raw
        .get("quota_snapshots")
        .or_else(|| raw.get("quotaSnapshots"))
        .filter(|value| value.is_object())
        .ok_or(InvalidResponse)?;
    let resets_at = copilot_reset_instant(raw);
    let mut pools = Vec::new();
    for (id, camel, label) in [
        ("premium_interactions", Some("premiumInteractions"), "Premium 请求"),
        ("chat", None, "Chat"),
        ("completions", None, "Completions"),
    ] {
        let snap = snapshots
            .get(id)
            .filter(|v| !v.is_null())
            .or_else(|| camel.and_then(|c| snapshots.get(c).filter(|v| !v.is_null())));
        let Some(snap) = snap else {
            continue;
        };
        if !snap.is_object() {
            return Err(InvalidResponse);
        }
        if is_number(&snap["entitlement"], 0.0) || snap["unlimited"] == true {
            continue;
        }
        let raw_rem = snap
            .get("percent_remaining")
            .or_else(|| snap.get("percentRemaining"))
            .unwrap_or(&Value::Null);
        let rem = percent(raw_rem)?;
        let used_percent = ((100.0 - rem) * 1_000_000.0).round() / 1_000_000.0;
        pools.push(pool(
            id,
            label,
            "account",
            vec![json!({"id":"window", "unit":"percent", "cadence":"calendar", "durationMins":null,
                "usedPercent":used_percent, "remainingMode":"reported-only", "resetsAt":resets_at})],
            vec![],
        ));
    }
    if pools.is_empty() {
        return Err(AdapterError::QuotaUnavailable);
    }
    Ok(Draft {
        plan,
        ..Draft::new(pools, false)
    })
}

pub(super) fn cline_api(raw: &Value) -> Parsed<'_> {
    if raw["success"] == false || !raw["data"].is_object() {
        return Err(InvalidResponse);
    }
    let limits = list(&raw["data"]["limits"], 100)?;
    let plan = raw["data"]
        .get("plan")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!(s));
    let mut seen = BTreeSet::new();
    let mut windows = Vec::new();
    let mut incomplete = false;
    for limit in limits {
        if !limit.is_object() {
            return Err(InvalidResponse);
        }
        let Some(ltype) = limit["type"].as_str() else {
            return Err(InvalidResponse);
        };
        let (id, label, role, cadence, duration_mins) = match ltype {
            "five_hour" => ("five_hour", "5 小时订阅窗口", "primary", "rolling", Some(300)),
            "weekly" => ("weekly", "7 天订阅窗口", "secondary", "rolling", Some(10080)),
            "monthly" => ("monthly", "月度订阅窗口", "other", "calendar", None),
            _ => {
                incomplete = true;
                continue;
            }
        };
        if !seen.insert(id) {
            continue;
        }
        let used_percent = percent(&limit["percentUsed"])?;
        let resets_at = if !limit["resetsAt"].is_null() {
            Some(instant(&limit["resetsAt"]).ok_or(InvalidResponse)?)
        } else {
            None
        };
        windows.push(json!({
            "id": id,
            "label": label,
            "unit": "percent",
            "role": role,
            "cadence": cadence,
            "durationMins": duration_mins,
            "usedPercent": used_percent,
            "remainingMode": "reported-only",
            "resetsAt": resets_at
        }));
    }
    if windows.is_empty() {
        return Err(AdapterError::QuotaUnavailable);
    }
    if windows.len() < 3 {
        incomplete = true;
    }
    Ok(Draft {
        plan,
        ..Draft::new(
            vec![pool("cline-pass", "Cline Pass", "account", windows, vec![])],
            incomplete,
        )
    })
}

fn kimi_num(value: &Value) -> Option<f64> {
    if let Some(n) = value.as_f64().filter(|n| n.is_finite()) {
        return Some(n);
    }
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn kimi_reset_iso(value: &Value) -> Option<String> {
    let owned;
    let raw = if let Some(n) = value.as_f64().filter(|n| n.is_finite()) {
        owned = n.to_string();
        owned.as_str()
    } else if let Some(s) = value.as_str() {
        s.trim()
    } else {
        return None;
    };
    if raw.is_empty() {
        return None;
    }
    let is_plain_decimal = {
        let mut dots = 0usize;
        let mut seen_digit = false;
        let mut ok = true;
        for b in raw.bytes() {
            if b.is_ascii_digit() {
                seen_digit = true;
            } else if b == b'.' && dots == 0 && seen_digit {
                dots += 1;
            } else {
                ok = false;
                break;
            }
        }
        ok && seen_digit && !raw.ends_with('.')
    };
    if is_plain_decimal {
        let parsed = raw.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)?;
        let ms = if parsed < 1e11 { parsed * 1000.0 } else { parsed };
        if ms <= 8_640_000_000_000_000.0 {
            return Some(javascript_iso(ms.trunc() as i64));
        }
        return None;
    }
    instant(&Value::String(raw.to_owned()))
}

fn kimi_window_size(duration: &Value, time_unit: &Value) -> (String, Option<i64>, &'static str) {
    let Some(mut value) = kimi_num(duration) else {
        return ("限额窗口".to_owned(), None, "rolling");
    };
    let Some(time_unit) = time_unit.as_str().filter(|s| !s.is_empty()) else {
        return ("限额窗口".to_owned(), None, "rolling");
    };
    let lower = time_unit.to_lowercase();
    let stripped = lower.strip_prefix("time_unit_").unwrap_or(&lower);
    let mut unit = stripped.strip_suffix('s').unwrap_or(stripped);
    if unit == "minute" && value >= 60.0 && value % 60.0 == 0.0 {
        value /= 60.0;
        unit = "hour";
    }
    let count = value.trunc() as i64;
    match unit {
        "minute" => (
            if count == 1 { "每分钟窗口".to_owned() } else { format!("{count} 分钟窗口") },
            (count > 0).then_some(count),
            "rolling",
        ),
        "hour" => (
            if count == 1 { "每小时窗口".to_owned() } else { format!("{count} 小时窗口") },
            (count > 0).then_some(count * 60),
            "rolling",
        ),
        "day" => (
            if count == 1 {
                "每日窗口".to_owned()
            } else if count == 7 {
                "每周订阅窗口".to_owned()
            } else {
                format!("{count} 天窗口")
            },
            (count > 0).then_some(count * 1440),
            "rolling",
        ),
        "week" => (
            if count == 1 { "每周订阅窗口".to_owned() } else { format!("{count} 周窗口") },
            (count > 0).then_some(count * 10080),
            "rolling",
        ),
        "month" => (
            if count == 1 { "月度窗口".to_owned() } else { format!("{count} 月窗口") },
            None,
            "calendar",
        ),
        other => (format!("{count} {other}"), None, "unknown"),
    }
}

fn kimi_parse_window(
    id: &str,
    label: &str,
    detail: &Value,
    duration_mins: Option<i64>,
    cadence: &str,
) -> Option<Value> {
    if !detail.is_object() {
        return None;
    }
    let limit = kimi_num(&detail["limit"])?;
    if limit <= 0.0 {
        return None;
    }
    let remaining = kimi_num(&detail["remaining"]);
    let used = kimi_num(&detail["used"]).unwrap_or_else(|| (limit - remaining.unwrap_or(limit)).max(0.0));
    let used_percent = ((used / limit * 100.0) * 1_000_000.0).round() / 1_000_000.0;
    let used_percent = used_percent.clamp(0.0, 100.0);
    let resets_at = detail
        .get("resetTime")
        .or_else(|| detail.get("resetAt"))
        .or_else(|| detail.get("reset_time"))
        .or_else(|| detail.get("reset_at"))
        .and_then(kimi_reset_iso);
    Some(pool(
        id,
        label,
        "account",
        vec![json!({
            "id": "window",
            "label": label,
            "unit": "percent",
            "cadence": cadence,
            "durationMins": duration_mins,
            "usedPercent": used_percent,
            "remainingMode": "reported-only",
            "resetsAt": resets_at
        })],
        vec![],
    ))
}

fn kimi_format_plan(level: &str) -> String {
    let trimmed = level.trim();
    let without_prefix = if trimmed.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("level_")) {
        &trimmed[6..]
    } else {
        trimmed
    };
    let lower = without_prefix.replace('_', " ").to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut capitalize = true;
    for ch in lower.chars() {
        if capitalize && ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            capitalize = false;
        } else {
            if ch.is_whitespace() {
                capitalize = true;
            }
            out.push(ch);
        }
    }
    out
}

pub(super) fn kimi_cli(raw: &Value) -> Parsed<'_> {
    let plan = raw["membership"]["level"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!(kimi_format_plan(s)));
    let mut pools = Vec::new();
    if let Some(primary) = kimi_parse_window("weekly", "每周订阅窗口", &raw["usage"], Some(10080), "rolling") {
        pools.push(primary);
    }
    if let Some(limits) = raw.get("limits").and_then(Value::as_array) {
        if limits.len() > 100 {
            return Err(InvalidResponse);
        }
        for (index, entry) in limits.iter().enumerate() {
            if !entry.is_object() {
                continue;
            }
            let (label, duration_mins, cadence) =
                kimi_window_size(&entry["window"]["duration"], &entry["window"]["timeUnit"]);
            if let Some(item_pool) = kimi_parse_window(
                &format!("limit-{index}"),
                &label,
                &entry["detail"],
                duration_mins,
                cadence,
            ) {
                pools.push(item_pool);
            }
        }
    }
    if pools.is_empty() {
        return Err(AdapterError::QuotaUnavailable);
    }
    Ok(Draft {
        plan,
        ..Draft::new(pools, true)
    })
}

pub(super) fn kilo_api(raw: &Value) -> Parsed<'_> {
    if !raw.is_object() {
        return Err(InvalidResponse);
    }
    let mut pools = Vec::new();
    if let Some(bal) = raw.get("balance").filter(|v| !v.is_null()) {
        let remaining = amount(bal)
            .or_else(|| {
                bal.as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0 && *v < 1e21)
                    .and_then(|v| amount(&Value::String(format!("{v:.6}"))))
            })
            .ok_or(InvalidResponse)?;
        let currency = raw["currency"]
            .as_str()
            .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()))
            .unwrap_or("USD");
        let scope = if raw["organizationId"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        {
            "workspace"
        } else {
            "account"
        };
        let availability = if remaining.parse::<f64>().is_ok_and(|v| v > 0.0) {
            "available"
        } else {
            "unavailable"
        };
        pools.push(pool(
            "kilo-credits",
            "Kilo 预付积分余额",
            scope,
            vec![],
            vec![json!({
                "id": "balance",
                "label": "可用余额",
                "kind": "purchased",
                "unit": "currency",
                "currency": currency,
                "remaining": remaining,
                "availability": availability,
            })],
        ));
    }
    if let Some(rows) = raw.get("windows").and_then(Value::as_array) {
        let mut windows = Vec::new();
        for row in rows {
            if !row.is_object() {
                continue;
            }
            let Some(id) = row["id"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(rem) = row["remainingPercent"]
                .as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
            else {
                continue;
            };
            let duration_mins = row["period"].as_object().and_then(|p| {
                let value = p.get("value")?.as_u64().filter(|v| *v > 0)?;
                let mult: u64 = match p.get("unit")?.as_str()? {
                    "hour" => 60,
                    "day" => 1440,
                    "week" => 10080,
                    _ => return None,
                };
                value.checked_mul(mult).filter(|&m| m <= 9_007_199_254_740_991)
            });
            let label = row["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            windows.push(json!({
                "id": id,
                "label": label,
                "unit": "percent",
                "durationMins": duration_mins,
                "usedPercent": (100.0 - rem).clamp(0.0, 100.0),
                "resetsAt": row["resetsAt"].as_str().map(Value::from).unwrap_or(Value::Null),
            }));
        }
        if !windows.is_empty() {
            pools.push(pool(
                "kilo-coding-plan",
                "Kilo Coding Plan 额度",
                "account",
                windows,
                vec![],
            ));
        }
    }
    let plan = raw["planName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_owned()));
    Ok(Draft {
        plan,
        ..Draft::new(pools, true)
    })
}

fn qoder_reset_iso(value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    if let Some(s) = value.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(iso) = instant(&Value::String(trimmed.to_owned())) {
            return Some(iso);
        }
        if (10..=13).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit()) {
            let n = trimmed.parse::<f64>().ok().filter(|v| v.is_finite())?;
            let ms = if n < 1e11 { n * 1000.0 } else { n };
            if ms <= 8_640_000_000_000_000.0 {
                return Some(javascript_iso(ms.trunc() as i64));
            }
        }
        return None;
    }
    if let Some(n) = value.as_f64().filter(|v| v.is_finite() && *v > 0.0) {
        let ms = if n < 1e11 { n * 1000.0 } else { n };
        if ms <= 8_640_000_000_000_000.0 {
            return Some(javascript_iso(ms.trunc() as i64));
        }
    }
    None
}

const QODER_MAX_ADDON_PACKAGES: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum QoderPoolKind {
    Personal,
    Shared,
    Addon,
}

impl QoderPoolKind {
    fn id(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Shared => "shared",
            Self::Addon => "addon",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Personal => "个人积分池",
            Self::Shared => "共享积分池",
            Self::Addon => "资源包",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Shared => "workspace",
            Self::Personal | Self::Addon => "account",
        }
    }

    fn balance_kind(self) -> &'static str {
        match self {
            Self::Personal => "subscription",
            Self::Shared => "promotional",
            Self::Addon => "purchased",
        }
    }
}

fn qoder_pick<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|key| obj.get(*key).filter(|v| !v.is_null()))
}

fn qoder_pick_object<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|key| obj.get(*key).filter(|v| v.is_object()))
}

fn qoder_is_unlimited_limit(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && (n + 1.0).abs() < f64::EPSILON)
        || value
            .as_str()
            .is_some_and(|s| s.trim() == "-1")
}

fn qoder_is_zero_value(value: Option<&Value>) -> bool {
    match value {
        None => true,
        Some(v) => v
            .as_f64()
            .is_some_and(|n| n == 0.0)
            || v.as_str().is_some_and(|s| {
                s.trim()
                    .parse::<f64>()
                    .is_ok_and(|n| n == 0.0)
            }),
    }
}

fn qoder_unwrap_summary<'a>(block: &'a Value) -> (&'a Value, bool) {
    if let Some(summary) =
        qoder_pick_object(block, &["quota_summary", "quotaSummary", "summary"])
    {
        (summary, true)
    } else {
        (block, false)
    }
}

fn qoder_detail_list<'a>(block: &'a Value) -> Option<&'a Value> {
    qoder_pick(
        block,
        &["quota_detail", "quotaDetail", "details", "packages", "items"],
    )
}

fn qoder_source_label(entry: &Value) -> Option<&'static str> {
    let source = qoder_pick(entry, &["source", "package_source", "packageSource"])
        .and_then(Value::as_str)?
        .trim();
    match source.to_ascii_uppercase().as_str() {
        "RESOURCE_PACKAGE_SOURCE_PURCHASED" | "PURCHASED" => Some("购买资源包"),
        "RESOURCE_PACKAGE_SOURCE_BONUS" | "BONUS" => Some("赠送资源包"),
        "RESOURCE_PACKAGE_SOURCE_TRIAL" | "TRIAL" => Some("试用资源包"),
        "RESOURCE_PACKAGE_SOURCE_CARRY_OVER" | "CARRY_OVER" => Some("结转资源包"),
        "RESOURCE_PACKAGE_SOURCE_REFUND" | "REFUND" => Some("退还资源包"),
        _ => None,
    }
}

fn qoder_status_availability(block: &Value) -> Option<&'static str> {
    let status = block.get("status").and_then(Value::as_str)?.trim();
    if status.eq_ignore_ascii_case("expired")
        || status.eq_ignore_ascii_case("disabled")
        || status.eq_ignore_ascii_case("unavailable")
        || status.eq_ignore_ascii_case("suspended")
        || status.eq_ignore_ascii_case("inactive")
        || status.eq_ignore_ascii_case("none")
    {
        Some("unavailable")
    } else if status.eq_ignore_ascii_case("active") || status.eq_ignore_ascii_case("available") {
        Some("available")
    } else {
        None
    }
}

fn qoder_build_balance(
    id: &str,
    label: &str,
    bal_kind: &str,
    block: &Value,
    parent: Option<&Value>,
    expires_at: Option<&str>,
) -> Result<Option<Value>, AdapterError> {
    let total_raw = qoder_pick(
        block,
        &[
            "limit_value",
            "limitValue",
            "limit",
            "total",
            "total_value",
            "totalValue",
            "cap",
        ],
    );
    let unlimited = total_raw.is_some_and(qoder_is_unlimited_limit);
    let total_effective = if unlimited { None } else { total_raw };
    let used_raw = qoder_pick(block, &["used_value", "usedValue", "used"]);
    let rem_raw = if unlimited {
        None
    } else {
        qoder_pick(
            block,
            &[
                "remaining_value",
                "remainingValue",
                "remaining",
                "available",
                "available_value",
                "availableValue",
            ],
        )
    };
    if let Some(v) = total_effective {
        amount(v).ok_or(InvalidResponse)?;
    }
    if let Some(v) = used_raw {
        amount(v).ok_or(InvalidResponse)?;
    }
    if let Some(v) = rem_raw {
        amount(v).ok_or(InvalidResponse)?;
    }
    if total_effective.is_none() && used_raw.is_none() && rem_raw.is_none() && !unlimited {
        return Ok(None);
    }
    let mut bal = serde_json::Map::new();
    bal.insert("id".into(), json!(id));
    bal.insert("label".into(), json!(label));
    bal.insert("unit".into(), json!("credits"));
    bal.insert("kind".into(), json!(bal_kind));
    if let Some(v) = total_effective {
        bal.insert("total".into(), v.clone());
    }
    if let Some(v) = used_raw {
        bal.insert("used".into(), v.clone());
    }
    if let Some(v) = rem_raw {
        bal.insert("remaining".into(), v.clone());
    } else {
        bal.insert(
            "remainingMode".into(),
            json!(if total_effective.is_some() && used_raw.is_some() {
                "total-minus-used"
            } else {
                "reported-only"
            }),
        );
    }
    if let Some(at) = expires_at {
        bal.insert("expiresAt".into(), json!(at));
    }
    let availability = qoder_status_availability(block)
        .or_else(|| parent.and_then(qoder_status_availability))
        .or(if unlimited { Some("unlimited") } else { None });
    if let Some(availability) = availability {
        bal.insert("availability".into(), json!(availability));
    }
    Ok(Some(Value::Object(bal)))
}

fn qoder_is_zero_placeholder(summary: &Value, wrapped: bool) -> bool {
    if !wrapped {
        return false;
    }
    let total_raw = qoder_pick(
        summary,
        &[
            "limit_value",
            "limitValue",
            "limit",
            "total",
            "total_value",
            "totalValue",
            "cap",
        ],
    );
    let used_raw = qoder_pick(summary, &["used_value", "usedValue", "used"]);
    let rem_raw = qoder_pick(
        summary,
        &[
            "remaining_value",
            "remainingValue",
            "remaining",
            "available",
            "available_value",
            "availableValue",
        ],
    );
    let pct_raw = qoder_pick(
        summary,
        &[
            "usage_percentage",
            "usagePercentage",
            "used_percent",
            "usedPercent",
            "percentage",
        ],
    );
    (qoder_is_zero_value(total_raw) || total_raw.is_some_and(qoder_is_unlimited_limit))
        && qoder_is_zero_value(used_raw)
        && qoder_is_zero_value(rem_raw)
        && qoder_is_zero_value(pct_raw)
}

fn qoder_parse_pool(
    kind: QoderPoolKind,
    block: Option<&Value>,
    body: &Value,
    role: &str,
    skip_zero_placeholder: bool,
) -> Result<Option<Value>, AdapterError> {
    let Some(block) = block.filter(|v| v.is_object()) else {
        return Ok(None);
    };
    let (summary, wrapped) = qoder_unwrap_summary(block);
    if skip_zero_placeholder && qoder_is_zero_placeholder(summary, wrapped) {
        return Ok(None);
    }
    let total_raw = qoder_pick(
        summary,
        &[
            "limit_value",
            "limitValue",
            "limit",
            "total",
            "total_value",
            "totalValue",
            "cap",
        ],
    );
    let unlimited = total_raw.is_some_and(qoder_is_unlimited_limit);
    let pct_raw = if unlimited {
        None
    } else {
        qoder_pick(
            summary,
            &[
                "usage_percentage",
                "usagePercentage",
                "used_percent",
                "usedPercent",
                "percentage",
            ],
        )
        .or_else(|| {
            if wrapped {
                qoder_pick(
                    block,
                    &[
                        "usage_percentage",
                        "usagePercentage",
                        "used_percent",
                        "usedPercent",
                        "percentage",
                    ],
                )
            } else {
                None
            }
        })
    };
    if let Some(v) = pct_raw {
        percent(v)?;
    }
    let time_raw = if kind == QoderPoolKind::Addon {
        qoder_pick(
            summary,
            &[
                "expires_at",
                "expiresAt",
                "expire_at",
                "expireAt",
                "valid_until",
                "validUntil",
                "end_time",
                "endTime",
            ],
        )
        .or_else(|| {
            if wrapped {
                qoder_pick(
                    block,
                    &[
                        "expires_at",
                        "expiresAt",
                        "expire_at",
                        "expireAt",
                        "valid_until",
                        "validUntil",
                        "end_time",
                        "endTime",
                    ],
                )
            } else {
                None
            }
        })
    } else {
        qoder_pick(
            summary,
            &[
                "next_reset_at",
                "nextResetAt",
                "reset_at",
                "resetAt",
                "expires_at",
                "expiresAt",
            ],
        )
        .or_else(|| {
            if wrapped {
                qoder_pick(
                    block,
                    &[
                        "next_reset_at",
                        "nextResetAt",
                        "reset_at",
                        "resetAt",
                        "expires_at",
                        "expiresAt",
                    ],
                )
            } else {
                None
            }
        })
        .or_else(|| qoder_pick(body, &["next_reset_at", "nextResetAt"]))
    };
    let time_iso = time_raw.and_then(qoder_reset_iso);
    let label = kind.label();
    let used_raw = qoder_pick(summary, &["used_value", "usedValue", "used"]);
    let rem_raw = if unlimited {
        None
    } else {
        qoder_pick(
            summary,
            &[
                "remaining_value",
                "remainingValue",
                "remaining",
                "available",
                "available_value",
                "availableValue",
            ],
        )
    };
    let pool_availability = qoder_status_availability(summary)
        .or_else(|| if wrapped { qoder_status_availability(block) } else { None });
    let zero_allocated = !unlimited
        && total_raw.is_some()
        && qoder_is_zero_value(total_raw)
        && qoder_is_zero_value(used_raw)
        && qoder_is_zero_value(rem_raw);
    let inactive_pool = pool_availability == Some("unavailable") || zero_allocated;
    let mut balances = Vec::new();
    if let Some(mut bal) = qoder_build_balance(
        "credits",
        label,
        kind.balance_kind(),
        summary,
        if wrapped { Some(block) } else { None },
        time_iso.as_deref(),
    )? {
        if inactive_pool {
            if let Some(obj) = bal.as_object_mut() {
                obj.entry("availability".to_owned())
                    .or_insert_with(|| json!("unavailable"));
            }
        }
        balances.push(bal);
    }
    let mut windows = Vec::new();
    if let Some(pct) = pct_raw {
        if !inactive_pool && (kind != QoderPoolKind::Addon || balances.is_empty()) {
            windows.push(json!({
                "id": "cycle",
                "label": format!("{label}周期"),
                "unit": "percent",
                "role": role,
                "cadence": "calendar",
                "usedPercent": pct,
                "resetsAt": time_iso,
            }));
        }
    }
    if windows.is_empty() && balances.is_empty() {
        return Ok(None);
    }
    Ok(Some(pool(
        kind.id(),
        label,
        kind.scope(),
        windows,
        balances,
    )))
}

fn qoder_parse_addon_entries(entries: &[&Value]) -> Result<Option<Value>, AdapterError> {
    if entries.is_empty() {
        return Ok(None);
    }
    if entries.len() > QODER_MAX_ADDON_PACKAGES {
        return Err(InvalidResponse);
    }
    let mut balances = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        if !entry.is_object() {
            return Err(InvalidResponse);
        }
        if let Some(pct) = qoder_pick(
            entry,
            &[
                "usage_percentage",
                "usagePercentage",
                "used_percent",
                "usedPercent",
                "percentage",
            ],
        ) {
            percent(pct)?;
        }
        let exp_iso = qoder_pick(
            entry,
            &[
                "expires_at",
                "expiresAt",
                "expire_at",
                "expireAt",
                "valid_until",
                "validUntil",
                "end_time",
                "endTime",
            ],
        )
        .and_then(qoder_reset_iso);
        let fallback_label = if entries.len() == 1 {
            "资源包".to_owned()
        } else {
            format!("资源包 {}", idx + 1)
        };
        let item_label = qoder_pick(entry, &["name", "package_name", "packageName", "title", "label"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| qoder_source_label(entry))
            .unwrap_or(&fallback_label);
        let item_id = format!("pack-{}", idx + 1);
        if let Some(bal) = qoder_build_balance(
            &item_id,
            item_label,
            QoderPoolKind::Addon.balance_kind(),
            entry,
            None,
            exp_iso.as_deref(),
        )? {
            balances.push(bal);
        }
    }
    if balances.is_empty() {
        return Ok(None);
    }
    Ok(Some(pool(
        QoderPoolKind::Addon.id(),
        QoderPoolKind::Addon.label(),
        QoderPoolKind::Addon.scope(),
        Vec::new(),
        balances,
    )))
}

fn qoder_collect_entries<'a>(raw_list: Option<&'a Value>, out: &mut Vec<&'a Value>) -> Result<(), AdapterError> {
    let Some(raw_list) = raw_list else {
        return Ok(());
    };
    let items = list(raw_list, QODER_MAX_ADDON_PACKAGES)?;
    if out.len() + items.len() > QODER_MAX_ADDON_PACKAGES {
        return Err(InvalidResponse);
    }
    out.extend(items.iter());
    Ok(())
}

pub(super) fn qoder_web(raw: &Value) -> Parsed<'_> {
    if let Some(code) = raw.get("code") {
        if !is_number(code, 0.0) {
            return Err(InvalidResponse);
        }
    }
    let body = raw
        .get("data")
        .filter(|v| v.is_object())
        .unwrap_or(raw);
    let plan = qoder_pick(body, &["plan", "plan_name", "planName"])
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_owned()));
    let shared = qoder_pick_object(
        body,
        &[
            "shared_quota",
            "sharedQuota",
            "org_resource_package",
            "orgResourcePackage",
            "org_quota",
            "orgQuota",
        ],
    );
    let addon_obj = qoder_pick_object(
        body,
        &[
            "add_on_quota",
            "addOnQuota",
            "addon_quota",
            "addonQuota",
            "resource_package",
            "resourcePackage",
            "resource_pack",
            "resourcePack",
            "resource_package_quota",
            "resourcePackageQuota",
            "extra_quota",
            "extraQuota",
        ],
    );
    let dedicated_addon_obj = qoder_pick_object(
        body,
        &[
            "dedicated_resource_package_quota",
            "dedicatedResourcePackageQuota",
        ],
    );
    let addon_list = qoder_pick(
        body,
        &[
            "resource_packages",
            "resourcePackages",
            "add_on_packages",
            "addOnPackages",
            "addon_packages",
            "addonPackages",
            "add_on_quotas",
            "addOnQuotas",
            "addon_quotas",
            "addonQuotas",
        ],
    );
    let personal = qoder_pick_object(
        body,
        &[
            "personal_quota",
            "personalQuota",
            "user_quota",
            "userQuota",
            "plan_quota",
            "planQuota",
            "quota_summary",
            "quotaSummary",
            "total_quota",
            "totalQuota",
        ],
    )
    .or_else(|| {
        if shared.is_none()
            && addon_obj.is_none()
            && dedicated_addon_obj.is_none()
            && addon_list.is_none()
        {
            Some(body)
        } else {
            None
        }
    });
    let mut pools = Vec::new();
    let has_personal = if let Some(p) =
        qoder_parse_pool(QoderPoolKind::Personal, personal, body, "primary", false)?
    {
        pools.push(p);
        true
    } else {
        false
    };
    let has_shared = if let Some(s) = qoder_parse_pool(
        QoderPoolKind::Shared,
        shared,
        body,
        if has_personal { "secondary" } else { "primary" },
        has_personal,
    )? {
        pools.push(s);
        true
    } else {
        false
    };
    let addon_role = if has_personal || has_shared {
        "secondary"
    } else {
        "primary"
    };
    let mut detail_entries = Vec::new();
    if let Some(obj) = addon_obj {
        qoder_collect_entries(qoder_detail_list(obj), &mut detail_entries)?;
    }
    if let Some(obj) = dedicated_addon_obj {
        qoder_collect_entries(qoder_detail_list(obj), &mut detail_entries)?;
    }
    qoder_collect_entries(addon_list, &mut detail_entries)?;
    let addon = if !detail_entries.is_empty() {
        qoder_parse_addon_entries(&detail_entries)?
    } else {
        let skip_empty = has_personal || has_shared;
        match qoder_parse_pool(QoderPoolKind::Addon, addon_obj, body, addon_role, skip_empty)? {
            Some(pool) => Some(pool),
            None => qoder_parse_pool(
                QoderPoolKind::Addon,
                dedicated_addon_obj,
                body,
                addon_role,
                skip_empty,
            )?,
        }
    };
    if let Some(a) = addon {
        pools.push(a);
    }
    Ok(Draft {
        plan,
        ..Draft::new(pools, true)
    })
}

fn optional_amounts(raw: &Value, fields: &[&str]) -> Result<(), AdapterError> {
    for field in fields {
        let value = &raw[*field];
        if !value.is_null() {
            amount(value).ok_or(InvalidResponse)?;
        }
    }
    Ok(())
}

fn check_auth_code(value: &Value) -> Result<(), AdapterError> {
    match value.as_f64() {
        Some(0.0) => Ok(()),
        Some(401.0) => Err(AdapterError::AuthRequired),
        Some(403.0) => Err(AdapterError::AccessDenied),
        _ => Err(InvalidResponse),
    }
}
