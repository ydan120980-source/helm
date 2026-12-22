use serde_json::{json, Map, Value};
use std::sync::OnceLock;

pub const FIELDS: [&str; 4] = ["inputUncached", "output", "cacheRead", "cacheWrite"];
const UNVERIFIED: [&str; 2] = ["reference-unverified", "official-thirdparty-unverified"];

pub fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("../../../src/m1/prices.json")).expect("embedded prices.json"))
}

pub fn is_identifier(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let b = text.as_bytes();
            !text.is_empty()
                && text.len() <= 180
                && b[0].is_ascii_alphanumeric()
                && b[1..].iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'/' | b'-'))
        }
        _ => false,
    }
}

pub fn identifier(value: Option<&Value>) -> Result<String, String> {
    match value {
        Some(v) if is_identifier(v) => Ok(v.as_str().unwrap().to_string()),
        _ => Err("PRICE_IDENTIFIER_INVALID".to_string()),
    }
}

fn rate_number(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|n| n.is_finite())
}

pub fn validate(entry: &Value) -> Result<Value, String> {
    let provider = identifier(entry.get("provider"))?;
    let model = identifier(entry.get("model"))?;
    let pb = provider.as_bytes();
    if provider.is_empty() || provider.len() > 99 || !pb.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')) {
        return Err("PRICE_IDENTIFIER_INVALID".to_string());
    }
    let mut rates = Map::new();
    for field in FIELDS {
        let value = entry.get(field);
        match value {
            None | Some(Value::Null) => {
                rates.insert(field.into(), Value::Null);
                continue;
            }
            Some(Value::String(s)) if s.is_empty() => {
                rates.insert(field.into(), Value::Null);
                continue;
            }
            _ => {}
        }
        let n = rate_number(value).filter(|n| *n >= 0.0 && *n <= 100_000.0).ok_or("PRICE_RATE_INVALID")?;
        rates.insert(field.into(), json!(n / 1e6));
    }
    if rates["inputUncached"].is_null() || rates["output"].is_null() {
        return Err("PRICE_RATE_INVALID".to_string());
    }
    Ok(json!({"provider": provider, "model": model, "rates": rates}))
}

pub struct Eval {
    pub reason: String,
    pub lower: Option<f64>,
    pub upper: Option<f64>,
    pub cause: Option<String>,
}

impl Eval {
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("reason".into(), json!(self.reason));
        map.insert("lower".into(), json!(self.lower));
        map.insert("upper".into(), json!(self.upper));
        if let Some(cause) = &self.cause {
            map.insert("cause".into(), json!(cause));
        }
        Value::Object(map)
    }
}

fn incomplete(cause: &str) -> Eval {
    Eval { reason: "usage-incomplete".to_string(), lower: None, upper: None, cause: Some(cause.to_string()) }
}

fn unpriced(reason: &str) -> Eval {
    Eval { reason: reason.to_string(), lower: None, upper: None, cause: None }
}

/// Zero-allocation stack view of the fields needed for pricing evaluation,
/// shared by both `&serde_json::Value` and `&ledger_db::CompactRecord` (SSOT).
pub struct RecordView<'a> {
    pub agent: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub quality: &'a str,
    pub usage_conflict: bool,
    pub input_uncached: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub reasoning: Option<f64>,
    pub total_tokens: Option<f64>,
    pub request_input_tokens: Option<f64>,
    pub cache_write_1h: Option<i64>,
    pub service_tier: Option<&'a str>,
}

impl<'a> RecordView<'a> {
    pub fn from_value(record: &'a Value) -> Self {
        Self {
            agent: record.get("agent").and_then(Value::as_str).unwrap_or(""),
            provider: record.get("provider").and_then(Value::as_str).unwrap_or(""),
            model: record.get("model").and_then(Value::as_str).unwrap_or(""),
            quality: record.get("quality").and_then(Value::as_str).unwrap_or(""),
            usage_conflict: record.get("usageConflict").map(crate::normalize::truthy).unwrap_or(false),
            input_uncached: num(record, "inputUncached"),
            output: num(record, "output"),
            cache_read: num(record, "cacheRead"),
            cache_write: num(record, "cacheWrite"),
            reasoning: num(record, "reasoning"),
            total_tokens: num(record, "totalTokens"),
            request_input_tokens: num(record, "requestInputTokens"),
            cache_write_1h: record.get("cacheWrite1h").and_then(Value::as_i64),
            service_tier: record.get("serviceTier").and_then(Value::as_str),
        }
    }

