use crate::agent_catalog::custom_id;
use crate::model_aliases::{keyword_key, keyword_signatures, signature};
use crate::pricing::{
    cache_write_1h_rate_view, effective_rates_view, evaluate_view, lower_bound_view,
    service_tier_multiplier_view, Eval, RecordView,
};
use crate::runtime_catalog;
use crate::usage_projection::FullEstimate;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

const UNVERIFIED: [&str; 2] = ["reference-unverified", "official-thirdparty-unverified"];
const NO_FLOOR: [&str; 3] = ["conflict", "invalid-cache", "invalid-reasoning"];

struct ResolvedPrice {
    rates: Option<Value>,
    merged_rates: Option<Value>,
    is_manual: bool,
    is_fallback: bool,
    has_tiers: bool,
    r_in: f64,
    r_out: f64,
    r_cr: f64,
    r_cw: f64,
    raw: Value,
}

#[derive(Clone)]
pub struct Pricing {
    pub overrides: Arc<Value>,
    pub model_catalog: Arc<Value>,
    pub billing: Arc<Value>,
    case_catalog: Option<Arc<HashMap<String, Option<String>>>>,
    kw_cache: HashMap<(String, String, bool, bool), Option<String>>,
    resolved_cache: HashMap<String, Arc<ResolvedPrice>>,
    key_buf: String,
    multiplier_cache: Arc<HashMap<String, f64>>,
    partial_lower_bound: bool,
}

fn truthy(value: Option<&Value>) -> bool {
    value.map(crate::normalize::truthy).unwrap_or(false)
}

fn with_manual(rates: &Value) -> Value {
    let mut map = rates.as_object().cloned().unwrap_or_default();
    map.insert("provenance".into(), json!("manual"));
    Value::Object(map)
}

fn inferred_vendor(model: &str) -> Option<&'static str> {
    let lower = model.to_ascii_lowercase();
    if lower.starts_with("gpt-")
        || (lower.starts_with('o')
            && lower.as_bytes().get(1).is_some_and(|c| c.is_ascii_digit() && *c != b'0'))
    {
        Some("openai")
    } else if lower.starts_with("claude-") {
        Some("anthropic")
    } else if lower.starts_with("gemini-") {
        Some("google")
    } else if lower.starts_with("mimo-") {
        Some("xiaomi")
    } else if lower.starts_with("deepseek-") {
        Some("deepseek")
    } else if lower.starts_with("glm-") {
        Some("zai")
    } else if lower.starts_with("minimax-") {
        Some("minimax")
    } else if lower.starts_with("hy") && lower.as_bytes().get(2).is_some_and(|c| c.is_ascii_digit()) {
        Some("tencent-tokenhub")
    } else if lower.starts_with("space-bunny") {
        Some("opencode-go")
    } else {
        None
    }
}

fn official_rank(target: &str) -> usize {
    let two = target.split('/').take(2).collect::<Vec<_>>().join("/");
    let first = target.split('/').next().unwrap_or("");
    const ORDER: [&str; 14] = [
        "google", "openai", "anthropic", "deepseek", "xiaomi", "mimo", "zai", "minimax",
        "tencent-tokenhub", "opencode-go", "opencode", "kenari", "kilo/google", "kilo",
    ];
    ORDER
        .iter()
        .position(|p| *p == two)
        .or_else(|| ORDER.iter().position(|p| *p == first))
        .unwrap_or(99)
}

impl Pricing {
    pub fn new(overrides: Value, model_catalog: Value, billing: Value) -> Self {
        Self::from_shared(
            Arc::new(overrides),
            Arc::new(model_catalog),
            Arc::new(billing),
        )
    }

    pub fn from_shared(
        overrides: Arc<Value>,
        model_catalog: Arc<Value>,
        billing: Arc<Value>,
    ) -> Self {
        let partial_lower_bound = truthy(billing.get("partialLowerBound"));
        let mut multiplier_cache = HashMap::new();
        if let Some(defaults) = billing.get("defaults").and_then(|d| d.as_object()) {
            for (agent, entry) in defaults {
                if let Some(m) = entry.get("multiplier").and_then(|v| v.as_f64()) {
                    multiplier_cache.insert(agent.clone(), m);
                }
            }
        }
        Pricing {
            overrides,
            model_catalog,
            billing,
            case_catalog: None,
            kw_cache: HashMap::new(),
            resolved_cache: HashMap::new(),
            key_buf: String::with_capacity(64),
            multiplier_cache: Arc::new(multiplier_cache),
            partial_lower_bound,
        }
    }

