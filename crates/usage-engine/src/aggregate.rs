use crate::pricing::Eval;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

pub const MAP_FIELDS: [&str; 7] = ["pricingReasons", "unpricedTokens", "incompleteTokens", "knownUsage", "knownRecords", "costParts", "perf"];
pub const PERF_FIELDS: [&str; 10] = [
    "durationMs",
    "durationRecords",
    "firstTokenMs",
    "firstTokenRecords",
    "decodeMs",
    "decodeRecords",
    "e2eMs",
    "e2eRecords",
    "decodeOutputTokens",
    "e2eOutputTokens",
];

pub const KNOWN_FIELDS: [&str; 6] = ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning", "outputPlain"];

fn bump_map(map: &mut Map<String, Value>, key: &str, amount: f64) {
    if let Some(entry) = map.get_mut(key) {
        let next = entry.as_f64().unwrap_or(0.0) + amount;
        *entry = json!(next);
    } else {
        map.insert(key.to_string(), json!(amount));
    }
}

pub fn add_perf_fields(
    perf: &mut Map<String, Value>,
    duration_ms: Option<f64>,
    first_token_ms: Option<f64>,
    output: Option<f64>,
    conflict: bool,
) {
    let Some(dur) = duration_ms.filter(|n| n.is_finite() && *n >= 1.0 && *n <= 3_600_000.0 && n.fract() == 0.0) else {
        return;
    };
    bump_map(perf, "durationMs", dur);
    bump_map(perf, "durationRecords", 1.0);
    let ft = first_token_ms.filter(|n| n.is_finite() && *n >= 1.0 && *n <= dur && n.fract() == 0.0);
    if let Some(ft) = ft {
        bump_map(perf, "firstTokenMs", ft);
        bump_map(perf, "firstTokenRecords", 1.0);
    }
    if conflict {
        return;
    }
    let Some(out) = output.filter(|n| n.is_finite() && *n >= 100.0) else {
        return;
    };
    if dur >= 1000.0 {
        bump_map(perf, "e2eMs", dur);
        bump_map(perf, "e2eRecords", 1.0);
        bump_map(perf, "e2eOutputTokens", out);
    }
    let Some(ft) = ft else { return };
    if dur - ft < 1000.0 {
        return;
    }
    bump_map(perf, "decodeMs", dur - ft);
    bump_map(perf, "decodeRecords", 1.0);
    bump_map(perf, "decodeOutputTokens", out);
}

pub fn add_perf(perf: &mut Map<String, Value>, record: &Value) {
    let dur = record.get("durationMs").and_then(|v| v.as_f64());
    let ft = record.get("firstTokenMs").and_then(|v| v.as_f64());
    let out = record.get("output").and_then(|v| v.as_f64());
    let conflict = record.get("usageConflict").map(crate::normalize::truthy).unwrap_or(false);
    add_perf_fields(perf, dur, ft, out, conflict);
}

pub fn merge_perf(target: &mut Map<String, Value>, source: Option<&Value>) {
    let Some(map) = source.and_then(|v| v.as_object()) else {
        return;
    };
    for key in PERF_FIELDS {
        if let Some(val) = map.get(key).and_then(|v| v.as_f64()).filter(|n| n.is_finite() && *n > 0.0) {
            bump_map(target, key, val);
        }
    }
}

fn num(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|n| n.is_finite())
}

fn bump_nested(row: &mut Map<String, Value>, map_key: &str, field: &str, amount: f64) {
    if let Some(obj) = row.get_mut(map_key).and_then(Value::as_object_mut) {
        bump_map(obj, field, amount);
    } else {
        let mut obj = Map::new();
        obj.insert(field.to_string(), json!(amount));
        row.insert(map_key.into(), Value::Object(obj));
    }
}