    pub fn from_compact(r: &'a crate::ledger_db::CompactRecord) -> Self {
        Self {
            agent: &r.agent,
            provider: &r.provider,
            model: &r.model,
            quality: &r.quality,
            usage_conflict: r.usage_conflict,
            input_uncached: r.input_uncached,
            output: r.output,
            cache_read: r.cache_read,
            cache_write: r.cache_write,
            reasoning: r.reasoning,
            total_tokens: Some(r.total_tokens),
            request_input_tokens: r.request_input_tokens,
            cache_write_1h: r.cache_write_1h,
            service_tier: r.service_tier.as_deref(),
        }
    }

    #[inline]
    fn field_count(&self, field: &str) -> Option<f64> {
        match field {
            "inputUncached" => self.input_uncached,
            "output" => self.output,
            "cacheRead" => self.cache_read,
            "cacheWrite" => self.cache_write,
            "reasoning" => self.reasoning,
            _ => None,
        }
    }
}

fn quality_cause_view(record: &RecordView<'_>) -> String {
    if record.usage_conflict {
        return "conflict".to_string();
    }
    if record.quality != "partial" {
        return if record.quality.is_empty() { "partial".to_string() } else { record.quality.to_string() };
    }
    if record.input_uncached.is_none() {
        return "missing-inputUncached".to_string();
    }
    if record.output.is_none() {
        return "missing-output".to_string();
    }
    if record.reasoning.is_none() {
        return "missing-reasoning".to_string();
    }
    "partial".to_string()
}

fn num(record: &Value, field: &str) -> Option<f64> {
    record.get(field)?.as_f64().filter(|n| n.is_finite())
}

fn merged_rates(rates: &Value, extra: &Value, clear_tiers: bool) -> Value {
    let mut map = rates.as_object().cloned().unwrap_or_default();
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            map.insert(key.clone(), value.clone());
        }
    }
    if clear_tiers {
        map.insert("contextTiers".into(), Value::Null);
        map.insert("longContext".into(), Value::Null);
    }
    Value::Object(map)
}

fn strip_date_suffix(s: &str) -> &str {
    let b = s.as_bytes();
    if b.len() >= 11
        && b[b.len() - 11] == b'-'
        && b[b.len() - 6] == b'-'
        && b[b.len() - 3] == b'-'
        && b[b.len() - 10..b.len() - 6].iter().all(|c| c.is_ascii_digit())
        && b[b.len() - 5..b.len() - 3].iter().all(|c| c.is_ascii_digit())
        && b[b.len() - 2..].iter().all(|c| c.is_ascii_digit())
    {
        &s[..b.len() - 11]
    } else {
        s
    }
}

fn service_tier_base_model(model: Option<&str>) -> String {
    let Some(model) = model.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let lower = model.trim().to_lowercase();
    let tail = match lower.find('/') {
        Some(cut) => &lower[cut + 1..],
        None => lower.as_str(),
    };
    strip_date_suffix(tail).to_string()
}

pub fn cache_write_1h_rate_view(record: &RecordView<'_>, rates: &Value, is_manual: bool) -> Option<f64> {
    if is_manual {
        return rate_number(rates.get("cacheWrite"));
    }
    if let Some(r1h) = rate_number(rates.get("cacheWrite1h")) {
        return Some(r1h);
    }
    if rate_number(rates.get("cacheWrite")) == Some(0.0) {
        return Some(0.0);
    }
    let vendor = rates
        .get("billingProvider")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(record.provider);
    let is_claude = record.model.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("claude-"));
    if vendor == "anthropic" || is_claude {
        if let Some(inp) = rate_number(rates.get("inputUncached")) {
            return Some(inp * 2.0);
        }
    }
    rate_number(rates.get("cacheWrite"))
}

pub fn cache_write_1h_rate(record: &Value, rates: &Value, is_manual: bool) -> Option<f64> {
    cache_write_1h_rate_view(&RecordView::from_value(record), rates, is_manual)
}

