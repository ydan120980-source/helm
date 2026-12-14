use crate::aggregate::BucketAcc;
use crate::agent_catalog::revision;
use crate::pricing::Eval;
use crate::time::{iso_from_ms, parse_iso};
use crate::usage_math::{local_day, local_day_and_hour_tz, parse_tz};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

pub struct FullEstimate {
    pub eval: Eval,
    pub parts: [f64; 4],
    pub savings: f64,
    pub lower_bound: bool,
}

pub fn semantics() -> Value {
    json!({"inputUncached": "excludes-cache", "reasoning": "subset-of-output", "totalTokens": "non-overlapping-source-total"})
}

#[derive(Clone)]
pub struct Calendar {
    timezone: String,
    zone: chrono_tz::Tz,
    cache: HashMap<String, (String, u32)>,
    // Fast-path cache for the most recent exact 24h local day window (only when offset is constant).
    last_day: Option<(i64, i64, String)>,
    // Sorted exact 24h day windows keyed by start_ms -> (end_ms, date) for out-of-order lookups.
    day_windows: BTreeMap<i64, (i64, String)>,
}

impl Calendar {
    pub fn new(timezone: &str) -> Self {
        Calendar {
            timezone: timezone.to_string(),
            zone: parse_tz(timezone),
            cache: HashMap::new(),
            last_day: None,
            day_windows: BTreeMap::new(),
        }
    }

    #[inline]
    pub fn at_ms(&mut self, ms: i64) -> (String, u32) {
        if let Some((start, end, ref date)) = self.last_day {
            if ms >= start && ms < end {
                let hour = ((ms - start) / 3_600_000) as u32;
                return (date.clone(), hour);
            }
        }
        if let Some((&start, &(end, ref date))) = self.day_windows.range(..=ms).next_back() {
            if ms < end {
                let hour = ((ms - start) / 3_600_000) as u32;
                let res = (date.clone(), hour);
                self.last_day = Some((start, end, res.0.clone()));
                return res;
            }
        }
        let stamp = local_day_and_hour_tz(self.zone, ms);
        if let Some((start, end, true)) = crate::usage_math::local_day_range_ms(&self.timezone, &stamp.0, &stamp.0) {
            if end - start == 86_400_000 && ms >= start && ms < end {
                self.last_day = Some((start, end, stamp.0.clone()));
                if self.day_windows.len() < 4096 {
                    self.day_windows.insert(start, (end, stamp.0.clone()));
                }
            }
        }
        stamp
    }

    pub fn at(&mut self, timestamp: &str) -> (String, u32) {
        if let Some(cached) = self.cache.get(timestamp) {
            return cached.clone();
        }
        let ms = parse_iso(timestamp).unwrap_or(0);
        let stamp = self.at_ms(ms);
        if self.cache.len() < 4096 {
            self.cache.insert(timestamp.to_string(), stamp.clone());
        }
        stamp
    }

    pub fn cached_date(&self, timestamp: &str) -> Option<String> {
        self.cache.get(timestamp).map(|(date, _)| date.clone())
    }

    pub fn timezone(&self) -> &str {
        &self.timezone
    }
}

pub fn day(timestamp: &str, timezone: &str) -> String {
    local_day(timezone, parse_iso(timestamp).unwrap_or(0))
}

pub struct ProjectionOptions<'a> {
    pub records: &'a [Value],
    pub estimate: &'a dyn Fn(&Value) -> FullEstimate,
    pub sequence: i64,
    pub updated_at: Option<&'a str>,
    pub device_id: &'a str,
    pub source_catalog: &'a Value,
    pub price_catalog: &'a Value,
    pub statuses: &'a Value,
    pub recovered: &'a [Value],
    pub timezone: &'a str,
    pub now_ms: i64,
}