pub fn add(map: &mut Map<String, Value>, key: &str, base: &Value, record: &Value, estimate: &Eval, parts: &[f64; 4], savings: f64, lower_bound: bool) {
    let conflict = record.get("usageConflict").map(crate::normalize::truthy).unwrap_or(false);
    if !map.contains_key(key) {
        let mut row = base.as_object().cloned().unwrap_or_default();
        for field in ["agent", "entry", "provider", "model"] {
            row.insert(field.into(), record.get(field).cloned().unwrap_or(Value::Null));
        }
        for field in ["totalTokens", "inputUncached", "output", "cacheRead", "cacheWrite", "reasoning", "records", "pricedRecords", "pricedTokens", "estimatedCostUsd", "estimatedCostUpperUsd", "boundedTokens"] {
            row.insert(field.into(), json!(0));
        }
        for field in ["pricingReasons", "unpricedTokens", "incompleteTokens", "knownUsage", "knownRecords", "perf"] {
            row.insert(field.into(), json!({}));
        }
        row.insert("partialRecords".into(), json!(0));
        row.insert("costParts".into(), json!({"inputUncached": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0}));
        row.insert("cacheSavingsUsd".into(), json!(0));
        map.insert(key.to_string(), Value::Object(row));
    }
    let row = map.get_mut(key).unwrap().as_object_mut().unwrap();
    let total = num(record.get("totalTokens")).unwrap_or(0.0);
    let add_f64 = |row: &mut Map<String, Value>, field: &str, amount: f64| {
        if let Some(slot) = row.get_mut(field) {
            let current = slot.as_f64().unwrap_or(0.0);
            *slot = json!(current + amount);
        } else {
            row.insert(field.into(), json!(amount));
        }
    };
    add_f64(row, "totalTokens", total);
    add_f64(row, "records", 1.0);
    let quality = record.get("quality").and_then(|v| v.as_str()).unwrap_or("");
    if quality != "measured" || conflict {
        add_f64(row, "partialRecords", 1.0);
    }
    for field in ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"] {
        let incoming = num(record.get(field));
        if let Some(slot) = row.get_mut(field) {
            let current = slot.as_f64();
            let next = match (current, incoming) {
                (_, None) | (None, _) => None,
                _ if conflict => None,
                (Some(a), Some(b)) => Some(a + b),
            };
            *slot = json!(next);
        }
    }
    let output = num(record.get("output"));
    let reasoning = num(record.get("reasoning"));
    if !conflict {
        for field in KNOWN_FIELDS {
            let count = if field == "outputPlain" {
                match (output, reasoning) {
                    (Some(o), Some(re)) if re <= o => Some(o - re),
                    _ => None,
                }
            } else {
                num(record.get(field))
            };
            if let Some(count) = count {
                bump_nested(row, "knownUsage", field, count);
                bump_nested(row, "knownRecords", field, 1.0);
            }
        }
    }
    bump_nested(row, "pricingReasons", &estimate.reason, 1.0);
    if estimate.lower.is_none() {
        bump_nested(row, "unpricedTokens", &estimate.reason, total);
        if let Some(cause) = &estimate.cause {
            bump_nested(row, "incompleteTokens", cause, total);
        }
    }
    if let Some(lower) = estimate.lower {
        let upper = estimate.upper.unwrap_or(lower);
        add_f64(row, "estimatedCostUsd", lower);
        add_f64(row, "estimatedCostUpperUsd", upper);
        add_f64(row, "pricedRecords", 1.0);
        add_f64(row, "pricedTokens", total);
        if upper > lower || lower_bound {
            add_f64(row, "boundedTokens", total);
        }
        if let Some(cost_parts) = row.get_mut("costParts").and_then(Value::as_object_mut) {
            for (i, field) in ["inputUncached", "output", "cacheRead", "cacheWrite"].iter().enumerate() {
                bump_map(cost_parts, field, parts[i]);
            }
        }
        add_f64(row, "cacheSavingsUsd", savings);
    }
    if let Some(perf) = row.get_mut("perf").and_then(Value::as_object_mut) {
        add_perf(perf, record);
    } else {
        let mut perf = Map::new();
        add_perf(&mut perf, record);
        row.insert("perf".into(), Value::Object(perf));
    }
}

/// Zero-overhead typed accumulator matching `aggregate::add` + `finish_row` byte-for-byte.
#[derive(Clone)]
pub struct BucketAcc {
    pub agent: Value,
    pub entry: Value,
    pub provider: Value,
    pub model: Value,
    pub total_tokens: f64,
    pub tokens: [Option<f64>; 5], // inputUncached, output, cacheRead, cacheWrite, reasoning
    pub records: f64,
    pub partial_records: f64,
    pub priced_records: f64,
    pub priced_tokens: f64,
    pub estimated_cost_usd: f64,
    pub estimated_cost_upper_usd: f64,
    pub bounded_tokens: f64,
    pub cost_parts: [f64; 4],
    pub cache_savings_usd: f64,
    pub known_usage: [f64; 6],
    pub known_records: [f64; 6],
    pub known_present: [bool; 6],
    pub known_order: Vec<u8>,
    pub pricing_reasons: IndexMap<String, f64>,
    pub unpriced_tokens: IndexMap<String, f64>,
    pub incomplete_tokens: IndexMap<String, f64>,
    pub perf: [f64; 10],
    pub perf_present: [bool; 10],
    pub perf_order: Vec<u8>,
}