pub fn service_tier_multiplier_view(record: &RecordView<'_>, rates: Option<&Value>, is_manual: bool) -> f64 {
    if is_manual {
        return 1.0;
    }
    let Some(tier) = record.service_tier.filter(|s| !s.is_empty() && *s != "standard") else {
        return 1.0;
    };
    let base = service_tier_base_model(if record.model.is_empty() { None } else { Some(record.model) });
    let tiers = &crate::model_rules::rules().service_tier_multipliers;
    match tier {
        "fast" => {
            if let Some(m) = rates.and_then(|r| rate_number(r.get("fastMultiplier"))) {
                return m;
            }
            if let Some(&m) = tiers.fast.exact.get(base.as_str()) {
                return m;
            }
            for rule in &tiers.fast.prefixes {
                if base.starts_with(rule.prefix.as_str()) {
                    return rule.multiplier;
                }
            }
            1.0
        }
        "flex" => {
            if let Some(m) = rates.and_then(|r| rate_number(r.get("flexMultiplier"))) {
                return m;
            }
            if tiers.flex.models.iter().any(|m| m == &base) {
                tiers.flex.multiplier
            } else {
                1.0
            }
        }
        "ultrafast" => {
            if let Some(m) = rates.and_then(|r| rate_number(r.get("ultrafastMultiplier"))) {
                return m;
            }
            if tiers.ultrafast.models.iter().any(|m| m == &base) {
                tiers.ultrafast.multiplier
            } else {
                1.0
            }
        }
        _ => 1.0,
    }
}

pub fn service_tier_multiplier(record: &Value, rates: Option<&Value>, is_manual: bool) -> f64 {
    service_tier_multiplier_view(&RecordView::from_value(record), rates, is_manual)
}

pub fn effective_rates_view(record: &RecordView<'_>, rates: &Value, is_manual: bool) -> Value {
    if is_manual {
        return rates.clone();
    }
    let request_input = record.request_input_tokens;
    let tiers = rates.get("contextTiers").and_then(|v| v.as_array());
    if let Some(tiers) = tiers.filter(|t| !t.is_empty()) {
        if let Some(request) = request_input {
            if let Some(tier) = tiers.iter().rev().find(|t| t.get("threshold").and_then(|v| v.as_f64()).map(|threshold| request > threshold).unwrap_or(false)) {
                return merged_rates(rates, tier.get("rates").unwrap_or(&Value::Null), true);
            }
        }
        return rates.clone();
    }
    if let Some(long) = rates.get("longContext").filter(|v| v.is_object()) {
        let threshold = rate_number(rates.get("longContextThreshold")).filter(|t| *t != 0.0).unwrap_or(272_000.0);
        if request_input.map(|r| r > threshold).unwrap_or(false) {
            return merged_rates(rates, long, true);
        }
    }
    rates.clone()
}

pub fn effective_rates(record: &Value, rates: &Value, is_manual: bool) -> Value {
    effective_rates_view(&RecordView::from_value(record), rates, is_manual)
}