    fn resolve_keyword_target_parts(
        &mut self,
        provider: &str,
        model: &str,
        need_read: bool,
        need_write: bool,
    ) -> Option<Value> {
        let lower = model.to_ascii_lowercase();
        if model.is_empty() || lower == "unknown" {
            return None;
        }
        let sig = signature(model);
        let stripped_ag = lower.starts_with("antigravity-") || lower.starts_with("agy-");
        let kws: Vec<String> = keyword_signatures(model)
            .into_iter()
            .filter(|kw| stripped_ag || sig.as_deref() != Some(kw.as_str()))
            .collect();
        if kws.is_empty() {
            return None;
        }
        let cache_key = (model.to_string(), provider.to_string(), need_read, need_write);
        if let Some(cached) = self.kw_cache.get(&cache_key) {
            return cached.as_deref().and_then(|chosen| {
                self.model_catalog
                    .get(chosen)
                    .map(|rates| json!({"rates": rates.clone(), "origin": "model-id", "target": chosen}))
            });
        }
        let is_free = lower.ends_with("free");
        let bare = lower
            .strip_prefix("antigravity-")
            .or_else(|| lower.strip_prefix("agy-"))
            .unwrap_or(&lower);
        let vendor = inferred_vendor(bare);
        let catalog = &self.model_catalog;
        let mut buckets: Vec<Vec<&str>> = vec![Vec::new(); kws.len()];
        if let Some(obj) = catalog.as_object() {
            for (id, r) in obj {
                let prov = r.get("provenance").and_then(|v| v.as_str()).unwrap_or("");
                let ok_rates = r.get("inputUncached").and_then(|v| v.as_f64()).is_some_and(f64::is_finite)
                    && r.get("output").and_then(|v| v.as_f64()).is_some_and(f64::is_finite);
                if !ok_rates || UNVERIFIED.contains(&prov) {
                    continue;
                }
                let raw_model = id.split_once('/').map_or(id.as_str(), |(_, m)| m);
                if let Some(base) = keyword_key(raw_model) {
                    let kw: String = base.chars().filter(|c| !matches!(c, '.' | '_' | ':' | '-')).collect();
                    if !kw.is_empty() {
                        for (idx, target_kw) in kws.iter().enumerate() {
                            if *target_kw == kw {
                                buckets[idx].push(id.as_str());
                            }
                        }
                    }
                }
            }
        }
        for candidates in buckets {
            if candidates.is_empty() {
                continue;
            }
            let zero_only: Vec<&str> = if is_free {
                candidates
                    .iter()
                    .copied()
                    .filter(|id| {
                        let r = &catalog[*id];
                        r.get("inputUncached").and_then(|v| v.as_f64()) == Some(0.0)
                            && r.get("output").and_then(|v| v.as_f64()) == Some(0.0)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let mut pool: Vec<&str> = if zero_only.is_empty() {
                candidates
            } else {
                zero_only
            };
            pool.sort_by(|a, b| {
                let rank = |id: &str| {
                    let r = &catalog[id];
                    let p = id.split('/').next().unwrap_or("");
                    let missing_write = usize::from(
                        need_write && !r.get("cacheWrite").and_then(|v| v.as_f64()).is_some_and(f64::is_finite),
                    ) * 2;
                    let missing_read = usize::from(
                        need_read && !r.get("cacheRead").and_then(|v| v.as_f64()).is_some_and(f64::is_finite),
                    );
                    let same_provider = if p == provider {
                        0usize
                    } else if vendor == Some(p) {
                        1usize
                    } else {
                        2usize
                    };
                    (missing_write + missing_read, same_provider, official_rank(id))
                };
                rank(a).cmp(&rank(b)).then_with(|| crate::collate::compare(a, b))
            });
            if let Some(&chosen_ref) = pool.first() {
                let chosen = chosen_ref.to_string();
                let rates = catalog.get(&chosen)?.clone();
                self.kw_cache.insert(cache_key, Some(chosen.clone()));
                return Some(json!({"rates": rates, "origin": "model-id", "target": chosen}));
            }
        }
        self.kw_cache.insert(cache_key, None);
        None
    }

    fn resolve_own_parts(
        &mut self,
        agent: &str,
        provider: &str,
        model: &str,
        need_read: bool,
        need_write: bool,
    ) -> Value {
        let key = format!("{provider}/{model}");
        let defaults = self.billing.get("defaults").and_then(|d| d.get(agent));
        if let Some(override_rates) = self.overrides.get(&key).filter(|v| v.is_object()) {
            return json!({"rates": with_manual(override_rates), "origin": "manual", "target": key});
        }
        let mapped = self.billing.get("mappings").and_then(|m| m.get(&key)).and_then(|v| v.as_str());
        let default_model = defaults.filter(|d| d.get("mode").and_then(|m| m.as_str()) == Some("default")).and_then(|d| d.get("model")).and_then(|m| m.as_str());
        let target = mapped.or(default_model);
        if let Some(target) = target {
            let rates = match self.overrides.get(target).filter(|v| v.is_object()) {
                Some(override_rates) => with_manual(override_rates),
                None => self.model_catalog.get(target).cloned().unwrap_or(Value::Null),
            };
            return json!({"rates": rates, "origin": if mapped.is_some() { "mapped" } else { "default-model" }, "target": target});
        }
        let own = self.model_catalog.get(&key);
        if let Some(own) = own {
            if own.get("provenance").and_then(|v| v.as_str()) != Some("reference-unverified") {
                return json!({"rates": own, "origin": own.get("provenance"), "target": key});
            }
        }
        if custom_id(agent) {
            return json!({"rates": null, "origin": "unpriced", "target": key});
        }
        let vendor = inferred_vendor(model);
        let mut candidate = if self.model_catalog.get(model).is_some() {
            Some(model.to_string())
        } else {
            vendor.map(|v| format!("{v}/{model}"))
        };
        if vendor == Some("xiaomi")
            && candidate.as_ref().is_none_or(|c| self.model_catalog.get(c).is_none())
        {
            let mimo_key = format!("mimo/{model}");
            if self.model_catalog.get(&mimo_key).is_some() {
                candidate = Some(mimo_key);
            }
        }
        if let Some(candidate_key) = &candidate {
            if self.model_catalog.get(candidate_key).is_none() {
                if self.case_catalog.is_none() {
                    let mut case_map: HashMap<String, Option<String>> = HashMap::new();
                    for id in self.model_catalog.as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
                        let lower_id = id.to_ascii_lowercase();
                        case_map.entry(lower_id).and_modify(|e| *e = None).or_insert(Some(id.clone()));
                    }
                    self.case_catalog = Some(Arc::new(case_map));
                }
                let looked = self.case_catalog.as_ref().unwrap().get(&candidate_key.to_ascii_lowercase()).cloned().flatten();
                candidate = Some(looked.unwrap_or_else(|| candidate_key.clone()));
            }
        }
        let rates = candidate.as_ref().and_then(|c| self.model_catalog.get(c)).cloned();
        match rates {
            Some(rates) if rates.get("provenance").and_then(|v| v.as_str()) != Some("reference-unverified") => {
                json!({"rates": rates, "origin": "model-id", "target": candidate})
            }
            _ => {
                if let Some(found) = self.resolve_keyword_target_parts(provider, model, need_read, need_write) {
                    return found;
                }
                let own = self.model_catalog.get(&key);
                json!({"rates": own, "origin": own.and_then(|o| o.get("provenance")).and_then(|p| p.as_str()).unwrap_or("unpriced"), "target": key})
            }
        }
    }

    fn resolve_cached_view(&mut self, record: &RecordView<'_>) -> Arc<ResolvedPrice> {
        let need_read = record.cache_read.unwrap_or(0.0) > 0.0;
        let need_write = record.cache_write.unwrap_or(0.0) > 0.0;
        self.key_buf.clear();
        self.key_buf.push_str(record.agent);
        self.key_buf.push('\0');
        self.key_buf.push_str(record.provider);
        self.key_buf.push('\0');
        self.key_buf.push_str(record.model);
        self.key_buf.push(if need_read { '1' } else { '0' });
        self.key_buf.push(if need_write { '1' } else { '0' });
        if let Some(cached) = self.resolved_cache.get(self.key_buf.as_str()) {
            return Arc::clone(cached);
        }
        let cache_key = self.key_buf.clone();
        let own = self.resolve_own_parts(record.agent, record.provider, record.model, need_read, need_write);
        let fallback = self.billing.get("fallback").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let own_rates = own.get("rates").filter(|v| v.is_object());
        let own_verified = own_rates.map(|r| !UNVERIFIED.contains(&r.get("provenance").and_then(|p| p.as_str()).unwrap_or(""))).unwrap_or(false);
        let raw = if let Some(fallback) = fallback {
            if own_rates.is_some() && own_verified {
                own
            } else {
                let rates = match self.overrides.get(fallback).filter(|v| v.is_object()) {
                    Some(override_rates) => with_manual(override_rates),
                    None => self.model_catalog.get(fallback).cloned().unwrap_or(Value::Null),
                };
                if rates.is_object() {
                    json!({"rates": rates, "origin": "fallback", "target": fallback})
                } else {
                    own
                }
            }
        } else {
            own
        };
        let rates = raw.get("rates").filter(|v| v.is_object()).cloned();
        let is_manual = rates
            .as_ref()
            .and_then(|r| r.get("provenance"))
            .and_then(|v| v.as_str())
            == Some("manual");
        let is_fallback = raw.get("origin").and_then(|v| v.as_str()) == Some("fallback");
        let has_tiers = !is_manual
            && rates.as_ref().is_some_and(|r| {
                r.get("contextTiers")
                    .and_then(|v| v.as_array())
                    .is_some_and(|t| !t.is_empty())
                    || r.get("longContext").is_some_and(Value::is_object)
            });
        let extract_rate = |field: &str| {
            rates
                .as_ref()
                .and_then(|r| r.get(field))
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite())
                .unwrap_or(0.0)
        };
        let r_in = extract_rate("inputUncached");
        let r_out = extract_rate("output");
        let r_cr = extract_rate("cacheRead");
        let r_cw = extract_rate("cacheWrite");
        let merged_rates = rates.as_ref().map(|r| {
            let mut merged = r.as_object().cloned().unwrap_or_default();
            let billing_provider = raw
                .get("target")
                .and_then(|t| t.as_str())
                .and_then(|t| t.split('/').next())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| record.provider.to_owned());
            merged.insert("billingProvider".into(), json!(billing_provider));
            Value::Object(merged)
        });
        let entry = Arc::new(ResolvedPrice {
            rates,
            merged_rates,
            is_manual,
            is_fallback,
            has_tiers,
            r_in,
            r_out,
            r_cr,
            r_cw,
            raw,
        });
        self.resolved_cache.insert(cache_key, Arc::clone(&entry));
        entry
    }