impl BucketAcc {
    pub fn from_record(record: &Value) -> Self {
        Self::new(
            record.get("agent").cloned().unwrap_or(Value::Null),
            record.get("entry").cloned().unwrap_or(Value::Null),
            record.get("provider").cloned().unwrap_or(Value::Null),
            record.get("model").cloned().unwrap_or(Value::Null),
        )
    }

    pub fn new(agent: Value, entry: Value, provider: Value, model: Value) -> Self {
        Self {
            agent,
            entry,
            provider,
            model,
            total_tokens: 0.0,
            tokens: [Some(0.0); 5],
            records: 0.0,
            partial_records: 0.0,
            priced_records: 0.0,
            priced_tokens: 0.0,
            estimated_cost_usd: 0.0,
            estimated_cost_upper_usd: 0.0,
            bounded_tokens: 0.0,
            cost_parts: [0.0; 4],
            cache_savings_usd: 0.0,
            known_usage: [0.0; 6],
            known_records: [0.0; 6],
            known_present: [false; 6],
            known_order: Vec::with_capacity(6),
            pricing_reasons: IndexMap::new(),
            unpriced_tokens: IndexMap::new(),
            incomplete_tokens: IndexMap::new(),
            perf: [0.0; 10],
            perf_present: [false; 10],
            perf_order: Vec::with_capacity(10),
        }
    }

    #[inline]
    fn bump_perf(&mut self, idx: usize, amount: f64) {
        if !self.perf_present[idx] {
            self.perf_present[idx] = true;
            self.perf_order.push(idx as u8);
        }
        self.perf[idx] += amount;
    }