fn evaluate_base_view(record: &RecordView<'_>, overrides: &Value, resolved: Option<&Value>) -> Eval {
    let manual = if overrides.as_object().is_some_and(|m| !m.is_empty()) {
        let key = format!("{}/{}", record.provider, record.model);
        overrides.get(&key).filter(|v| crate::normalize::truthy(v))
    } else {
        None
    };
    let rates = resolved.or(manual).or_else(|| {
        let key = format!("{}/{}", record.provider, record.model);
        catalog().get("models").and_then(|m| m.get(&key))
    });
    let Some(rates) = rates else { return unpriced("model-unpriced") };
    let is_manual = manual.is_some() || rates.get("provenance").and_then(|v| v.as_str()) == Some("manual");
    let provenance = rates.get("provenance").and_then(|v| v.as_str()).unwrap_or("");
    if manual.is_none() && UNVERIFIED.contains(&provenance) {
        return unpriced("price-unverified");
    }
    if record.quality != "measured" || record.usage_conflict {
        return incomplete(&quality_cause_view(record));
    }
    let tiers_slice = if is_manual {
        None
    } else {
        rates.get("contextTiers").and_then(|v| v.as_array()).filter(|t| !t.is_empty())
    };
    let request_input = record.request_input_tokens;
    if let Some(tiers) = tiers_slice {
        if let Some(request) = request_input {
            if let Some(tier) = tiers.iter().rev().find(|t| t.get("threshold").and_then(|v| v.as_f64()).map(|threshold| request > threshold).unwrap_or(false)) {
                let value = evaluate_base_view(record, overrides, Some(&merged_rates(rates, tier.get("rates").unwrap_or(&Value::Null), true)));
                return Eval { reason: if value.reason == "exact" { "long-context".to_string() } else { value.reason }, ..value };
            }
        }
    }
    let mut lower = 0.0;
    let mut upper = 0.0;
    let mut bounded = false;
    let mut reasoning_bounded = false;
    let free_model = rate_number(rates.get("inputUncached")) == Some(0.0)
        && rate_number(rates.get("output")) == Some(0.0)
        && rate_number(rates.get("cacheRead")).unwrap_or(0.0) == 0.0
        && rate_number(rates.get("cacheWrite")).unwrap_or(0.0) == 0.0;
    for field in FIELDS {
        let mut count = record.field_count(field);
        let mut rate = rate_number(rates.get(field));
        if free_model && (field == "cacheRead" || field == "cacheWrite") && rate.is_none() {
            rate = Some(0.0);
        }
        if count.is_none() {
            let billing_provider = rates.get("billingProvider").and_then(|v| v.as_str()).unwrap_or("");
            let write_free = ["openai", "deepseek", "google"].contains(&billing_provider)
                || ["openai", "deepseek", "google"].contains(&record.provider)
                || record.model.contains("deepseek")
                || record.model.contains("gemini");
            let write_in_input = (record.agent == "codex" && write_free)
                || (record.agent == "antigravity" && (write_free || billing_provider == "anthropic" || record.provider == "anthropic"));
            if field == "cacheWrite" && rate == Some(0.0) {
                count = Some(0.0);
            } else if field == "cacheWrite" && write_in_input {
                if rate.is_none() && !is_manual && write_free {
                    count = Some(0.0);
                    rate = Some(0.0);
                } else if let (Some(cw_rate), Some(in_rate)) = (rate.filter(|r| *r > 0.0), rate_number(rates.get("inputUncached"))) {
                    if cw_rate > in_rate {
                        bounded = true;
                        continue;
                    }
                    count = Some(0.0);
                } else {
                    return incomplete("missing-cacheWrite");
                }
            } else {
                return incomplete(&format!("missing-{field}"));
            }
        }
        let count = count.unwrap();
        if count > 0.0 && rate.is_none() {
            return unpriced("rate-missing");
        }
        let reasoning_rate = rate_number(rates.get("reasoning"));
        if field == "output" {
            if let Some(reasoning_rate) = reasoning_rate {
                if rate != Some(reasoning_rate) {
                    let rate = rate.unwrap_or(0.0);
                    match record.reasoning {
                        None => {
                            lower += count * rate.min(reasoning_rate);
                            upper += count * rate.max(reasoning_rate);
                            reasoning_bounded = true;
                        }
                        Some(reasoning) => {
                            if reasoning > count {
                                return incomplete("invalid-reasoning");
                            }
                            lower += (count - reasoning) * rate + reasoning * reasoning_rate;
                            upper = lower;
                        }
                    }
                    continue;
                }
            }
        }
        if field == "cacheWrite" && count > 0.0 {
            if let Some(write_1h_raw) = record.cache_write_1h.filter(|&v| v > 0) {
                let write_1h = count.min(write_1h_raw as f64);
                let write_5m = count - write_1h;
                let Some(rate_1h) = cache_write_1h_rate_view(record, rates, is_manual) else {
                    return unpriced("rate-missing");
                };
                let cost = write_5m * rate.unwrap_or(0.0) + write_1h * rate_1h;
                lower += cost;
                upper += cost;
                continue;
            }
        }
        lower += count * rate.unwrap_or(0.0);
        upper += count * rate.unwrap_or(0.0);
    }
    if bounded {
        let difference = record.input_uncached.unwrap_or(0.0) * (rate_number(rates.get("cacheWrite")).unwrap_or(0.0) - rate_number(rates.get("inputUncached")).unwrap_or(0.0));
        if difference > 0.0 {
            upper += difference;
        }
    }
    if let Some(tiers) = tiers_slice {
        if request_input.is_none() {
            let estimates: Vec<Eval> = tiers
                .iter()
                .map(|t| evaluate_base_view(record, overrides, Some(&merged_rates(rates, t.get("rates").unwrap_or(&Value::Null), true))))
                .collect();
            if estimates.iter().any(|v| v.lower.is_none()) {
                return unpriced("rate-missing");
            }
            let mut low = lower;
            let mut high = upper;
            for estimate in &estimates {
                low = low.min(estimate.lower.unwrap());
                high = high.max(estimate.upper.unwrap());
            }
            return Eval { reason: "context-unreported".to_string(), lower: Some(low), upper: Some(high), cause: None };
        }
    }
    let long = if is_manual || tiers_slice.is_some() { None } else { rates.get("longContext").filter(|v| v.is_object()) };
    if let Some(long) = long {
        let threshold = rate_number(rates.get("longContextThreshold")).filter(|t| *t != 0.0).unwrap_or(272_000.0);
        if request_input.map(|r| r > threshold).unwrap_or(false) {
            let old = evaluate_base_view(record, overrides, Some(&merged_rates(rates, long, true)));
            return Eval { reason: if old.reason == "exact" { "long-context".to_string() } else { old.reason }, ..old };
        }
        if request_input.is_none() {
            let high = evaluate_base_view(record, overrides, Some(&merged_rates(rates, long, true)));
            if high.lower.is_none() {
                return high;
            }
            return Eval {
                reason: "context-unreported".to_string(),
                lower: Some(lower.min(high.lower.unwrap())),
                upper: Some(upper.max(high.upper.unwrap())),
                cause: None,
            };
        }
    }
    if !is_manual {
        if let Some(multiplier) = rate_number(rates.get("offPeakMultiplier")).filter(|m| *m != 0.0) {
            return Eval { reason: "time-tariff-unreported".to_string(), lower: Some(lower * multiplier), upper: Some(upper), cause: None };
        }
    }
    Eval {
        reason: if reasoning_bounded { "reasoning-unreported" } else if bounded { "cache-write-unreported" } else { "exact" }.to_string(),
        lower: Some(lower),
        upper: Some(upper),
        cause: None,
    }
}