    pub fn resolve_price(&mut self, record: &Value) -> Value {
        self.resolve_cached_view(&RecordView::from_value(record)).raw.clone()
    }

    pub fn estimate_view(&mut self, record: &RecordView<'_>) -> FullEstimate {
        self.estimate_view_with_fallback(record).0
    }

    pub fn estimate_view_with_fallback(&mut self, record: &RecordView<'_>) -> (FullEstimate, bool) {
        let resolved = self.resolve_cached_view(record);
        let is_fallback_rate = resolved.is_fallback;
        let empty = Value::Object(Map::new());
        let mut eval = match &resolved.merged_rates {
            Some(merged) => evaluate_view(record, &empty, Some(merged)),
            None => Eval {
                reason: "model-unpriced".to_owned(),
                lower: None,
                upper: None,
                cause: None,
            },
        };
        let mut is_lower_bound = false;
        if self.partial_lower_bound
            && eval.reason == "usage-incomplete"
            && !NO_FLOOR.contains(&eval.cause.as_deref().unwrap_or(""))
        {
            if let Some(rates) = &resolved.rates {
                if let Some(floor) = lower_bound_view(record, rates) {
                    eval.lower = Some(floor);
                    eval.upper = Some(floor);
                    eval.reason = "usage-lower-bound".to_owned();
                    is_lower_bound = true;
                }
            }
        }
        let multiplier = self.multiplier_cache.get(record.agent).copied().unwrap_or(1.0);
        let mut parts_arr = [0.0f64; 4];
        let mut savings = 0.0f64;
        if let Some(raw_lower) = eval.lower {
            let lower = raw_lower * multiplier;
            let upper = eval.upper.unwrap_or(raw_lower) * multiplier;
            eval.lower = Some(lower);
            eval.upper = Some(upper);
            let base_rates = resolved.rates.as_ref().unwrap();
            let is_manual = resolved.is_manual;
            let owned_eff;
            let (eff_rates, r_in, r_out, r_cr, r_cw) = if resolved.has_tiers {
                owned_eff = effective_rates_view(record, base_rates, is_manual);
                let rate = |field: &str| {
                    owned_eff
                        .get(field)
                        .and_then(|v| v.as_f64())
                        .filter(|n| n.is_finite())
                        .unwrap_or(0.0)
                };
                (
                    &owned_eff,
                    rate("inputUncached"),
                    rate("output"),
                    rate("cacheRead"),
                    rate("cacheWrite"),
                )
            } else {
                (
                    base_rates,
                    resolved.r_in,
                    resolved.r_out,
                    resolved.r_cr,
                    resolved.r_cw,
                )
            };
            let cw_tokens = record.cache_write.unwrap_or(0.0);
            let write_1h = record
                .cache_write_1h
                .filter(|&v| v > 0)
                .map(|v| (v as f64).min(cw_tokens))
                .unwrap_or(0.0);
            let write_5m = cw_tokens - write_1h;
            let rate_1h = if write_1h > 0.0 {
                cache_write_1h_rate_view(record, eff_rates, is_manual)
                    .filter(|n| n.is_finite())
                    .unwrap_or(r_cw)
            } else {
                r_cw
            };
            let cw_cost = write_5m * r_cw + write_1h * rate_1h;
            let w0 = record.input_uncached.unwrap_or(0.0) * r_in;
            let w1 = record.output.unwrap_or(0.0) * r_out;
            let w2 = record.cache_read.unwrap_or(0.0) * r_cr;
            let w3 = cw_cost;
            let weight = w0 + w1 + w2 + w3;
            if weight > 0.0 {
                parts_arr = [
                    lower * w0 / weight,
                    lower * w1 / weight,
                    lower * w2 / weight,
                    lower * w3 / weight,
                ];
            }
            let cr_save = record.cache_read.unwrap_or(0.0) * (r_in - r_cr).max(0.0);
            let cw_premium = (cw_cost - cw_tokens * r_in).max(0.0);
            let tier_mult = service_tier_multiplier_view(record, Some(base_rates), is_manual);
            savings = (cr_save - cw_premium) * multiplier * tier_mult;
        }
        let has_lower = eval.lower.is_some();
        (
            FullEstimate {
                eval,
                parts: parts_arr,
                savings,
                lower_bound: is_lower_bound,
            },
            is_fallback_rate && has_lower,
        )
    }