    #[inline]
    fn bump_known(&mut self, idx: usize, count: f64) {
        if !self.known_present[idx] {
            self.known_present[idx] = true;
            self.known_order.push(idx as u8);
        }
        self.known_usage[idx] += count;
        self.known_records[idx] += 1.0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_fields(
        &mut self,
        total_tokens: f64,
        tokens: [Option<f64>; 5],
        quality: &str,
        conflict: bool,
        duration_ms: Option<f64>,
        first_token_ms: Option<f64>,
        estimate: &Eval,
        parts: &[f64; 4],
        savings: f64,
        lower_bound: bool,
    ) {
        self.total_tokens += total_tokens;
        self.records += 1.0;
        if quality != "measured" || conflict {
            self.partial_records += 1.0;
        }
        for i in 0..5 {
            self.tokens[i] = match (self.tokens[i], tokens[i]) {
                (_, None) | (None, _) => None,
                _ if conflict => None,
                (Some(a), Some(b)) => Some(a + b),
            };
        }
        if !conflict {
            for i in 0..5 {
                if let Some(count) = tokens[i] {
                    self.bump_known(i, count);
                }
            }
            if let (Some(o), Some(re)) = (tokens[1], tokens[4]) {
                if re <= o {
                    self.bump_known(5, o - re);
                }
            }
        }
        *self.pricing_reasons.entry(estimate.reason.clone()).or_insert(0.0) += 1.0;
        if estimate.lower.is_none() {
            *self.unpriced_tokens.entry(estimate.reason.clone()).or_insert(0.0) += total_tokens;
            if let Some(cause) = &estimate.cause {
                *self.incomplete_tokens.entry(cause.clone()).or_insert(0.0) += total_tokens;
            }
        }
        if let Some(lower) = estimate.lower {
            let upper = estimate.upper.unwrap_or(lower);
            self.estimated_cost_usd += lower;
            self.estimated_cost_upper_usd += upper;
            self.priced_records += 1.0;
            self.priced_tokens += total_tokens;
            if upper > lower || lower_bound {
                self.bounded_tokens += total_tokens;
            }
            for i in 0..4 {
                self.cost_parts[i] += parts[i];
            }
            self.cache_savings_usd += savings;
        }
        if let Some(dur) = duration_ms.filter(|n| n.is_finite() && *n >= 1.0 && *n <= 3_600_000.0 && n.fract() == 0.0) {
            self.bump_perf(0, dur);
            self.bump_perf(1, 1.0);
            let ft = first_token_ms.filter(|n| n.is_finite() && *n >= 1.0 && *n <= dur && n.fract() == 0.0);
            if let Some(ft) = ft {
                self.bump_perf(2, ft);
                self.bump_perf(3, 1.0);
            }
            if !conflict {
                if let Some(out) = tokens[1].filter(|n| n.is_finite() && *n >= 100.0) {
                    if dur >= 1000.0 {
                        self.bump_perf(6, dur);
                        self.bump_perf(7, 1.0);
                        self.bump_perf(9, out);
                    }
                    if let Some(ft) = ft {
                        if dur - ft >= 1000.0 {
                            self.bump_perf(4, dur - ft);
                            self.bump_perf(5, 1.0);
                            self.bump_perf(8, out);
                        }
                    }
                }
            }
        }
    }

    pub fn add_compact(&mut self, record: &crate::ledger_db::CompactRecord, estimate: &Eval, parts: &[f64; 4], savings: f64, lower_bound: bool) {
        let tokens = [
            record.input_uncached,
            record.output,
            record.cache_read,
            record.cache_write,
            record.reasoning,
        ];
        self.add_fields(
            record.total_tokens,
            tokens,
            &record.quality,
            record.usage_conflict,
            record.duration_ms,
            record.first_token_ms,
            estimate,
            parts,
            savings,
            lower_bound,
        );
    }

    pub fn add_record(&mut self, record: &Value, estimate: &Eval, parts: &[f64; 4], savings: f64, lower_bound: bool) {
        let conflict = record.get("usageConflict").map(crate::normalize::truthy).unwrap_or(false);
        let total = num(record.get("totalTokens")).unwrap_or(0.0);
        let quality = record.get("quality").and_then(|v| v.as_str()).unwrap_or("");
        let tokens = [
            num(record.get("inputUncached")),
            num(record.get("output")),
            num(record.get("cacheRead")),
            num(record.get("cacheWrite")),
            num(record.get("reasoning")),
        ];
        let dur = num(record.get("durationMs"));
        let ft = num(record.get("firstTokenMs"));
        self.add_fields(total, tokens, quality, conflict, dur, ft, estimate, parts, savings, lower_bound);
    }

    pub fn into_value(self, date: &str, hour: Option<u32>, semantics: Value) -> Value {
        let mut row = Map::with_capacity(28);
        row.insert("date".into(), json!(date));
        if let Some(hour) = hour {
            row.insert("hour".into(), json!(hour));
        }
        row.insert("agent".into(), self.agent);
        row.insert("entry".into(), self.entry);
        row.insert("provider".into(), self.provider);
        row.insert("model".into(), self.model);
        row.insert("totalTokens".into(), json!(self.total_tokens));
        row.insert("inputUncached".into(), json!(self.tokens[0]));
        row.insert("output".into(), json!(self.tokens[1]));
        row.insert("cacheRead".into(), json!(self.tokens[2]));
        row.insert("cacheWrite".into(), json!(self.tokens[3]));
        row.insert("reasoning".into(), json!(self.tokens[4]));
        row.insert("records".into(), json!(self.records));
        row.insert("pricedRecords".into(), json!(self.priced_records));
        row.insert("pricedTokens".into(), json!(self.priced_tokens));
        let has_priced = self.priced_records != 0.0;
        row.insert("estimatedCostUsd".into(), if has_priced { json!(self.estimated_cost_usd) } else { Value::Null });
        row.insert("estimatedCostUpperUsd".into(), if has_priced { json!(self.estimated_cost_upper_usd) } else { Value::Null });
        row.insert("boundedTokens".into(), json!(self.bounded_tokens));
        let to_map = |m: IndexMap<String, f64>| -> Value {
            let mut out = Map::with_capacity(m.len());
            for (k, v) in m {
                out.insert(k, json!(v));
            }
            Value::Object(out)
        };
        row.insert("pricingReasons".into(), to_map(self.pricing_reasons));
        row.insert("unpricedTokens".into(), to_map(self.unpriced_tokens));
        row.insert("incompleteTokens".into(), to_map(self.incomplete_tokens));
        let mut ku = Map::with_capacity(self.known_order.len());
        let mut kr = Map::with_capacity(self.known_order.len());
        for idx in self.known_order {
            let i = idx as usize;
            ku.insert(KNOWN_FIELDS[i].into(), json!(self.known_usage[i]));
            kr.insert(KNOWN_FIELDS[i].into(), json!(self.known_records[i]));
        }
        row.insert("knownUsage".into(), Value::Object(ku));
        row.insert("knownRecords".into(), Value::Object(kr));
        let mut perf = Map::with_capacity(self.perf_order.len());
        for idx in self.perf_order {
            let i = idx as usize;
            perf.insert(PERF_FIELDS[i].into(), json!(self.perf[i]));
        }
        row.insert("perf".into(), Value::Object(perf));
        row.insert("partialRecords".into(), json!(self.partial_records));
        row.insert(
            "costParts".into(),
            if has_priced {
                json!({
                    "inputUncached": self.cost_parts[0],
                    "output": self.cost_parts[1],
                    "cacheRead": self.cost_parts[2],
                    "cacheWrite": self.cost_parts[3],
                })
            } else {
                Value::Null
            },
        );
        row.insert("cacheSavingsUsd".into(), if has_priced { json!(self.cache_savings_usd) } else { Value::Null });
        row.insert("semantics".into(), semantics);
        Value::Object(row)
    }
}