pub fn finish_row(row: &mut Value) {
    let object = row.as_object_mut().unwrap();
    if object.get("pricedRecords").and_then(|v| v.as_f64()).unwrap_or(0.0) == 0.0 {
        for field in ["estimatedCostUsd", "estimatedCostUpperUsd", "costParts", "cacheSavingsUsd"] {
            object.insert(field.into(), Value::Null);
        }
    }
    object.insert("semantics".into(), semantics());
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct IdentityKey {
    agent: Option<String>,
    entry: Option<String>,
    provider: Option<String>,
    model: Option<String>,
}

impl IdentityKey {
    fn from_record(record: &Value) -> Self {
        let opt = |k: &str| record.get(k).and_then(Value::as_str).map(str::to_owned);
        Self {
            agent: opt("agent"),
            entry: opt("entry"),
            provider: opt("provider"),
            model: opt("model"),
        }
    }
}

pub fn project_usage(options: &ProjectionOptions) -> Value {
    let mut calendar = Calendar::new(options.timezone);
    project_usage_with_calendar(options, &mut calendar)
}

pub fn project_usage_with_calendar(options: &ProjectionOptions, calendar: &mut Calendar) -> Value {
    let today = local_day(options.timezone, options.now_ms);
    let mut id_intern: HashMap<IdentityKey, u32> = HashMap::new();
    let mut daily_groups: IndexMap<(String, u32), BucketAcc> = IndexMap::new();
    let mut hour_groups: IndexMap<(String, u32, u32), BucketAcc> = IndexMap::new();
    for record in options.records {
        let (date, hour) = calendar.at(record.get("timestamp").and_then(|v| v.as_str()).unwrap_or(""));
        let estimate = (options.estimate)(record);
        let ident = IdentityKey::from_record(record);
        let next_id = id_intern.len() as u32;
        let ident_id = *id_intern.entry(ident).or_insert(next_id);
        daily_groups
            .entry((date.clone(), ident_id))
            .or_insert_with(|| BucketAcc::from_record(record))
            .add_record(record, &estimate.eval, &estimate.parts, estimate.savings, estimate.lower_bound);
        hour_groups
            .entry((date, hour, ident_id))
            .or_insert_with(|| BucketAcc::from_record(record))
            .add_record(record, &estimate.eval, &estimate.parts, estimate.savings, estimate.lower_bound);
    }
    let sem = semantics();
    let mut daily: Vec<Value> = daily_groups
        .into_iter()
        .map(|((date, _), acc)| acc.into_value(&date, None, sem.clone()))
        .collect();
    daily.sort_by(|a, b| a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")));
    let mut hourly: Vec<Value> = hour_groups
        .into_iter()
        .map(|((date, hour, _), acc)| acc.into_value(&date, Some(hour), sem.clone()))
        .collect();
    hourly.sort_by(|a, b| {
        a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")).then(a["hour"].as_f64().unwrap_or(0.0).total_cmp(&b["hour"].as_f64().unwrap_or(0.0)))
    });
    assemble_snapshot(
        daily,
        hourly,
        options.sequence,
        options.updated_at,
        options.device_id,
        options.source_catalog,
        options.price_catalog,
        options.statuses,
        options.recovered,
        options.timezone,
        &today,
        options.now_ms,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn assemble_snapshot(
    daily: Vec<Value>,
    hourly: Vec<Value>,
    sequence: i64,
    updated_at: Option<&str>,
    device_id: &str,
    source_catalog: &Value,
    price_catalog: &Value,
    statuses: &Value,
    recovered: &[Value],
    timezone: &str,
    today: &str,
    now_ms: i64,
) -> Value {
    let sources: Vec<Value> = source_catalog
        .as_object()
        .map(|catalog| {
            catalog
                .keys()
                .map(|agent| {
                    statuses.get(agent).cloned().unwrap_or_else(|| {
                        json!({
                            "agent": agent,
                            "label": catalog.get(agent).and_then(|m| m.get("label")),
                            "status": "unverified",
                            "lastSuccess": null,
                            "realSampleVerified": false
                        })
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert("schemaVersion".into(), json!("UsageSnapshotV1"));
    out.insert("deviceId".into(), json!(device_id));
    out.insert("sequence".into(), json!(sequence));
    out.insert("collectedAt".into(), json!(updated_at));
    out.insert("generatedAt".into(), json!(iso_from_ms(now_ms)));
    out.insert("timezone".into(), json!(timezone));
    out.insert("today".into(), json!(today));
    out.insert("coverageStart".into(), json!(daily.first().and_then(|r| r.get("date")).cloned()));
    out.insert("daily".into(), json!(daily));
    out.insert("hourly".into(), json!(hourly));
    out.insert("priceCatalog".into(), price_catalog.clone());
    out.insert("sourceCatalog".into(), source_catalog.clone());
    out.insert("catalogRevision".into(), json!(revision(source_catalog)));
    out.insert("sources".into(), json!(sources));
    out.insert("deferred".into(), json!([{"agent": "trae", "status": "variant-and-connection-unverified"}]));
    out.insert("recovered".into(), json!(recovered));
    Value::Object(out)
}