    pub fn estimate_compact(&mut self, record: &crate::ledger_db::CompactRecord) -> FullEstimate {
        self.estimate_view(&RecordView::from_compact(record))
    }

    pub fn estimate_compact_with_fallback(
        &mut self,
        record: &crate::ledger_db::CompactRecord,
    ) -> (FullEstimate, bool) {
        self.estimate_view_with_fallback(&RecordView::from_compact(record))
    }

    pub fn estimate_full(&mut self, record: &Value) -> FullEstimate {
        self.estimate_view(&RecordView::from_value(record))
    }

    pub fn estimate(&mut self, record: &Value) -> Value {
        let view = RecordView::from_value(record);
        let (full, is_fallback) = self.estimate_view_with_fallback(&view);
        let mut estimate = full.eval.to_value();
        let object = estimate.as_object_mut().unwrap();
        if full.lower_bound {
            object.insert("lowerBound".into(), json!(true));
        }
        if is_fallback {
            object.insert("fallback".into(), json!(true));
        }
        if full.eval.lower.is_some() {
            object.insert(
                "parts".into(),
                json!({
                    "inputUncached": full.parts[0],
                    "output": full.parts[1],
                    "cacheRead": full.parts[2],
                    "cacheWrite": full.parts[3],
                }),
            );
            object.insert("savings".into(), json!(full.savings));
        }
        estimate
    }
}