pub fn evaluate_view(record: &RecordView<'_>, overrides: &Value, resolved: Option<&Value>) -> Eval {
    let result = evaluate_base_view(record, overrides, resolved);
    if result.lower.is_none() {
        return result;
    }
    let manual = if overrides.as_object().is_some_and(|m| !m.is_empty()) {
        let key = format!("{}/{}", record.provider, record.model);
        overrides.get(&key).filter(|v| crate::normalize::truthy(v))
    } else {
        None
    };
    let rates = resolved.or(manual).or_else(|| {
        let key = format!("{}/{}", record.provider, record.model);
        catalog().get("models").and_then(|m| m.get(&key))
    });
    let is_manual = manual.is_some() || rates.and_then(|r| r.get("provenance")).and_then(|v| v.as_str()) == Some("manual");
    let mult = service_tier_multiplier_view(record, rates, is_manual);
    if mult == 1.0 {
        return result;
    }
    Eval {
        lower: result.lower.map(|v| v * mult),
        upper: result.upper.map(|v| v * mult),
        ..result
    }
}

pub fn evaluate(record: &Value, overrides: &Value, resolved: Option<&Value>) -> Eval {
    evaluate_view(&RecordView::from_value(record), overrides, resolved)
}

pub fn lower_bound_view(record: &RecordView<'_>, rates: &Value) -> Option<f64> {
    let mut total = 0.0;
    let mut any = false;
    let is_manual = rates.get("provenance").and_then(|v| v.as_str()) == Some("manual");
    for field in FIELDS {
        let count = record.field_count(field);
        let rate = rate_number(rates.get(field));
        if field == "cacheWrite" {
            if let (Some(count), Some(rate)) = (count, rate) {
                if count > 0.0 {
                    if let Some(write_1h_raw) = record.cache_write_1h.filter(|&v| v > 0) {
                        let write_1h = count.min(write_1h_raw as f64);
                        let write_5m = count - write_1h;
                        let rate_1h = cache_write_1h_rate_view(record, rates, is_manual).unwrap_or(rate);
                        total += write_5m * rate + write_1h * rate_1h;
                        any = true;
                        continue;
                    }
                }
            }
        }
        if let (Some(count), Some(rate)) = (count, rate) {
            if count > 0.0 {
                total += count * rate;
                any = true;
            }
        }
    }
    if !any {
        // Total-only fallback records (e.g. Codex `state_*.sqlite` `session-aggregate` rows where
        // original rollout JSONL files no longer exist and only `totalTokens` is recorded):
        // when input, output, and cache-read rates are all known, `totalTokens * min(r_in, r_out, r_cr)`
        // is a mathematically airtight conservative lower bound under the opt-in `partialLowerBound` mode.
        let all_buckets_absent = record.quality == "partial"
            && record.input_uncached.is_none()
            && record.output.is_none()
            && record.cache_read.is_none()
            && record.cache_write.is_none()
            && record.reasoning.is_none();
        if all_buckets_absent {
            if let (Some(tok), Some(r_in), Some(r_out), Some(r_cr)) = (
                record.total_tokens.filter(|t| t.is_finite() && *t > 0.0),
                rate_number(rates.get("inputUncached")),
                rate_number(rates.get("output")),
                rate_number(rates.get("cacheRead")),
            ) {
                let mut min_rate = r_in.min(r_out).min(r_cr);
                if let Some(r_cw) = rate_number(rates.get("cacheWrite")).filter(|r| *r > 0.0) {
                    min_rate = min_rate.min(r_cw);
                }
                total = tok * min_rate;
                any = true;
            }
        }
    }
    if !any {
        return None;
    }
    Some(total * service_tier_multiplier_view(record, Some(rates), is_manual))
}

pub fn lower_bound(record: &Value, rates: &Value) -> Option<f64> {
    lower_bound_view(&RecordView::from_value(record), rates)
}

pub fn price(record: &Value, overrides: &Value) -> Option<f64> {
    let value = evaluate(record, overrides, None);
    if value.lower == value.upper {
        value.lower
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lower_bound_floors_total_only_aggregate_without_altering_partial_buckets() {
        let rates = json!({
            "inputUncached": 1.25e-6,
            "output": 1e-5,
            "cacheRead": 1.25e-7,
            "cacheWrite": null,
            "provenance": "models-dev"
        });
        let agg = json!({
            "agent": "codex",
            "provider": "openai",
            "model": "gpt-5",
            "quality": "partial",
            "inputUncached": null,
            "output": null,
            "cacheRead": null,
            "cacheWrite": null,
            "totalTokens": 1_000_000.0
        });
        let floor = lower_bound(&agg, &rates).expect("total-only aggregate should get conservative floor");
        assert!((floor - 0.125).abs() < 1e-9, "expected 0.125, got {floor}");

        let partial = json!({
            "agent": "codex",
            "provider": "openai",
            "model": "gpt-5",
            "quality": "partial",
            "inputUncached": 1000.0,
            "output": null,
            "cacheRead": null,
            "cacheWrite": null,
            "totalTokens": 5000.0
        });
        let p_floor = lower_bound(&partial, &rates).expect("partial record should keep reported-bucket math");
        assert!((p_floor - 1000.0 * 1.25e-6).abs() < 1e-12, "expected 0.00125, got {p_floor}");

        let no_cr = json!({
            "inputUncached": 1.25e-6,
            "output": 1e-5,
            "cacheRead": null,
            "cacheWrite": null,
            "provenance": "models-dev"
        });
        assert!(lower_bound(&agg, &no_cr).is_none(), "missing cacheRead rate must keep total-only aggregate unpriced");

        let reasoning_only = json!({
            "agent": "codex",
            "provider": "openai",
            "model": "gpt-5",
            "quality": "measured",
            "inputUncached": null,
            "output": null,
            "cacheRead": null,
            "cacheWrite": null,
            "reasoning": 5.0,
            "totalTokens": 135.0
        });
        assert!(lower_bound(&reasoning_only, &rates).is_none(), "reasoning-only measured fixture must stay null");
    }
}