pub fn to_full_estimate(estimate: &Value) -> FullEstimate {
    let parts = [
        estimate.get("parts").and_then(|p| p.get("inputUncached")).and_then(|v| v.as_f64()).unwrap_or(0.0),
        estimate.get("parts").and_then(|p| p.get("output")).and_then(|v| v.as_f64()).unwrap_or(0.0),
        estimate.get("parts").and_then(|p| p.get("cacheRead")).and_then(|v| v.as_f64()).unwrap_or(0.0),
        estimate.get("parts").and_then(|p| p.get("cacheWrite")).and_then(|v| v.as_f64()).unwrap_or(0.0),
    ];
    FullEstimate {
        eval: Eval {
            reason: estimate.get("reason").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            lower: estimate.get("lower").and_then(|v| v.as_f64()),
            upper: estimate.get("upper").and_then(|v| v.as_f64()),
            cause: estimate.get("cause").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        parts,
        savings: estimate.get("savings").and_then(|v| v.as_f64()).unwrap_or(0.0),
        lower_bound: estimate.get("lowerBound") == Some(&json!(true)),
    }
}

pub fn valid_price_target(key: &Value, overrides: &Value, models: &Value) -> bool {
    let Some(key) = key.as_str() else { return false };
    let rates = overrides.get(key).or_else(|| models.get(key));
    match rates {
        Some(rates) => !UNVERIFIED.contains(&rates.get("provenance").and_then(|p| p.as_str()).unwrap_or("")),
        None => false,
    }
}

pub fn check_price_references(billing: &Value, current: (&Value, &Value), next: (&Value, &Value)) -> Result<(), String> {
    let mut targets: Vec<Value> = billing.get("mappings").and_then(|m| m.as_object()).map(|m| m.values().cloned().collect()).unwrap_or_default();
    if let Some(defaults) = billing.get("defaults").and_then(|d| d.as_object()) {
        for entry in defaults.values() {
            if entry.get("mode").and_then(|m| m.as_str()) == Some("default") {
                targets.push(entry.get("model").cloned().unwrap_or(Value::Null));
            }
        }
    }
    if let Some(fallback) = billing.get("fallback").filter(|v| crate::normalize::truthy(v)) {
        targets.push(fallback.clone());
    }
    for key in targets {
        if valid_price_target(&key, current.0, current.1) && !valid_price_target(&key, next.0, next.1) {
            return Err("PRICE_TARGET_IN_USE".to_string());
        }
    }
    Ok(())
}

pub fn validate_billing(value: &Value, overrides: &Value, model_catalog: &Value, agents: &Value, allow_missing: bool) -> Result<Value, String> {
    let invalid = || "PRICE_SETTING_INVALID".to_string();
    value.as_object().ok_or_else(invalid)?;
    if value.get("autoSync").map(|v| v.is_boolean()).unwrap_or(false) == false
        || !value.get("defaults").map(|v| v.is_object()).unwrap_or(false)
        || !value.get("mappings").map(|v| v.is_object()).unwrap_or(false)
        || value.get("mappings").and_then(|m| m.as_object()).map(|m| m.len()).unwrap_or(0) > 5000
    {
        return Err(invalid());
    }
    let valid_target = |key: &Value| -> bool {
        if valid_price_target(key, overrides, model_catalog) {
            return true;
        }
        if !allow_missing {
            return false;
        }
        let Some(key) = key.as_str() else { return false };
        let Some(cut) = key.find('/') else { return false };
        crate::pricing::is_identifier(&json!(&key[..cut])) && crate::pricing::is_identifier(&json!(&key[cut + 1..]))
    };
    let mut defaults = Map::new();
    let mut mappings = Map::new();
    for (agent, entry) in value.get("defaults").and_then(|d| d.as_object()).unwrap() {
        let mode = entry.get("mode").and_then(|m| m.as_str()).unwrap_or("");
        let multiplier = entry.get("multiplier").and_then(|m| m.as_f64()).filter(|m| m.is_finite() && *m >= 0.0 && *m <= 1000.0);
        if agents.get(agent).is_none() || !["actual", "default"].contains(&mode) || multiplier.is_none() || (mode == "default" && !valid_target(entry.get("model").unwrap_or(&Value::Null))) {
            return Err(invalid());
        }
        defaults.insert(agent.clone(), json!({"mode": mode, "multiplier": multiplier, "model": if mode == "default" { entry.get("model") } else { None }}));
    }
    for (key, target) in value.get("mappings").and_then(|m| m.as_object()).unwrap() {
        let cut = key.find('/').ok_or_else(|| "PRICE_MAPPING_INVALID".to_string())?;
        if !crate::pricing::is_identifier(&json!(&key[..cut])) || !crate::pricing::is_identifier(&json!(&key[cut + 1..])) || !valid_target(target) {
            return Err("PRICE_MAPPING_INVALID".to_string());
        }
        mappings.insert(key.clone(), target.clone());
    }
    if let Some(fallback) = value.get("fallback").filter(|v| !v.is_null()) {
        if !valid_target(fallback) {
            return Err(invalid());
        }
    }
    if let Some(partial) = value.get("partialLowerBound") {
        if !partial.is_boolean() {
            return Err(invalid());
        }
    }
    let mut out = Map::new();
    out.insert("autoSync".into(), value.get("autoSync").cloned().unwrap());
    out.insert("defaults".into(), Value::Object(defaults));
    out.insert("mappings".into(), Value::Object(mappings));
    if let Some(fallback) = value.get("fallback").filter(|v| crate::normalize::truthy(v)) {
        out.insert("fallback".into(), fallback.clone());
    }
    if value.get("partialLowerBound") == Some(&json!(true)) {
        out.insert("partialLowerBound".into(), json!(true));
    }
    Ok(Value::Object(out))
}

#[derive(Clone, Default)]
pub struct CoverageAcc {
    pub records: usize,
    pub tokens: f64,
    pub has_tokens: bool,
    pub counted: f64,
    pub has_priced: bool,
    pub lower: f64,
    pub upper: f64,
    pub fallback_tokens: f64,
    pub fallback_usd: f64,
    pub has_fallback: bool,
    pub floor_tokens: f64,
    pub floor_usd: f64,
    pub has_floor: bool,
    pub left: indexmap::IndexMap<(String, Option<String>), (f64, u64)>,
}

impl CoverageAcc {
    pub fn add_compact(&mut self, pricing: &mut Pricing, record: &crate::ledger_db::CompactRecord) {
        let (full, is_fallback) = pricing.estimate_compact_with_fallback(record);
        let total = if record.total_tokens.is_finite() {
            record.total_tokens
        } else {
            0.0
        };
        self.records += 1;
        self.tokens += total;
        self.has_tokens = true;
        match full.eval.lower {
            None => {
                let entry = self
                    .left
                    .entry((full.eval.reason, full.eval.cause))
                    .or_insert((0.0, 0));
                entry.0 += total;
                entry.1 += 1;
            }
            Some(lower) => {
                let upper = full.eval.upper.unwrap_or(lower);
                self.counted += total;
                self.lower += lower;
                self.upper += upper;
                self.has_priced = true;
                if is_fallback {
                    self.fallback_tokens += total;
                    self.fallback_usd += lower;
                    self.has_fallback = true;
                }
                if full.lower_bound {
                    self.floor_tokens += total;
                    self.floor_usd += lower;
                    self.has_floor = true;
                }
            }
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.records += other.records;
        if other.has_tokens {
            self.tokens += other.tokens;
            self.has_tokens = true;
        }
        if other.has_priced {
            self.counted += other.counted;
            self.lower += other.lower;
            self.upper += other.upper;
            self.has_priced = true;
        }
        if other.has_fallback {
            self.fallback_tokens += other.fallback_tokens;
            self.fallback_usd += other.fallback_usd;
            self.has_fallback = true;
        }
        if other.has_floor {
            self.floor_tokens += other.floor_tokens;
            self.floor_usd += other.floor_usd;
            self.has_floor = true;
        }
        for (key, &(toks, recs)) in &other.left {
            let entry = self.left.entry(key.clone()).or_insert((0.0, 0));
            entry.0 += toks;
            entry.1 += recs;
        }
    }

    pub fn closable_tokens(&self, fixable: &[&str]) -> f64 {
        self.left
            .iter()
            .filter(|((reason, _), _)| fixable.contains(&reason.as_str()))
            .map(|(_, &(tokens, _))| if tokens.is_finite() { tokens } else { 0.0 })
            .sum()
    }

    pub fn into_value(&self) -> Value {
        let mut rows: Vec<Value> = self
            .left
            .iter()
            .map(|((reason, cause), &(tokens, recs))| {
                json!({
                    "reason": reason,
                    "cause": cause,
                    "tokens": tokens,
                    "records": recs as f64,
                })
            })
            .collect();
        rows.sort_by(|a, b| {
            b["tokens"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&a["tokens"].as_f64().unwrap_or(0.0))
        });
        json!({
            "records": self.records,
            "tokens": if self.has_tokens { json!(self.tokens) } else { json!(0) },
            "counted": if self.has_priced { json!(self.counted) } else { json!(0) },
            "lower": if self.has_priced { json!(self.lower) } else { Value::Null },
            "upper": if self.has_priced { json!(self.upper) } else { Value::Null },
            "fallbackTokens": if self.has_fallback { json!(self.fallback_tokens) } else { json!(0) },
            "fallbackUsd": if self.has_fallback { json!(self.fallback_usd) } else { json!(0) },
            "floorTokens": if self.has_floor { json!(self.floor_tokens) } else { json!(0) },
            "floorUsd": if self.has_floor { json!(self.floor_usd) } else { json!(0) },
            "left": rows,
        })
    }
}

pub fn coverage_acc_compact(
    pricing: &mut Pricing,
    records: &[crate::ledger_db::CompactRecord],
) -> CoverageAcc {
    let mut acc = CoverageAcc::default();
    for record in records {
        acc.add_compact(pricing, record);
    }
    acc
}

pub fn coverage_of(pricing: &mut Pricing, records: &[Value]) -> Value {
    let mut value = json!({"records": records.len(), "tokens": 0, "counted": 0, "lower": null, "upper": null, "fallbackTokens": 0, "fallbackUsd": 0, "floorTokens": 0, "floorUsd": 0});
    let mut left: Map<String, Value> = Map::new();
    for record in records {
        let estimate = pricing.estimate(record);
        let total = record.get("totalTokens").and_then(|v| v.as_f64()).unwrap_or(0.0);
        value["tokens"] = json!(value["tokens"].as_f64().unwrap() + total);
        let lower = estimate.get("lower").and_then(|v| v.as_f64());
        match lower {
            None => {
                let reason = estimate.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                let cause = estimate.get("cause").and_then(|v| v.as_str());
                let key = format!("{reason}|{}", cause.unwrap_or(""));
                let row = left.entry(key).or_insert_with(|| json!({"reason": reason, "cause": cause, "tokens": 0, "records": 0}));
                row["tokens"] = json!(row["tokens"].as_f64().unwrap() + total);
                row["records"] = json!(row["records"].as_f64().unwrap() + 1.0);
            }
            Some(lower) => {
                let upper = estimate.get("upper").and_then(|v| v.as_f64()).unwrap_or(lower);
                value["counted"] = json!(value["counted"].as_f64().unwrap() + total);
                value["lower"] = json!(value["lower"].as_f64().unwrap_or(0.0) + lower);
                value["upper"] = json!(value["upper"].as_f64().unwrap_or(0.0) + upper);
                if estimate.get("fallback") == Some(&json!(true)) {
                    value["fallbackTokens"] = json!(value["fallbackTokens"].as_f64().unwrap() + total);
                    value["fallbackUsd"] = json!(value["fallbackUsd"].as_f64().unwrap() + lower);
                }
                if estimate.get("lowerBound") == Some(&json!(true)) {
                    value["floorTokens"] = json!(value["floorTokens"].as_f64().unwrap() + total);
                    value["floorUsd"] = json!(value["floorUsd"].as_f64().unwrap() + lower);
                }
            }
        }
    }
    let mut rows: Vec<Value> = left.values().cloned().collect();
    rows.sort_by(|a, b| b["tokens"].as_f64().unwrap().total_cmp(&a["tokens"].as_f64().unwrap()));
    value.as_object_mut().unwrap().insert("left".into(), json!(rows));
    value
}

pub fn price_basis(model_catalog: &Value, overrides: &Value, remote_catalog: Option<&Value>, billing: &Value) -> Value {
    let base = crate::pricing::catalog();
    json!({
        "version": if remote_catalog.is_some() { format!("{}+models-dev/1", base["version"].as_str().unwrap()) } else { base["version"].as_str().unwrap().to_string() },
        "obtainedAt": remote_catalog.and_then(|r| r.get("obtainedAt")).filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["obtainedAt"].clone()),
        "sha256": runtime_catalog::hash(model_catalog),
        "overrideSha256": runtime_catalog::hash(overrides),
        "billingSha256": runtime_catalog::hash(billing),
        "currency": "USD",
        "kind": "API-equivalent-estimate",
        "source": remote_catalog.and_then(|r| r.get("source")).filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["source"].clone()),
        "basis": base["basis"].clone()
    })
}