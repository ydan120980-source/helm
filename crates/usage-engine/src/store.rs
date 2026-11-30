// The ledger owner: startup recovery, collection transactions, snapshot
// projection, the pricing surface and the workbench views. Session-list and
// transcript reading land in M2.
use crate::batch1_sources::copilot_intervals;
use crate::extended_sources::csv_identity;
use crate::js_json::{stringify, write_statistics};
use crate::jsonl_adapter::valid_saved;
use crate::ledger_view::reconcile;
use crate::model_aliases;
use crate::normalize::{digest, parse_ts_ms};
use serde::Serialize;
use crate::operation_metrics::OperationMetrics;
use crate::pathx as path;
use crate::policy::{local_path, sources};
use crate::pricing::{self, evaluate, is_identifier, validate, Eval, FIELDS};
use crate::pricing_labels::FIXABLE;
use crate::runtime_catalog;
use crate::agent_catalog;
use crate::sessions::resume_command;
use crate::source_scope as scope;
use crate::sources::Scan;
use crate::store_io::{atomic, load, quarantine_file, Recovery};
use crate::time::{iso_from_ms, now_ms};
use crate::usage_math::local_day;
use crate::usage_projection::{project_usage_with_calendar, Calendar, FullEstimate, ProjectionOptions};
use crate::usage_projection_incremental::{project_incremental, Prior};
use crate::usage_snapshot::{keep_identity, select_usage_snapshot, CONFLICT};
use crate::valuation::{self, Pricing};
use crate::workbench;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

fn truthy(value: Option<&Value>) -> bool {
    value.map(crate::normalize::truthy).unwrap_or(false)
}

pub(crate) fn uuid_v4() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

fn fresh_state() -> Value {
    let salt: String = rand::random::<[u8; 32]>().iter().map(|b| format!("{b:02x}")).collect();
    json!({"version": 1, "deviceId": uuid_v4(), "salt": salt, "sequence": 0, "records": {}, "statuses": {}})
}

fn valid_state(state: &Value) -> bool {
    state.get("version").and_then(|v| v.as_i64()) == Some(1)
        && state.get("deviceId").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false)
        && state.get("salt").map(|v| v.is_string()).unwrap_or(false)
        && state.get("records").map(|v| v.is_object()).unwrap_or(false)
        && state.get("statuses").map(|v| v.is_object()).unwrap_or(false)
        && state.get("sequence").and_then(|v| v.as_i64()).map(|s| s.abs() <= 9_007_199_254_740_991).unwrap_or(false)
        && valid_saved(state.get("customSources"))
}

fn recovery_value(recovery: &Recovery) -> Value {
    json!({"file": recovery.file, "quarantined": recovery.quarantined, "code": recovery.code})
}

fn sha256_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[path = "codex_maintenance.rs"]
mod maintenance;
pub use maintenance::CodexMaintenance;

fn default_billing() -> Value {
    json!({"autoSync": true, "defaults": {}, "mappings": {}})
}

fn checked_catalog(billing: &Value, overrides: &Value, previous: &Value, catalog: &Value) -> Result<(Value, Value), String> {
    let verified = runtime_catalog::verify(catalog)?;
    let models = runtime_catalog::merged(Some(&verified));
    valuation::check_price_references(billing, (overrides, previous), (overrides, &models))?;
    Ok((verified, models))
}

#[derive(Clone)]
pub struct Store {
    pub dir: String,
    pub recovered: Vec<Recovery>,
    pub state: Value,
    pub defaults: Value,
    pub settings: Value,
    pub validation: Value,
    pub overrides: Value,
    pub billing: Value,
    pub workbench_settings: Value,
    workbench_cache: Option<WorkbenchCache>,
    pub remote_catalog: Option<Value>,
    pub downloaded_catalog: bool,
    pub model_catalog: Value,
    pub model_catalog_hash: String,
    pub persisted_digest: Option<String>,
    metrics: OperationMetrics,
    snapshot_cache: Option<Value>,
    projection_basis: Option<(i64, String, String)>,
    projection_calendar: Option<Calendar>,
    collection_previous: Option<(Value, Value)>,
    pricing_core: Option<(String, Pricing)>,
    staging: bool,
    writes: Vec<(String, Option<Value>)>,
}

#[derive(Clone)]
pub struct WorkbenchCache {
    snapshot: String,
    settings: String,
    scope: String,
    views: Map<String, Value>,
}

pub struct Batch {
    draft: Store,
    writes: Vec<(String, Option<Value>)>,
    ledger: String,
    digest: String,
    changed: bool,
    scan: Option<Scan>,
    snapshot: Option<Value>,
}

fn refresh_interval_ms(value: &Value) -> Option<u64> {
    let value = value.as_f64()?;
    [0, 5_000, 15_000, 30_000, 60_000, 300_000]
        .into_iter()
        .find(|&interval| value == interval as f64)
}

impl Store {
    pub fn new(dir: &str, defaults: &Value) -> Result<Store, String> {
        let mut store = Store {
            dir: dir.to_string(),
            recovered: Vec::new(),
            state: Value::Null,
            defaults: defaults.clone(),
            settings: json!({}),
            validation: json!({}),
            overrides: json!({}),
            billing: json!({}),
            workbench_settings: workbench::empty_settings(),
            workbench_cache: None,
            remote_catalog: None,
            downloaded_catalog: false,
            model_catalog: json!({}),
            model_catalog_hash: String::new(),
            persisted_digest: None,
            metrics: OperationMetrics::new(&["clone", "digest", "persist", "projection"], &["snapshotHit", "initial", "ledger", "timezone", "day", "invalidated"]),
            snapshot_cache: None,
            projection_basis: None,
            projection_calendar: None,
            collection_previous: None,
            pricing_core: None,
            staging: false,
            writes: Vec::new(),
        };
        store.check_roots(defaults)?;
        let statistics = path::join(&[dir, "statistics.json"]);
        store.state = load(Path::new(&statistics), fresh_state(), Some(&mut store.recovered), true)?;
        let saved = load(Path::new(&path::join(&[dir, "preferences.json"])), json!({"enabled": true}), Some(&mut store.recovered), false)?;
        let saved = if saved.is_object() { saved } else { json!({"enabled": true}) };
        let saved_roots = saved.get("roots").cloned();
        let saved_scope = saved.get("sources").cloned();
        let mut settings = saved.as_object().cloned().unwrap_or_default();
        settings.remove("roots");
        settings.remove("sources");
        let sources_scope = scope::sanitize(saved_scope.as_ref()).or_else(|| scope::migrate(saved_roots.as_ref(), defaults)).unwrap_or_else(scope::empty);
        settings.insert("sources".into(), sources_scope);
        store.settings = Value::Object(settings);
        store.check_roots(&store.source_roots())?;
        store.validation = load(Path::new(&path::join(&[dir, "validation.json"])), json!({}), Some(&mut store.recovered), false)?;
        store.overrides = load(Path::new(&path::join(&[dir, "pricing.json"])), json!({}), Some(&mut store.recovered), false)?;
        store.billing = load(Path::new(&path::join(&[dir, "billing.json"])), default_billing(), Some(&mut store.recovered), false)?;
        let workbench_file = path::join(&[dir, "workbench.json"]);
        let loaded = load(Path::new(&workbench_file), workbench::empty_settings(), Some(&mut store.recovered), false)?;
        match workbench::settings(&loaded) {
            Ok(settings) => store.workbench_settings = settings,
            Err(_) => {
                let recovery = quarantine_file(Path::new(&workbench_file), "LOCAL_STORAGE_INVALID");
                let quarantined = recovery.quarantined.is_some();
                store.recovered.push(recovery);
                if !quarantined {
                    return Err("LOCAL_STORAGE_INVALID".to_string());
                }
                store.workbench_settings = workbench::empty_settings();
            }
        }
        let saved_catalog = load(Path::new(&path::join(&[dir, "model-pricing.json"])), Value::Null, Some(&mut store.recovered), false)?;
        let verified = if truthy(Some(&saved_catalog)) {
            runtime_catalog::verify(&saved_catalog)
        } else {
            runtime_catalog::verify(&runtime_catalog::embedded())
        };
        match verified {
            Ok(remote) => {
                store.remote_catalog = Some(remote);
                store.downloaded_catalog = truthy(Some(&saved_catalog));
            }
            Err(_) => {
                store.remote_catalog = Some(runtime_catalog::verify(&runtime_catalog::embedded()).expect("embedded catalog verifies"));
            }
        }
        store.model_catalog = runtime_catalog::merged(store.remote_catalog.as_ref());
        store.model_catalog_hash = runtime_catalog::hash(&store.model_catalog);
        if !valid_state(&store.state) {
            let recovery = quarantine_file(Path::new(&statistics), "LOCAL_STORAGE_INVALID");
            let quarantined = recovery.quarantined.is_some();
            store.recovered.push(recovery);
            if !quarantined {
                return Err("LOCAL_STORAGE_INVALID".to_string());
            }
            store.state = fresh_state();
        }
        let needs_save = !Path::new(&statistics).exists() || store.state.get("duplicateIds").map(|v| v.is_null()).unwrap_or(true) || store.state.get("sessions").map(|v| v.is_null()).unwrap_or(true);
        if store.state.get("duplicateIds").map(|v| v.is_null()).unwrap_or(true) {
            store.state["duplicateIds"] = json!({});
        }
        if store.state.get("sessions").map(|v| v.is_null()).unwrap_or(true) {
            store.state["sessions"] = json!({});
        }
        // shareSavedStrings is a V8 string-interning optimization with no
        // observable effect; Rust values are already immutable snapshots.
        let mut migrated = false;
        let backup_dir = dir.to_string();
        reconcile(
            &mut store.state,
            &mut |state: &Value| {
                if !migrated {
                    let file = path::join(&[&backup_dir, "backups", &format!("statistics-before-dedupe-{}.json", state["sequence"].as_i64().unwrap_or(0))]);
                    let _ = atomic(Path::new(&file), state, false);
                    migrated = true;
                }
            },
            &crate::policy::labels(),
        );
        let mut exports: HashMap<String, i64> = HashMap::new();
        let ids: Vec<String> = store.state["records"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        for id in ids {
            let record = &store.state["records"][&id];
            if record.get("agent").and_then(|v| v.as_str()) == Some("cursor") && record.get("entry").and_then(|v| v.as_str()) == Some("export") && record.get("csvIdentity").is_none() {
                if !migrated {
                    let file = path::join(&[dir, "backups", &format!("statistics-before-dedupe-{}.json", store.state["sequence"].as_i64().unwrap_or(0))]);
                    let _ = atomic(Path::new(&file), &store.state, false);
                    migrated = true;
                }
                let signature = csv_identity(record);
                let occurrence = exports.get(&signature).copied().unwrap_or(0);
                exports.insert(signature.clone(), occurrence + 1);
                let salt = store.state["salt"].as_str().unwrap_or("").to_string();
                store.state["records"][&id]["csvIdentity"] = json!(digest(&salt, &format!("cursor-export/2:{signature}:{occurrence}")));
            }
        }
        if needs_save || migrated {
            atomic(Path::new(&statistics), &store.state, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        }
        Ok(store)
    }

    fn check_roots(&self, selected: &Value) -> Result<(), String> {
        let own = local_path(&self.dir)?.to_lowercase();
        if let Some(lists) = selected.as_object() {
            for list in lists.values() {
                if let Some(items) = list.as_array() {
                    for source in items.iter().filter_map(|v| v.as_str()) {
                        let normalized = local_path(source)?.to_lowercase();
                        if normalized == own || normalized.starts_with(&format!("{own}\\")) || own.starts_with(&format!("{normalized}\\")) {
                            return Err("SOURCE_PRODUCT_OVERLAP".to_string());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn catalog(&self) -> Value {
        agent_catalog::catalog(&self.state)
    }

    pub fn workbench(&mut self, selection: &Value) -> Result<Value, String> {
        let value = workbench::request(selection)?;
        let snapshot = self.snapshot()?;
        let key = stringify(&value);
        let snapshot_key = stringify(&snapshot);
        let settings_key = stringify(&self.workbench_settings);
        let scope_key = stringify(&self.settings["sources"]);
        let stale = self.workbench_cache.as_ref().map(|c| c.snapshot != snapshot_key || c.settings != settings_key || c.scope != scope_key).unwrap_or(true);
        if stale {
            self.workbench_cache = Some(WorkbenchCache { snapshot: snapshot_key, settings: settings_key, scope: scope_key, views: Map::new() });
        }
        let mut cache = self.workbench_cache.take().ok_or("WORKBENCH_SCOPE_INVALID")?;
        if !cache.views.contains_key(&key) {
            if cache.views.len() >= 8 {
                cache.views.clear();
            }
            let calendar = self.projection_calendar.clone().filter(|c| c.timezone() == snapshot["timezone"].as_str().unwrap_or(""));
            let estimator = self.current_pricing();
            let catalog = self.catalog();
            let disabled_sources = self.settings["sources"]["disabled"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let ctx = workbench::BuildContext {
                settings: &self.workbench_settings,
                catalog,
                estimator,
                records: self.record_refs().collect(),
                state: &self.state,
                disabled_sources,
            };
            let view = match workbench::build(ctx, &value, &snapshot, calendar.as_ref()) {
                Ok(view) => view,
                Err(error) => {
                    self.workbench_cache = Some(cache);
                    return Err(error);
                }
            };
            cache.views.insert(key.clone(), view);
        }
        let view = cache.views[&key].clone();
        self.workbench_cache = Some(cache);
        Ok(view)
    }

    pub fn save_workbench(&mut self, value: &Value) -> Result<Value, String> {
        let current = self.workbench_settings.clone();
        let salt = self.state["salt"].as_str().unwrap_or("").to_string();
        let next = workbench::change(&current, &salt, value, |selection| self.workbench(selection))?;
        let file = path::join(&[&self.dir, "workbench.json"]);
        atomic(Path::new(&file), &next, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.workbench_settings = next;
        self.workbench_cache = None;
        let period = value.get("period").cloned().unwrap_or(Value::Null);
        let selection = json!({"project": value.get("project").cloned().unwrap_or(Value::Null), "period": period});
        match self.workbench(&selection) {
            Err(error) if error == "WORKBENCH_SCOPE_INVALID" => self.workbench(&json!({"project": "all", "period": period})),
            result => result,
        }
    }

    pub fn records(&self) -> Vec<Value> {
        self.record_refs().cloned().collect()
    }

    pub fn request_logs(&mut self, query: &Value) -> Result<Value, String> {
        let snapshot = self.snapshot()?;
        let today = snapshot["today"].as_str().unwrap_or("").to_string();
        let timezone = snapshot["timezone"].as_str().unwrap_or("").to_string();
        let agent_filter = query
            .get("agent")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "all")
            .map(str::to_owned);
        let model_filter = query
            .get("model")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty() && *s != "all")
            .map(|s| s.to_ascii_lowercase());
        let search = query
            .get("search")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let period = query
            .get("period")
            .and_then(|v| v.as_str())
            .unwrap_or("all");
        let day_filter = query
            .get("day")
            .and_then(|v| v.as_str())
            .filter(|s| s.len() == 10)
            .map(str::to_owned);
        let min_day: Option<String> = if day_filter.is_some() {
            None
        } else {
            match period {
                "today" | "daily" => Some(today.clone()),
                "7" | "weekly" => Some(crate::usage_math::shift(&today, -6)),
                "30" | "monthly" => Some(crate::usage_math::shift(&today, -29)),
                _ => None,
            }
        };
        let page = query
            .get("page")
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .max(1) as usize;
        let page_size = query
            .get("pageSize")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .clamp(10, 200) as usize;

        let calendar = self
            .projection_calendar
            .clone()
            .filter(|c| c.timezone() == timezone);

        let mut matched: Vec<(&str, &str, &Value)> = Vec::new();
        let mut agent_counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        let mut providers: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut models: std::collections::HashSet<String> = std::collections::HashSet::new();

        for record in self.record_refs() {
            let ts = record.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
            if day_filter.is_some() || min_day.is_some() {
                let day = calendar
                    .as_ref()
                    .and_then(|c| c.cached_date(ts))
                    .unwrap_or_else(|| crate::usage_math::local_day(&timezone, crate::time::parse_iso(ts).unwrap_or(0)));
                if let Some(ref target_day) = day_filter {
                    if &day != target_day {
                        continue;
                    }
                } else if let Some(ref from_day) = min_day {
                    if &day < from_day || day > today {
                        continue;
                    }
                }
            }
            let rec_agent = record.get("agent").and_then(|v| v.as_str()).unwrap_or("unknown");
            *agent_counts.entry(rec_agent.to_owned()).or_insert(0) += 1;
            if let Some(ref wanted_agent) = agent_filter {
                if rec_agent != wanted_agent {
                    continue;
                }
            }
            let rec_model = record.get("model").and_then(|v| v.as_str()).unwrap_or("unknown");
            let rec_provider = record.get("provider").and_then(|v| v.as_str()).unwrap_or("unknown");
            if let Some(ref wanted_model) = model_filter {
                if !rec_model.to_ascii_lowercase().contains(wanted_model) {
                    continue;
                }
            }
            if let Some(ref q) = search {
                if !rec_model.to_ascii_lowercase().contains(q)
                    && !rec_provider.to_ascii_lowercase().contains(q)
                    && !rec_agent.to_ascii_lowercase().contains(q)
                {
                    continue;
                }
            }
            providers.insert(rec_provider.to_owned());
            models.insert(rec_model.to_owned());
            let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("");
            matched.push((ts, id, record));
        }

        matched.sort_unstable_by(|a, b| b.0.cmp(a.0).then_with(|| b.1.cmp(a.1)));
        let total = matched.len();
        let total_pages = total.div_ceil(page_size).max(1);
        let safe_page = page.min(total_pages);
        let start = (safe_page - 1) * page_size;
        let end = (start + page_size).min(total);
        let slice_records: Vec<Value> = matched[start..end].iter().map(|(_, _, r)| (*r).clone()).collect();

        let mut estimator = self.current_pricing();
        let mut rows: Vec<Value> = Vec::with_capacity(slice_records.len());
        for record in &slice_records {
            let est = estimator.estimate(record);
            let input_uncached = record.get("inputUncached").and_then(|v| v.as_i64());
            let output = record.get("output").and_then(|v| v.as_i64());
            let reasoning = record.get("reasoning").and_then(|v| v.as_i64());
            let cache_read = record.get("cacheRead").and_then(|v| v.as_i64());
            let cache_write = record.get("cacheWrite").and_then(|v| v.as_i64());
            let total_tokens = record.get("totalTokens").and_then(|v| v.as_i64()).unwrap_or(0);
            let cacheable = input_uncached.unwrap_or(0) + cache_read.unwrap_or(0) + cache_write.unwrap_or(0);
            let cache_hit_pct = match cache_read {
                Some(cr) if cacheable > 0 => Some(((cr as f64 / cacheable as f64) * 1000.0).round() / 10.0),
                _ => None,
            };
            let output_f = record
                .get("output")
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite());
            let dur = record
                .get("durationMs")
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite() && *n >= 1.0 && *n <= 3_600_000.0 && n.fract() == 0.0);
            let ft = record
                .get("firstTokenMs")
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite() && *n >= 1.0 && dur.is_some_and(|d| *n <= d) && n.fract() == 0.0);
            let conflict = record.get("usageConflict").map(crate::normalize::truthy).unwrap_or(false);
            let (decode_tps, e2e_tps) = compute_request_tps(output_f, dur, ft, conflict);
            let session_key_str = record.get("sessionKey").and_then(|v| v.as_str());
            let session_meta = session_key_str.and_then(|k| self.state["sessions"].get(k));
            let session_title = session_meta
                .and_then(|m| m.get("title"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|s| json!(s))
                .unwrap_or(Value::Null);
            let session_cwd = session_meta
                .and_then(|m| m.get("cwd"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let session_project = session_cwd
                .and_then(|cwd| Path::new(cwd).file_name().and_then(|n| n.to_str()))
                .filter(|s| !s.trim().is_empty())
                .map(|s| json!(s))
                .unwrap_or(Value::Null);
            rows.push(json!({
                "id": record.get("id").cloned().unwrap_or(Value::Null),
                "timestamp": record.get("timestamp").cloned().unwrap_or(Value::Null),
                "agent": record.get("agent").cloned().unwrap_or(Value::Null),
                "provider": record.get("provider").cloned().unwrap_or(Value::Null),
                "model": record.get("model").cloned().unwrap_or(Value::Null),
                "entry": record.get("entry").cloned().unwrap_or(Value::Null),
                "sessionKey": record.get("sessionKey").cloned().unwrap_or(Value::Null),
                "sessionTitle": session_title,
                "project": session_project,
                "inputUncached": input_uncached,
                "output": output,
                "reasoning": reasoning,
                "cacheRead": cache_read,
                "cacheWrite": cache_write,
                "totalTokens": total_tokens,
                "cacheHitPct": cache_hit_pct,
                "costLower": est.get("lower").cloned().unwrap_or(Value::Null),
                "costUpper": est.get("upper").cloned().unwrap_or(Value::Null),
                "firstTokenMs": ft.map(|v| v.round() as i64),
                "durationMs": dur.map(|v| v.round() as i64),
                "decodeTps": decode_tps,
                "e2eTps": e2e_tps,
            }));
        }

        let agent_facets: Vec<Value> = agent_counts
            .into_iter()
            .map(|(id, count)| json!({"id": id, "count": count}))
            .collect();

        Ok(json!({
            "total": total,
            "page": safe_page,
            "pageSize": page_size,
            "totalPages": total_pages,
            "providers": providers.len(),
            "models": models.len(),
            "agents": agent_facets,
            "rows": rows,
        }))
    }

    pub(crate) fn record_refs(&self) -> impl Iterator<Item = &Value> {
        self.state["records"].as_object().into_iter().flat_map(Map::values).filter(|record| {
            !truthy(self.state["duplicateIds"].get(record["id"].as_str().unwrap_or_default()))
        })
    }

    pub fn diagnostics(&self) -> Value {
        self.metrics.state()
    }

    pub fn reprice(&mut self) -> Result<Value, String> {
        self.snapshot_cache = None;
        self.workbench_cache = None;
        let snapshot = self.snapshot()?;
        Ok(json!({"recalculated": true, "records": self.records().len(), "sequence": self.state["sequence"], "priceBasis": snapshot["priceCatalog"]}))
    }

    fn collection_write(&mut self, file: &str, value: &Value) -> Result<(), String> {
        if self.staging {
            let ledger = path::join(&[&self.dir, "statistics.json"]);
            self.writes.push((file.to_string(), if file == ledger { None } else { Some(value.clone()) }));
            return Ok(());
        }
        self.metrics.measure("persist", || atomic(Path::new(file), value, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string()))
    }

    fn collection_state(&self) -> Value {
        let mut state = self.state.as_object().cloned().unwrap_or_default();
        for key in ["records", "duplicateIds", "sessions", "statuses"] {
            let clone = self.state.get(key).cloned().unwrap_or(json!({}));
            state.insert(key.into(), clone);
        }
        Value::Object(state)
    }

    pub fn source_roots(&self) -> Value {
        scope::effective(&self.settings["sources"], &self.defaults)
    }

    pub fn save_preferences(&mut self, next: &Value) -> Result<(), String> {
        let mut saved = next.as_object().cloned().unwrap_or_default();
        saved.insert("roots".into(), scope::effective(&next["sources"], &self.defaults));
        atomic(Path::new(&path::join(&[&self.dir, "preferences.json"])), &Value::Object(saved), false).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.settings = next.clone();
        Ok(())
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let mut next = self.settings.clone();
        next["enabled"] = json!(enabled);
        self.save_preferences(&next)
    }

    pub fn refresh_interval_ms(&self) -> u64 {
        refresh_interval_ms(&self.settings["refreshIntervalMs"]).unwrap_or(15_000)
    }

    /// Read the small preferences file without opening the usage ledger.
    pub fn collection_interval_in_directory(dir: &Path) -> Result<Option<u64>, String> {
        let file = dir.join("preferences.json");
        let input = match File::open(file) {
            Ok(input) => input,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Some(15_000)),
            Err(_) => return Err("LOCAL_STORAGE_INVALID".to_owned()),
        };
        let settings: Value = serde_json::from_reader(std::io::BufReader::new(input.take(1024 * 1024)))
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok((settings["enabled"] != false)
            .then(|| refresh_interval_ms(&settings["refreshIntervalMs"]).unwrap_or(15_000))
            .filter(|interval| *interval != 0))
    }

    pub fn set_refresh_interval_ms(&mut self, value: &Value) -> Result<(), String> {
        let interval = refresh_interval_ms(value).ok_or("REFRESH_INTERVAL_INVALID")?;
        let mut next = self.settings.clone();
        next["refreshIntervalMs"] = json!(interval);
        self.save_preferences(&next)
    }

    pub fn change_sources(&mut self, name: &str, agent: &str, file: &str, enabled: bool) -> Result<(), String> {
        let current = &self.settings["sources"];
        let next = match name {
            "add" => scope::change_add(current, &self.defaults, agent, file),
            "remove" => scope::change_remove(current, &self.defaults, agent, file),
            "include" => scope::change_include(current, agent, file),
            "enable" => scope::change_enable(current, agent, enabled),
            "reset" => scope::change_reset(current, agent),
            "all" => scope::change_all(current, enabled),
            _ => return Err("INVALID_SETTING".to_string()),
        };
        self.check_roots(&scope::effective(&next, &self.defaults))?;
        let mut settings = self.settings.clone();
        settings["sources"] = next;
        self.save_preferences(&settings)
    }

    pub fn price_context(&self) -> (Value, Value, Value) {
        (self.overrides.clone(), self.model_catalog.clone(), self.billing.clone())
    }

    pub(crate) fn current_pricing(&mut self) -> Pricing {
        let key = format!("{}\0{}\0{}", stringify(&self.overrides), stringify(&self.model_catalog), stringify(&self.billing));
        if let Some((cached_key, pricing)) = &self.pricing_core {
            if cached_key == &key {
                return pricing.clone();
            }
        }
        let pricing = Pricing::new(self.overrides.clone(), self.model_catalog.clone(), self.billing.clone());
        self.pricing_core = Some((key, pricing.clone()));
        pricing
    }

    pub fn estimate(&mut self, record: &Value) -> Value {
        self.current_pricing().estimate(record)
    }

    pub fn resolve_price(&mut self, record: &Value) -> Value {
        self.current_pricing().resolve_price(record)
    }

    pub fn digest(&mut self) -> String {
        let mut statuses = Map::new();
        if let Some(entries) = self.state["statuses"].as_object() {
            for (agent, status) in entries {
                let mut durable = status.as_object().cloned().unwrap_or_default();
                durable.remove("lastAttempt");
                durable.remove("lastSuccess");
                durable.remove("durationMs");
                statuses.insert(agent.clone(), Value::Object(durable));
            }
        }
        let mut payload = self.state.as_object().cloned().unwrap_or_default();
        payload.insert("sequence".into(), json!(0));
        payload.insert("updatedAt".into(), Value::Null);
        payload.insert("statuses".into(), Value::Object(statuses));
        let payload = Value::Object(payload);
        self.metrics
            .measure("digest", || {
                let mut hasher = Sha256::new();
                write_statistics(&payload, &mut |text| hasher.update(text.as_bytes()));
                Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>())
            })
            .unwrap_or_default()
    }

    pub fn snapshot(&mut self) -> Result<Value, String> {
        let now = now_ms();
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string()),
        );
        let today = local_day(&timezone, now);
        let sequence = self.state["sequence"].as_i64().unwrap_or(0);
        if let Some(cache) = &self.snapshot_cache {
            if cache.get("sequence").and_then(|v| v.as_i64()) == Some(sequence) && cache.get("timezone").and_then(|v| v.as_str()) == Some(timezone.as_str()) && cache.get("today").and_then(|v| v.as_str()) == Some(today.as_str()) {
                let _ = self.metrics.count("snapshotHit");
                return Ok(cache.clone());
            }
        }
        let reason = match &self.projection_basis {
            None => "initial",
            Some((seq, tz, day)) => {
                if *seq != sequence {
                    "ledger"
                } else if tz != &timezone {
                    "timezone"
                } else if day != &today {
                    "day"
                } else {
                    "invalidated"
                }
            }
        };
        let _ = self.metrics.count(reason);
        let records = self.records();
        let source_catalog = self.catalog();
        let price_catalog = valuation::price_basis(&self.model_catalog, &self.overrides, self.remote_catalog.as_ref(), &self.billing);
        let recovered: Vec<Value> = self.recovered.iter().map(recovery_value).collect();
        let pricing = RefCell::new(self.current_pricing());
        let estimate = |record: &Value| -> FullEstimate { valuation::to_full_estimate(&pricing.borrow_mut().estimate(record)) };
        let updated_at = self.state.get("updatedAt").and_then(|v| v.as_str()).map(|s| s.to_string());
        let device_id = self.state["deviceId"].as_str().unwrap_or("").to_string();
        let statuses = self.state["statuses"].clone();
        let current_records = self.state["records"].clone();
        let current_duplicates = self.state["duplicateIds"].clone();
        let options = ProjectionOptions {
            records: &records,
            estimate: &estimate,
            sequence,
            updated_at: updated_at.as_deref(),
            device_id: &device_id,
            source_catalog: &source_catalog,
            price_catalog: &price_catalog,
            statuses: &statuses,
            recovered: &recovered,
            timezone: &timezone,
            now_ms: now,
        };
        if self.projection_calendar.as_ref().map(|c| c.timezone() != timezone).unwrap_or(true) {
            self.projection_calendar = Some(Calendar::new(&timezone));
        }
        let mut calendar = self.projection_calendar.take().unwrap();
        let mut collection_previous = self.collection_previous.take();
        let snapshot = self.metrics.measure("projection", || {
            let incremental = collection_previous.as_ref().and_then(|(state, snapshot)| {
                let prior = Prior { state, snapshot, current_records: &current_records, current_duplicates: &current_duplicates };
                project_incremental(&options, Some(&prior))
            });
            collection_previous = None;
            Ok(incremental.unwrap_or_else(|| project_usage_with_calendar(&options, &mut calendar)))
        })?;
        self.projection_calendar = Some(calendar);
        self.projection_basis = Some((sequence, timezone, today));
        self.snapshot_cache = Some(snapshot.clone());
        self.workbench_cache = None;
        Ok(snapshot)
    }

    pub fn snapshot_with_fingerprint(&mut self) -> Result<(Value, [u8; 32]), String> {
        let raw = self.snapshot()?;
        let selected = crate::local_snapshot::select_snapshot(&raw, Some(&self.catalog()))?;
        let mut hasher = Sha256::new();
        write_statistics(&selected, &mut |text| hasher.update(text.as_bytes()));
        let digest: [u8; 32] = hasher.finalize().into();
        Ok((selected, digest))
    }

    fn backup(&mut self, backed_up: &mut bool, prefix: &str) {
        if !*backed_up {
            let file = path::join(&[&self.dir, "backups", &format!("{prefix}{}.json", self.state["sequence"].as_i64().unwrap_or(0))]);
            let state = self.state.clone();
            let _ = self.collection_write(&file, &state);
            *backed_up = true;
        }
    }

    pub fn ingest(&mut self, scan: &Scan, native: &Value) -> Result<Value, String> {
        let previous_state = self.state.clone();
        let previous_snapshot = self.snapshot_cache.clone();
        let previous_digest = self.persisted_digest.clone();
        let cloned = self.collection_state();
        self.state = self.metrics.measure("clone", || Ok(cloned))?;
        match self.ingest_draft(scan, native) {
            Ok(snapshot) => Ok(snapshot.unwrap_or(Value::Null)),
            Err(error) => {
                self.state = previous_state;
                self.snapshot_cache = previous_snapshot;
                self.persisted_digest = previous_digest;
                Err(error)
            }
        }
    }

    pub fn ingest_draft(&mut self, scan: &Scan, native: &Value) -> Result<Option<Value>, String> {
        let at = iso_from_ms(now_ms());
        let initial_keys: Vec<String> = self.state["records"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let retained: Vec<Value> = initial_keys
            .iter()
            .map(|id| self.state["records"][id].clone())
            .filter(|record| !truthy(self.state["duplicateIds"].get(record.get("id").and_then(|v| v.as_str()).unwrap_or(""))))
            .collect();
        let mut shared: HashMap<String, String> = retained.iter().filter_map(|r| Some((r.get("sharedKey")?.as_str()?.to_string(), r.get("id")?.as_str()?.to_string()))).collect();
        let mut exports: HashMap<String, String> = retained.iter().filter_map(|r| Some((r.get("csvIdentity")?.as_str()?.to_string(), r.get("id")?.as_str()?.to_string()))).collect();
        let mut record_order: Option<HashMap<String, usize>> = None;
        let mut processed: Vec<String> = Vec::new();
        let position = |order: &mut Option<HashMap<String, usize>>, processed: &[String], id: &str| -> usize {
            let map = order.get_or_insert_with(|| {
                let mut map = HashMap::new();
                for (i, key) in initial_keys.iter().enumerate() {
                    map.insert(key.clone(), i);
                }
                for key in processed {
                    if !map.contains_key(key) {
                        map.insert(key.clone(), map.len());
                    }
                }
                map
            });
            map.get(id).copied().unwrap_or(usize::MAX)
        };
        let previous_success: HashMap<String, Value> = self.state["statuses"]
            .as_object()
            .map(|m| m.iter().map(|(agent, status)| (agent.clone(), status.get("lastSuccess").cloned().unwrap_or(Value::Null))).collect())
            .unwrap_or_default();
        let mut conflicts: Vec<String> = Vec::new();
        let mut backed_up = false;
        let codex_parser = self.state["statuses"].get("codex").and_then(|s| s.get("parserVersion")).and_then(|v| v.as_str()).unwrap_or("");
        if codex_parser != format!("m1-projection/2 + tokscale/{}", crate::native::TOKSCALE_VERSION) && self.state["records"].as_object().map(|m| m.values().any(|r| r.get("agent").and_then(|v| v.as_str()) == Some("codex"))).unwrap_or(false) {
            let file = path::join(&[&self.dir, "backups", &format!("statistics-before-parser2-{}.json", at.replace(':', "-"))]);
            let state = self.state.clone();
            self.collection_write(&file, &state)?;
        }
        let workbuddy_clean_scan = scan
            .get("workbuddy")
            .is_some_and(|w| !w.records.is_empty() && !w.errors.iter().any(|e| e == CONFLICT));
        let workbuddy_has_stale_conflict = workbuddy_clean_scan
            && self.state["records"].as_object().is_some_and(|records_map| {
                records_map.values().any(|r| {
                    r.get("agent").and_then(|v| v.as_str()) == Some("workbuddy")
                        && (truthy(r.get("usageConflict"))
                            || r.get("quality").and_then(|v| v.as_str()) == Some("invalid-reasoning"))
                })
            });
        if workbuddy_has_stale_conflict {
            self.backup(&mut backed_up, "statistics-before-workbuddy-heal-");
        }
        let mut detailed: HashSet<(String, String)> = HashSet::new();
        for record in retained
            .iter()
            .chain(scan.get("workbuddy").into_iter().flat_map(|w| w.records.iter()))
            .chain(scan.get("codex").into_iter().flat_map(|c| c.records.iter()))
        {
            let record_agent = record.get("agent").and_then(|v| v.as_str()).unwrap_or("");
            if matches!(record_agent, "workbuddy" | "codex")
                && record.get("accountingKind").and_then(|v| v.as_str()) != Some("session-aggregate")
            {
                if let Some(key) = record.get("sessionKey").and_then(|v| v.as_str()) {
                    detailed.insert((record_agent.to_string(), key.to_string()));
                }
            }
        }
        if !detailed.is_empty() {
            for id in &initial_keys {
                let old = &self.state["records"][id];
                let old_agent = old.get("agent").and_then(|v| v.as_str()).unwrap_or("");
                if matches!(old_agent, "workbuddy" | "codex")
                    && old.get("accountingKind").and_then(|v| v.as_str()) == Some("session-aggregate")
                    && old
                        .get("sessionKey")
                        .and_then(|v| v.as_str())
                        .is_some_and(|k| detailed.contains(&(old_agent.to_string(), k.to_string())))
                {
                    self.state["records"].as_object_mut().unwrap().remove(id);
                }
            }
        }
        let mut codex_tur_min_ts: HashMap<String, i64> = HashMap::new();
        let codex_incoming = scan.get("codex").map(|r| r.records.as_slice()).unwrap_or(&[]);
        for record in retained.iter().chain(codex_incoming.iter()) {
            if record.get("agent").and_then(|v| v.as_str()) == Some("codex")
                && record.get("accountingKind").and_then(|v| v.as_str()) == Some("token-usage-record")
            {
                if let (Some(sk), Some(ts)) = (
                    record.get("sessionKey").and_then(|v| v.as_str()).filter(|s| !s.is_empty()),
                    parse_ts_ms(record.get("timestamp")),
                ) {
                    codex_tur_min_ts
                        .entry(sk.to_string())
                        .and_modify(|prev| *prev = (*prev).min(ts))
                        .or_insert(ts);
                }
            }
        }
        if !codex_tur_min_ts.is_empty() {
            let mut removed_tur: HashSet<String> = HashSet::new();
            for id in &initial_keys {
                let Some(old) = self.state["records"].get(id) else {
                    continue;
                };
                if old.get("agent").and_then(|v| v.as_str()) == Some("codex")
                    && old.get("accountingKind").and_then(|v| v.as_str()) != Some("token-usage-record")
                {
                    if let (Some(sk), Some(ts)) = (
                        old.get("sessionKey").and_then(|v| v.as_str()),
                        parse_ts_ms(old.get("timestamp")),
                    ) {
                        if let Some(&min_ts) = codex_tur_min_ts.get(sk) {
                            if ts >= min_ts.saturating_sub(10_000) {
                                self.backup(&mut backed_up, "statistics-before-tur-");
                                self.state["records"].as_object_mut().unwrap().remove(id);
                                removed_tur.insert(id.clone());
                            }
                        }
                    }
                }
            }
            if !removed_tur.is_empty() {
                if let Some(dups) = self.state["duplicateIds"].as_object_mut() {
                    dups.retain(|k, v| !removed_tur.contains(k) && !v.as_str().is_some_and(|owner| removed_tur.contains(owner)));
                }
            }
        }
        for agent in sources() {
            let mut result = scan.get(&agent).cloned().unwrap_or_default();
            if agent == "copilot" {
                let mut modes: HashSet<String> = self.state["records"]
                    .as_object()
                    .map(|m| m.values().filter(|r| r.get("agent").and_then(|v| v.as_str()) == Some("copilot")).filter_map(|r| r.get("entry").and_then(|v| v.as_str()).map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                for record in &result.records {
                    if let Some(entry) = record.get("entry").and_then(|v| v.as_str()) {
                        modes.insert(entry.to_string());
                    }
                }
                if modes.len() > 1 {
                    result.records.clear();
                    result.partial = true;
                    if !result.errors.iter().any(|e| e == "COPILOT_SOURCE_MODE_CONFLICT") {
                        result.errors.push("COPILOT_SOURCE_MODE_CONFLICT".to_string());
                    }
                } else if result.records.iter().any(|r| r.get("entry").and_then(|v| v.as_str()) == Some("cli")) {
                    let previous: Vec<Value> = retained.iter().filter(|r| r.get("agent").and_then(|v| v.as_str()) == Some("copilot") && r.get("entry").and_then(|v| v.as_str()) == Some("cli")).cloned().collect();
                    let mut combined = previous.clone();
                    combined.extend(result.records.iter().cloned());
                    let intervals = copilot_intervals(&combined);
                    result.partial = result.partial || !intervals.warnings.is_empty();
                    for warning in &intervals.warnings {
                        if !result.errors.contains(warning) {
                            result.errors.push(warning.clone());
                        }
                    }
                    let next: HashMap<String, Value> = intervals.records.iter().filter_map(|r| Some((r.get("id")?.as_str()?.to_string(), r.clone()))).collect();
                    let corrected: Vec<Value> = previous
                        .iter()
                        .filter(|record| {
                            let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            !next.contains_key(id) || stringify(record) != stringify(&next[id])
                        })
                        .cloned()
                        .collect();
                    if !corrected.is_empty() {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                    }
                    for record in corrected {
                        let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        self.state["records"].as_object_mut().unwrap().remove(&id);
                    }
                    result.records = intervals.records;
                }
            }
            if agent == "cursor" {
                let mut modes: HashSet<String> = self.state["records"]
                    .as_object()
                    .map(|m| m.values().filter(|r| r.get("agent").and_then(|v| v.as_str()) == Some("cursor")).filter_map(|r| r.get("entry").and_then(|v| v.as_str()).map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                for record in &result.records {
                    if let Some(entry) = record.get("entry").and_then(|v| v.as_str()) {
                        modes.insert(entry.to_string());
                    }
                }
                if modes.len() > 1 {
                    result.records.clear();
                    result.partial = true;
                    if !result.errors.iter().any(|e| e == "CURSOR_SOURCE_MODE_CONFLICT") {
                        result.errors.push("CURSOR_SOURCE_MODE_CONFLICT".to_string());
                    }
                }
            }
            let mut errors: Vec<String> = result.errors.clone();
            let add_error = |errors: &mut Vec<String>, code: &str| {
                if !errors.iter().any(|e| e == code) {
                    errors.push(code.to_string());
                }
            };
            for record in &result.records {
                let record_id = record.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                if matches!(agent.as_str(), "workbuddy" | "codex")
                    && record.get("accountingKind").and_then(|v| v.as_str()) == Some("session-aggregate")
                    && record
                        .get("sessionKey")
                        .and_then(|v| v.as_str())
                        .is_some_and(|k| detailed.contains(&(agent.clone(), k.to_string())))
                {
                    continue;
                }
                if agent == "codex" && record.get("accountingKind").and_then(|v| v.as_str()) != Some("token-usage-record") {
                    if let (Some(sk), Some(ts)) = (
                        record.get("sessionKey").and_then(|v| v.as_str()),
                        parse_ts_ms(record.get("timestamp")),
                    ) {
                        if codex_tur_min_ts.get(sk).is_some_and(|&min_ts| ts >= min_ts.saturating_sub(10_000)) {
                            continue;
                        }
                    }
                }
                let mut owner_id = self.state["duplicateIds"].get(&record_id).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| record_id.clone());
                if let Some(csv_id) = record.get("csvIdentity").and_then(|v| v.as_str()) {
                    owner_id = exports.get(csv_id).cloned().unwrap_or(owner_id);
                    exports.insert(csv_id.to_string(), owner_id.clone());
                    if owner_id != record_id {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                        self.state["duplicateIds"][&record_id] = json!(owner_id);
                        if self.state["records"].get(&record_id).map(|v| v.is_null()).unwrap_or(true) {
                            self.state["records"][&record_id] = record.clone();
                        }
                    }
                }
                if let Some(shared_key) = record.get("sharedKey").and_then(|v| v.as_str()).map(|s| s.to_string()) {
                    let mut identities: Vec<String> = record.get("sharedRecordIds").and_then(|v| v.as_array()).map(|l| l.iter().filter_map(|v| v.as_str()).map(|s| s.to_string()).collect()).unwrap_or_default();
                    if let Some(existing) = shared.get(&shared_key) {
                        identities.push(existing.clone());
                    }
                    if self.state["records"].get(&owner_id).map(|v| !v.is_null()).unwrap_or(false) {
                        identities.push(owner_id.clone());
                    }
                    let mut existing: Vec<String> = identities.into_iter().filter(|id| self.state["records"].get(id).map(|v| !v.is_null()).unwrap_or(false)).collect();
                    existing.sort_by_key(|id| position(&mut record_order, &processed, id));
                    existing.dedup();
                    owner_id = existing.first().cloned().unwrap_or(owner_id);
                    if truthy(self.state["duplicateIds"].get(&owner_id)) {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                        self.state["duplicateIds"].as_object_mut().unwrap().remove(&owner_id);
                    }
                    for id in existing.iter().filter(|id| **id != owner_id) {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                        let candidate = self.state["records"][id].clone();
                        let owner = self.state["records"][&owner_id].clone();
                        let choice = select_usage_snapshot(Some(&owner), &candidate);
                        self.state["records"][&owner_id] = keep_identity(&owner, &choice.record);
                        if choice.issue == Some(CONFLICT) {
                            add_error(&mut errors, CONFLICT);
                            let owner_agent = owner.get("agent").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            if !conflicts.contains(&owner_agent) {
                                conflicts.push(owner_agent);
                            }
                        }
                        self.state["duplicateIds"][id] = json!(owner_id);
                    }
                    if owner_id != record_id {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                        self.state["duplicateIds"][&record_id] = json!(owner_id);
                        if self.state["records"].get(&record_id).map(|v| v.is_null()).unwrap_or(true) {
                            self.state["records"][&record_id] = record.clone();
                        }
                    }
                    shared.insert(shared_key, owner_id.clone());
                }
                let old = self.state["records"].get(&owner_id).filter(|v| !v.is_null()).cloned();
                let replace_stale_workbuddy = agent == "workbuddy"
                    && workbuddy_clean_scan
                    && !truthy(record.get("usageConflict"))
                    && old.as_ref().is_some_and(|o| {
                        o.get("agent").and_then(|v| v.as_str()) == Some("workbuddy")
                            && o.get("totalTokens") == record.get("totalTokens")
                            && (truthy(o.get("usageConflict"))
                                || o.get("quality").and_then(|v| v.as_str()) == Some("invalid-reasoning")
                                || (o.get("cacheRead").and_then(|v| v.as_i64()) == Some(0)
                                    && record.get("cacheRead").and_then(|v| v.as_i64()).is_some_and(|c| c > 0)
                                    && o.get("inputUncached").and_then(|v| v.as_i64())
                                        == record.get("inputUncached").and_then(|v| v.as_i64()).and_then(|iu| {
                                            record.get("cacheRead").and_then(|v| v.as_i64()).map(|cr| iu + cr)
                                        })))
                    });
                let choice = if replace_stale_workbuddy {
                    select_usage_snapshot(None, record)
                } else {
                    select_usage_snapshot(old.as_ref(), record)
                };
                if let Some(issue) = choice.issue {
                    add_error(&mut errors, issue);
                }
                if choice.issue == Some(CONFLICT) {
                    let conflict_agent = old.as_ref().and_then(|o| o.get("agent")).and_then(|v| v.as_str()).or_else(|| record.get("agent").and_then(|v| v.as_str())).unwrap_or("").to_string();
                    if !conflicts.contains(&conflict_agent) {
                        conflicts.push(conflict_agent);
                    }
                }
                if let Some(old) = &old {
                    if old.get("sharedKey").and_then(|v| v.as_str()).map(|k| Some(k) != record.get("sharedKey").and_then(|v| v.as_str())).unwrap_or(false) {
                        self.backup(&mut backed_up, "statistics-before-identity-");
                    }
                }
                let mut saved = match &old {
                    Some(old) => {
                        if stringify(&choice.record) == stringify(old) {
                            old.clone()
                        } else {
                            keep_identity(old, &choice.record)
                        }
                    }
                    None => choice.record,
                };
                if record.get("sharedKey").and_then(|v| v.as_str()).is_some()
                    && (saved.get("sharedKey") != record.get("sharedKey") || stringify(saved.get("sharedRecordIds").unwrap_or(&Value::Null)) != stringify(record.get("sharedRecordIds").unwrap_or(&Value::Null)))
                {
                    saved["sharedKey"] = record["sharedKey"].clone();
                    saved["sharedRecordIds"] = record.get("sharedRecordIds").cloned().unwrap_or(Value::Null);
                }
                if record.get("csvIdentity").and_then(|v| v.as_str()).is_some() && saved.get("csvIdentity") != record.get("csvIdentity") {
                    saved["csvIdentity"] = record["csvIdentity"].clone();
                }
                self.state["records"][&owner_id] = saved;
                if let Some(order) = record_order.as_mut() {
                    if !order.contains_key(&owner_id) {
                        order.insert(owner_id.clone(), order.len());
                    }
                } else {
                    processed.push(owner_id);
                }
            }
            result.errors = errors.clone();
            result.partial = result.partial || !errors.is_empty();
            for entry in &result.sessions {
                let key = entry.get("key").and_then(|v| v.as_str()).unwrap_or("");
                let mut meta = json!({"agent": agent, "id": entry.get("id"), "cwd": entry.get("cwd").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)});
                if truthy(entry.get("title")) {
                    meta["title"] = entry["title"].clone();
                }
                if truthy(entry.get("at")) {
                    meta["at"] = entry["at"].clone();
                }
                self.state["sessions"][key] = meta;
            }
            let previous = self.state["statuses"].get(&agent).cloned();
            let mut times: Vec<String> = result.records.iter().filter_map(|r| r.get("timestamp").and_then(|v| v.as_str()).map(|s| s.to_string())).collect();
            times.sort();
            let mut field_support = Map::new();
            for field in ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"] {
                let known = result.records.iter().filter(|r| !truthy(r.get("usageConflict")) && r.get(field).map(|v| !v.is_null()).unwrap_or(false)).count();
                field_support.insert(field.into(), json!(if known == 0 { "unobserved" } else if known == result.records.len() { "observed-all-records" } else { "observed-some-records" }));
            }
            let validation_verified = self.validation.get(&agent).and_then(|v| v.get("verified")).and_then(|v| v.as_bool()).unwrap_or(false);
            let parser_ok = agent != "codex" || self.validation.get(&agent).and_then(|v| v.get("parserVersion")).and_then(|v| v.as_str()) == Some("m1-projection/2");
            let real_sample_verified = validation_verified && parser_ok;
            let status = if !result.detected {
                "not-detected"
            } else if !result.errors.is_empty() && result.records.is_empty() {
                "error"
            } else if result.partial || result.records.iter().any(|r| r.get("quality").and_then(|v| v.as_str()) != Some("measured")) {
                "partial"
            } else if real_sample_verified {
                "verified"
            } else {
                "unverified"
            };
            let mut quality_issues = Map::new();
            for record in &result.records {
                let quality = record.get("quality").and_then(|v| v.as_str()).unwrap_or("");
                if quality != "measured" {
                    let count = quality_issues.get(quality).and_then(|v| v.as_u64()).unwrap_or(0);
                    quality_issues.insert(quality.to_string(), json!(count + 1));
                }
            }
            let mut fields = Map::new();
            fields.insert("totalTokens".into(), json!(if result.records.is_empty() { "unobserved" } else { "observed" }));
            for (field, value) in field_support {
                fields.insert(field, value);
            }
            fields.insert("accountQuota".into(), json!(false));
            fields.insert("actualBill".into(), json!(false));
            let last_success = if !result.errors.is_empty() || result.partial {
                previous.as_ref().and_then(|p| p.get("lastSuccess")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)
            } else {
                json!(at)
            };
            self.state["statuses"][&agent] = json!({
                "schemaVersion": "SourceCapability",
                "agent": agent, "label": crate::policy::labels().get(&agent).cloned().unwrap_or(Value::Null),
                "detected": result.detected, "observedRecords": result.records.len(), "fileCount": result.file_count,
                "status": status,
                "lastAttempt": at, "lastSuccess": last_success,
                "errors": result.errors, "malformedLines": result.skipped, "durationMs": result.duration_ms,
                "qualityIssues": quality_issues,
                "parserVersion": format!("{} + tokscale/{}", if agent == "codex" { "m1-projection/2" } else { "m1-projection/1" }, crate::native::TOKSCALE_VERSION),
                "realSampleVerified": real_sample_verified,
                "coverageStart": times.first().cloned().map(|t| json!(t)).unwrap_or_else(|| previous.as_ref().and_then(|p| p.get("coverageStart")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)),
                "coverageEnd": times.last().cloned().map(|t| json!(t)).unwrap_or_else(|| previous.as_ref().and_then(|p| p.get("coverageEnd")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)),
                "fields": fields,
                "nativeVerification": native.get("status").cloned().unwrap_or(Value::Null)
            });
        }
        for agent in &conflicts {
            let status = self.state["statuses"].get_mut(agent);
            if let Some(status) = status {
                let mut errors: Vec<Value> = status.get("errors").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                if !errors.iter().any(|e| e.as_str() == Some(CONFLICT)) {
                    errors.push(json!(CONFLICT));
                }
                status["errors"] = Value::Array(errors);
                status["status"] = json!(if truthy(status.get("detected")) { "partial" } else { "not-detected" });
                status["lastSuccess"] = previous_success.get(agent).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null);
            }
        }
        let digest = self.digest();
        if Some(digest.clone()) != self.persisted_digest {
            self.state["sequence"] = json!(self.state["sequence"].as_i64().unwrap_or(0) + 1);
            self.state["updatedAt"] = json!(at);
            let ledger = path::join(&[&self.dir, "statistics.json"]);
            let state = self.state.clone();
            self.collection_write(&ledger, &state)?;
            self.persisted_digest = Some(digest);
        }
        if self.staging {
            Ok(None)
        } else {
            Ok(Some(self.snapshot()?))
        }
    }

    pub fn prepare_collection(&mut self, scan: Option<&Scan>, native: &Value, custom: Option<&Value>) -> Result<Option<Batch>, String> {
        let custom_changed = custom
            .and_then(|c| c.as_object())
            .map(|entries| {
                entries.iter().any(|(id, result)| {
                    let source = self.state.get("customSources").and_then(|s| s.get(id));
                    match source {
                        Some(source) if truthy(source.get("enabled")) && !truthy(source.get("archived")) => {
                            let mut next = source.as_object().cloned().unwrap_or_default();
                            for key in ["files", "diagnostics", "fileCount"] {
                                if let Some(value) = result.get(key) {
                                    next.insert(key.into(), value.clone());
                                }
                            }
                            stringify(source) != stringify(&Value::Object(next))
                        }
                        _ => false,
                    }
                })
            })
            .unwrap_or(false);
        if scan.is_none() && !custom_changed {
            return Ok(None);
        }
        let mut draft = self.clone();
        draft.writes = Vec::new();
        let cloned = self.collection_state();
        draft.state = self.metrics.measure("clone", || Ok(cloned))?;
        draft.snapshot_cache = None;
        draft.staging = true;
        draft.collection_previous = Some((self.state.clone(), self.snapshot_cache.clone().unwrap_or(Value::Null)));
        if let Some(scan) = scan {
            draft.ingest_draft(scan, native)?;
        }
        if let Some(custom) = custom {
            draft.ingest_custom(custom)?;
        }
        let digest = draft.persisted_digest.clone().unwrap_or_else(|| draft.digest());
        let ledger = path::join(&[&self.dir, "statistics.json"]);
        let changed = draft.writes.iter().any(|(file, _)| file == &ledger) && Some(digest.clone()) != self.persisted_digest;
        draft.state["sequence"] = json!(self.state["sequence"].as_i64().unwrap_or(0) + if changed { 1 } else { 0 });
        let mut snapshot = None;
        if changed {
            draft.state["updatedAt"] = json!(iso_from_ms(now_ms()));
            draft.snapshot_cache = None;
            snapshot = Some(draft.snapshot()?);
        }
        Ok(Some(Batch { writes: std::mem::take(&mut draft.writes), draft, ledger, digest, changed, scan: scan.cloned(), snapshot }))
    }

    pub fn commit_collection(&mut self, batch: Batch, verified_at: Option<&str>) -> Result<Value, String> {
        let Batch { mut draft, writes, ledger, digest, changed, scan, mut snapshot } = batch;
        if let Some(verified_at) = verified_at {
            if let Some(scan) = &scan {
                for agent in sources() {
                    if let Some(status) = draft.state["statuses"].get_mut(&agent) {
                        status["lastAttempt"] = json!(verified_at);
                        let errors_empty = status.get("errors").and_then(|v| v.as_array()).map(|e| e.is_empty()).unwrap_or(true);
                        let partial = scan.get(&agent).map(|r| r.partial).unwrap_or(false);
                        if errors_empty && !partial {
                            status["lastSuccess"] = json!(verified_at);
                        }
                    }
                }
            }
            if changed {
                draft.state["updatedAt"] = json!(verified_at);
                if let Some(snapshot) = snapshot.as_mut() {
                    snapshot["collectedAt"] = json!(verified_at);
                    snapshot["generatedAt"] = json!(verified_at);
                }
            }
        }
        if changed {
            for (file, value) in &writes {
                if file != &ledger {
                    if let Some(value) = value {
                        atomic(Path::new(file), value, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
                    }
                }
            }
            let state = draft.state.clone();
            self.collection_write(&ledger, &state)?;
            self.state = draft.state;
            self.snapshot_cache = snapshot;
            self.projection_basis = draft.projection_basis;
            self.projection_calendar = draft.projection_calendar;
            self.workbench_cache = None;
            self.persisted_digest = Some(digest);
        } else if scan.is_some() {
            self.state = draft.state;
            self.snapshot_cache = None;
            self.workbench_cache = None;
        }
        self.snapshot()
    }

    pub fn ingest_collection(&mut self, scan: Option<&Scan>, native: &Value, custom: Option<&Value>) -> Result<Value, String> {
        match self.prepare_collection(scan, native, custom)? {
            Some(batch) => self.commit_collection(batch, None),
            None => self.snapshot(),
        }
    }

    pub fn commit_custom(&mut self, source: &Value, records: &[Value]) -> Result<bool, String> {
        let source_id = source.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let old = self.state.get("customSources").and_then(|s| s.get(source_id)).cloned();
        if stringify(old.as_ref().unwrap_or(&Value::Null)) == stringify(source) {
            return Ok(false);
        }
        let mut state = self.state.as_object().cloned().unwrap_or_default();
        let mut custom_sources = self.state.get("customSources").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        custom_sources.insert(source_id.to_string(), source.clone());
        state.insert("customSources".into(), Value::Object(custom_sources));
        let mut records_map = self.state["records"].as_object().cloned().unwrap_or_default();
        records_map.retain(|_, record| record.get("agent").and_then(|v| v.as_str()) != Some(source_id));
        for record in records {
            records_map.insert(record.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(), record.clone());
        }
        state.insert("records".into(), Value::Object(records_map));
        state.insert("statuses".into(), self.state["statuses"].clone());
        let updated_at = iso_from_ms(now_ms());
        state.insert("sequence".into(), json!(self.state["sequence"].as_i64().unwrap_or(0) + 1));
        state.insert("updatedAt".into(), json!(updated_at));
        let mut state = Value::Object(state);
        let d = source.get("diagnostics").cloned().unwrap_or(json!({}));
        let mut errors: Vec<Value> = d.get("errors").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if truthy(d.get("invalid")) {
            errors.push(json!("SOURCE_ROW_INVALID"));
        }
        if truthy(d.get("unsupported")) {
            errors.push(json!("CUSTOM_COUNTER_UNSUPPORTED"));
        }
        if truthy(d.get("conflicts")) {
            errors.push(json!(CONFLICT));
        }
        if truthy(d.get("retained")) {
            errors.push(json!("CUSTOM_HISTORY_RETAINED"));
        }
        let status = if !errors.is_empty() || records.iter().any(|r| r.get("quality").and_then(|v| v.as_str()) != Some("measured")) { "partial" } else { "unverified" };
        let last_success = if errors.is_empty() {
            json!(updated_at)
        } else {
            self.state["statuses"].get(source_id).and_then(|s| s.get("lastSuccess")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)
        };
        state["statuses"][source_id] = json!({
            "agent": source_id, "status": status, "lastSuccess": last_success,
            "observedRecords": records.len(), "realSampleVerified": false, "errors": errors,
            "parserVersion": format!("custom-jsonl/1:{}", source.get("version").and_then(|v| v.as_i64()).unwrap_or(1))
        });
        if truthy(source.get("previous")) && old.as_ref().and_then(|o| o.get("version")) != source.get("version") {
            if let Some(old) = &old {
                let file = path::join(&[&self.dir, "backups", &format!("custom-{source_id}-{}.json", state["sequence"].as_i64().unwrap_or(0))]);
                self.collection_write(&file, old)?;
            }
        }
        if self.state.get("customSources").and_then(|v| v.as_object()).map(|m| m.is_empty()).unwrap_or(true) {
            let suffix: String = rand::random::<[u8; 4]>().iter().map(|b| format!("{b:02x}")).collect();
            let file = path::join(&[&self.dir, "backups", &format!("statistics-before-custom-v1-{}-{suffix}.json", now_ms())]);
            let current = self.state.clone();
            self.collection_write(&file, &current)?;
        }
        let ledger = path::join(&[&self.dir, "statistics.json"]);
        self.collection_write(&ledger, &state)?;
        self.state = state;
        self.snapshot_cache = None;
        self.workbench_cache = None;
        self.persisted_digest = None;
        Ok(true)
    }

    pub fn ingest_custom(&mut self, results: &Value) -> Result<(), String> {
        if let Some(entries) = results.as_object() {
            for (id, result) in entries {
                let source = self.state.get("customSources").and_then(|s| s.get(id)).cloned();
                if let Some(source) = source {
                    if truthy(source.get("enabled")) && !truthy(source.get("archived")) {
                        let mut next = source.as_object().cloned().unwrap_or_default();
                        for key in ["files", "diagnostics", "fileCount"] {
                            if let Some(value) = result.get(key) {
                                next.insert(key.into(), value.clone());
                            }
                        }
                        let records: Vec<Value> = result.get("records").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        self.commit_custom(&Value::Object(next), &records)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn catalog_hash(&self) -> String {
        self.model_catalog_hash.clone()
    }

    pub fn override_hash(&self) -> String {
        sha256_text(&stringify(&self.overrides))
    }

    pub fn pricing(&mut self, view: Option<&str>) -> Result<Value, String> {
        if view == Some("coverage") {
            let fallback = truthy(self.billing.get("fallback"));
            let floor = truthy(self.billing.get("partialLowerBound"));
            return Ok(if fallback || floor {
                let mut pricing = self.current_pricing();
                valuation::coverage_of(&mut pricing, &self.records())
            } else {
                Value::Null
            });
        }
        if view.is_some() {
            return Err("PRICE_SETTING_INVALID".to_string());
        }
        let base = pricing::catalog();
        let mut models: Map<String, Value> = Map::new();
        if let Some(entries) = self.model_catalog.as_object() {
            for (key, rates) in entries {
                let cut = key.find('/').unwrap_or(0);
                models.insert(
                    key.clone(),
                    json!({"provider": &key[..cut], "model": &key[cut + 1..], "rates": rates,
                        "origin": rates.get("provenance").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or(json!("reference-unverified")),
                        "source": rates.get("source").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["source"].clone())}),
                );
            }
        }
        let mut pricing = self.current_pricing();
        for record in self.record_refs() {
            let key = format!("{}/{}", record.get("provider").and_then(|v| v.as_str()).unwrap_or(""), record.get("model").and_then(|v| v.as_str()).unwrap_or(""));
            let row = models.entry(key).or_insert_with(|| {
                json!({"provider": record.get("provider"), "model": record.get("model"), "rates": {}, "origin": "unpriced", "source": null,
                    "numbered": is_identifier(record.get("model").unwrap_or(&Value::Null)) && is_identifier(record.get("provider").unwrap_or(&Value::Null))})
            });
            let resolved = pricing.resolve_price(record);
            row["observed"] = json!(true);
            let rates = resolved.get("rates").filter(|v| !v.is_null());
            if rates.map(|r| r.get("provenance").and_then(|v| v.as_str()) != Some("reference-unverified")).unwrap_or(false) {
                row["rates"] = rates.cloned().unwrap_or(Value::Null);
                row["origin"] = resolved.get("origin").cloned().unwrap_or(Value::Null);
                row["target"] = resolved.get("target").cloned().unwrap_or(Value::Null);
            }
        }
        if let Some(entries) = self.overrides.as_object() {
            for (key, rates) in entries {
                let cut = key.find('/').unwrap_or(0);
                let mut row = models.get(key).and_then(|v| v.as_object()).cloned().unwrap_or_default();
                row.insert("provider".into(), json!(&key[..cut]));
                row.insert("model".into(), json!(&key[cut + 1..]));
                row.insert("rates".into(), rates.clone());
                row.insert("origin".into(), json!("manual"));
                row.insert("source".into(), Value::Null);
                row.insert("numbered".into(), json!(true));
                models.insert(key.clone(), Value::Object(row));
            }
        }
        let observed_rows: Vec<Value> = models.values().filter(|row| truthy(row.get("observed"))).cloned().collect();
        let suggestions = model_aliases::suggest(&observed_rows, &self.model_catalog, &self.overrides);
        let observed: Vec<Value> = observed_rows
            .iter()
            .map(|row| {
                json!({"provider": row.get("provider"), "model": row.get("model"), "target": row.get("target").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null),
                    "priced": !["unpriced", "reference-unverified"].contains(&row.get("origin").and_then(|v| v.as_str()).unwrap_or(""))})
            })
            .collect();
        let priced = models
            .values()
            .filter(|row| {
                !["unpriced", "reference-unverified", "official-thirdparty-unverified"].contains(&row.get("origin").and_then(|v| v.as_str()).unwrap_or(""))
                    && row.get("rates").and_then(|r| r.get("inputUncached")).and_then(|v| v.as_f64()).map(|v| v.is_finite()).unwrap_or(false)
                    && row.get("rates").and_then(|r| r.get("output")).and_then(|v| v.as_f64()).map(|v| v.is_finite()).unwrap_or(false)
            })
            .count();
        let unpriced = models.values().filter(|row| row.get("origin").and_then(|v| v.as_str()) == Some("unpriced")).count();
        let manual = models.values().filter(|row| row.get("origin").and_then(|v| v.as_str()) == Some("manual")).count();
        let model_rows: Vec<Value> = models
            .values()
            .map(|row| {
                let mut next = row.as_object().cloned().unwrap_or_default();
                let rates = row.get("rates").cloned().unwrap_or(json!({}));
                let scaled: Map<String, Value> = FIELDS
                    .iter()
                    .map(|field| {
                        let value = rates.get(*field).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
                        (field.to_string(), value.map(|v| json!(v * 1e6)).unwrap_or(Value::Null))
                    })
                    .collect();
                next.insert("rates".into(), Value::Object(scaled));
                Value::Object(next)
            })
            .collect();
        let version = if self.remote_catalog.is_some() { json!(format!("{}+models-dev/1", base["version"].as_str().unwrap_or(""))) } else { base["version"].clone() };
        Ok(json!({
            "version": version,
            "obtainedAt": self.remote_catalog.as_ref().and_then(|r| r.get("obtainedAt")).filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["obtainedAt"].clone()),
            "sha256": self.catalog_hash(), "overrideSha256": self.override_hash(),
            "basis": base["basis"], "source": base["source"], "currencies": ["USD"],
            "tiers": base.get("tiers").cloned().unwrap_or(json!({})),
            "billing": self.billing,
            "suggestions": suggestions,
            "observed": observed,
            "counts": {"models": models.len(), "priced": priced, "unpriced": unpriced, "manual": manual},
            "models": model_rows
        }))
    }

    pub fn probe(&mut self, entry: &Value) -> Result<Value, String> {
        let value = validate(entry)?;
        let provider = value["provider"].as_str().ok_or("PRICE_IDENTIFIER_INVALID")?;
        let model = value["model"].as_str().ok_or("PRICE_IDENTIFIER_INVALID")?;
        let key = format!("{provider}/{model}");
        let previous = self.overrides.get(&key).filter(|v| !v.is_null()).cloned().or_else(|| self.model_catalog.get(&key).filter(|v| !v.is_null()).cloned());
        let mut affected_records = 0u64;
        let mut affected_tokens = 0.0f64;
        let mut matching: Vec<Value> = Vec::new();
        for record in self.record_refs() {
            if format!("{}/{}", record.get("provider").and_then(|v| v.as_str()).unwrap_or(""), record.get("model").and_then(|v| v.as_str()).unwrap_or("")) != key {
                continue;
            }
            affected_records += 1;
            affected_tokens += record.get("totalTokens").and_then(|v| v.as_f64()).filter(|n| n.is_finite()).unwrap_or(0.0);
            matching.push(record.clone());
        }
        let mut overrides = self.overrides.as_object().cloned().unwrap_or_default();
        overrides.insert(key.clone(), value["rates"].clone());
        let mut pricing = Pricing::new(Value::Object(overrides), self.model_catalog.clone(), self.billing.clone());
        let coverage = valuation::coverage_of(&mut pricing, &matching);
        let sample = matching.first();
        let mut sample_eval: Option<Eval> = None;
        if let Some(sample) = sample {
            let mut rates = value["rates"].as_object().cloned().unwrap_or_default();
            rates.insert("provenance".into(), json!("manual"));
            rates.insert("billingProvider".into(), value["provider"].clone());
            let mut eval = evaluate(sample, &json!({}), Some(&Value::Object(rates)));
            if eval.lower.is_some() {
                let multiplier = self.billing.get("defaults").and_then(|d| d.get(sample.get("agent").and_then(|v| v.as_str()).unwrap_or(""))).and_then(|d| d.get("multiplier")).and_then(|v| v.as_f64()).unwrap_or(1.0);
                eval.lower = eval.lower.map(|l| l * multiplier);
                eval.upper = eval.upper.map(|u| u * multiplier);
            }
            sample_eval = Some(eval);
        }
        let previous_rates = previous.as_ref().map(|previous| {
            Value::Object(
                FIELDS
                    .iter()
                    .map(|field| {
                        let value = previous.get(*field).and_then(|v| v.as_f64()).filter(|v| v.is_finite());
                        (field.to_string(), value.map(|v| json!(v * 1e6)).unwrap_or(Value::Null))
                    })
                    .collect::<Map<String, Value>>(),
            )
        });
        Ok(json!({
            "key": key, "provider": value["provider"], "model": value["model"], "rates": value["rates"],
            "origin": if self.overrides.get(&key).map(|v| !v.is_null()).unwrap_or(false) { json!("manual") }
                else { previous.as_ref().map(|p| p.get("provenance").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or(json!("reference-unverified"))).unwrap_or(json!("unpriced")) },
            "previous": previous_rates.unwrap_or(Value::Null),
            "affectedRecords": affected_records, "affectedTokens": affected_tokens, "coverage": coverage,
            "sample": sample_eval.map(|eval| json!({"reason": eval.reason, "lower": eval.lower, "upper": eval.upper})).unwrap_or(Value::Null)
        }))
    }

    pub fn price_try(&mut self, request: &Value) -> Result<Value, String> {
        let key = request.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let targets = request.get("targets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if request.get("key").map(|v| !v.is_string()).unwrap_or(true) || targets.len() > 16 || targets.iter().any(|target| !valuation::valid_price_target(target, &self.overrides, &self.model_catalog)) {
            return Err("PRICE_SETTING_INVALID".to_string());
        }
        let records: Vec<Value> = self.records().into_iter().filter(|r| format!("{}/{}", r.get("provider").and_then(|v| v.as_str()).unwrap_or(""), r.get("model").and_then(|v| v.as_str()).unwrap_or("")) == key).collect();
        let base_pricing = self.current_pricing();
        let current = {
            let mut pricing = base_pricing.clone();
            valuation::coverage_of(&mut pricing, &records)
        };
        let mut results = Vec::new();
        for target in &targets {
            let mut billing = self.billing.as_object().cloned().unwrap_or_default();
            let mut mappings = billing.get("mappings").and_then(|v| v.as_object()).cloned().unwrap_or_default();
            mappings.insert(key.to_string(), target.clone());
            billing.insert("mappings".into(), Value::Object(mappings));
            let mut pricing = Pricing::new(self.overrides.clone(), self.model_catalog.clone(), Value::Object(billing));
            results.push(json!({"target": target, "coverage": valuation::coverage_of(&mut pricing, &records)}));
        }
        Ok(json!({"key": key, "manual": self.overrides.get(key).map(|v| !v.is_null()).unwrap_or(false), "current": current, "results": results}))
    }

    pub fn price_plan(&mut self, request: &Value) -> Result<Value, String> {
        let auto = request.get("auto").and_then(|v| v.as_bool()).unwrap_or(true);
        let partial = request.get("partial").and_then(|v| v.as_bool()).unwrap_or(false);
        let fallback = request.get("fallback").filter(|v| !v.is_null()).cloned();
        if let Some(fallback) = &fallback {
            if !valuation::valid_price_target(fallback, &self.overrides, &self.model_catalog) {
                return Err("PRICE_SETTING_INVALID".to_string());
            }
        }
        let records = self.records();
        let mut groups: indexmap::IndexMap<String, Vec<Value>> = indexmap::IndexMap::new();
        for record in &records {
            let key = format!("{}/{}", record.get("provider").and_then(|v| v.as_str()).unwrap_or(""), record.get("model").and_then(|v| v.as_str()).unwrap_or(""));
            groups.entry(key).or_default().push(record.clone());
        }
        let observed: Vec<Value> = groups.values().map(|list| json!({"provider": list[0].get("provider"), "model": list[0].get("model")})).collect();
        let suggestions = model_aliases::suggest(&observed, &self.model_catalog, &self.overrides);
        let plan_overrides = self.overrides.clone();
        let plan_models = self.model_catalog.clone();
        let rules = |billing: &Value| Pricing::new(plan_overrides.clone(), plan_models.clone(), billing.clone());
        let num_val = |v: Option<&Value>| -> f64 {
            v.and_then(|x| x.as_f64()).filter(|n| n.is_finite()).unwrap_or(0.0)
        };
        let tok_json = |n: f64| -> Value {
            if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
                json!(n as i64)
            } else {
                json!(n)
            }
        };
        let closable = |coverage: &Value| -> f64 {
            coverage.get("left").and_then(|v| v.as_array()).map(|rows| {
                rows.iter()
                    .filter(|row| FIXABLE.contains(&row.get("reason").and_then(|v| v.as_str()).unwrap_or("")))
                    .map(|row| num_val(row.get("tokens")))
                    .sum()
            }).unwrap_or(0.0)
        };
        let mut base = self.billing.as_object().cloned().unwrap_or_default();
        base.remove("fallback");
        base.remove("partialLowerBound");
        let base = Value::Object(base);
        let start = rules(&base);
        let agents_of = |list: &[Value]| -> Vec<Value> {
            let mut agents: Vec<Value> = Vec::new();
            for record in list {
                let agent = record.get("agent").cloned().unwrap_or(Value::Null);
                if !agents.contains(&agent) {
                    agents.push(agent);
                }
            }
            agents
        };
        let mut matched: Vec<Value> = Vec::new();
        let mut undecided: Vec<Value> = Vec::new();
        for (key, list) in &groups {
            let current = {
                let mut pricing = start.clone();
                valuation::coverage_of(&mut pricing, list)
            };
            let open = closable(&current);
            if open <= 0.0 {
                continue;
            }
            let candidates: Vec<Value> = if self.overrides.get(key).map(|v| !v.is_null()).unwrap_or(false) {
                Vec::new()
            } else {
                suggestions.get(key).and_then(|s| s.get("candidates")).and_then(|v| v.as_array()).cloned().unwrap_or_default()
            };
            let mut whole: Vec<(Value, Value)> = Vec::new();
            for candidate in &candidates {
                let mut billing = base.as_object().cloned().unwrap_or_default();
                let mut mappings = billing.get("mappings").and_then(|v| v.as_object()).cloned().unwrap_or_default();
                mappings.insert(key.clone(), candidate["target"].clone());
                billing.insert("mappings".into(), Value::Object(mappings));
                let coverage = {
                    let mut pricing = rules(&Value::Object(billing));
                    valuation::coverage_of(&mut pricing, list)
                };
                if closable(&coverage) <= 0.0 && num_val(coverage.get("counted")) > num_val(current.get("counted")) {
                    whole.push((candidate.clone(), coverage));
                }
            }
            let mut prices: Vec<String> = Vec::new();
            for (candidate, _) in &whole {
                let text = stringify(&candidate["rates"]);
                if !prices.contains(&text) {
                    prices.push(text);
                }
            }
            const OFFICIAL_VENDORS: [&str; 12] = ["openai", "anthropic", "google", "deepseek", "xiaomi", "zai", "minimax", "alibaba", "moonshot", "tencent", "opencode", "qwen"];
            let observed_provider = key.split('/').next().unwrap_or("");
            let pick_single_price = |items: &[&(Value, Value)]| -> Option<(Value, Value)> {
                if items.is_empty() {
                    return None;
                }
                let mut distinct: Vec<String> = Vec::new();
                for (candidate, _) in items {
                    let text = stringify(&candidate["rates"]);
                    if !distinct.contains(&text) {
                        distinct.push(text);
                    }
                }
                if distinct.len() == 1 {
                    Some(items[0].clone())
                } else {
                    None
                }
            };
            let chosen = if prices.len() == 1 {
                whole.first().cloned()
            } else if prices.len() > 1 {
                let same_provider: Vec<&(Value, Value)> = whole
                    .iter()
                    .filter(|(c, _)| c.get("provider").and_then(|v| v.as_str()) == Some(observed_provider))
                    .collect();
                let official_only: Vec<&(Value, Value)> = whole
                    .iter()
                    .filter(|(c, _)| {
                        c.get("provider")
                            .and_then(|v| v.as_str())
                            .is_some_and(|p| OFFICIAL_VENDORS.contains(&p))
                    })
                    .collect();
                pick_single_price(&same_provider).or_else(|| pick_single_price(&official_only))
            } else {
                None
            };
            if let Some((candidate, coverage)) = chosen {
                matched.push(json!({"key": key, "target": candidate["target"],
                    "tokens": tok_json(num_val(coverage.get("counted")) - num_val(current.get("counted"))),
                    "lower": coverage["lower"], "agents": agents_of(list)}));
            } else {
                let why = if self.overrides.get(key).map(|v| !v.is_null()).unwrap_or(false) {
                    "manual-incomplete"
                } else if prices.len() > 1 {
                    "several-prices"
                } else if !candidates.is_empty() {
                    "no-whole-candidate"
                } else {
                    "no-candidate"
                };
                undecided.push(json!({"key": key, "tokens": tok_json(open), "agents": agents_of(list), "candidates": candidates.len(), "why": why}));
            }
        }
        let mut mappings = Map::new();
        if auto {
            for item in &matched {
                mappings.insert(item["key"].as_str().unwrap_or("").to_string(), item["target"].clone());
            }
        }
        let mut step_a = base.as_object().cloned().unwrap_or_default();
        let mut base_mappings = step_a.get("mappings").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        for (key, value) in &mappings {
            base_mappings.insert(key.clone(), value.clone());
        }
        step_a.insert("mappings".into(), Value::Object(base_mappings));
        let step_a = Value::Object(step_a);
        let mut step_b = step_a.clone();
        if let Some(fallback) = &fallback {
            step_b["fallback"] = fallback.clone();
        }
        let mut step_c = step_b.clone();
        step_c["partialLowerBound"] = json!(true);
        let lefts: Vec<Value> = if auto {
            undecided.clone()
        } else {
            let mut rows: Vec<Value> = matched.iter().map(|item| json!({"key": item["key"], "tokens": item["tokens"], "agents": item["agents"], "candidates": 1, "why": "auto-off"})).collect();
            rows.extend(undecided.iter().cloned());
            rows
        };
        let gain = |from: &Pricing, to: &Pricing| -> Value {
            let mut models: Vec<Value> = Vec::new();
            let mut tokens = 0.0f64;
            let mut usd = 0f64;
            for (key, list) in &groups {
                let a = {
                    let mut pricing = from.clone();
                    valuation::coverage_of(&mut pricing, list)
                };
                let b = {
                    let mut pricing = to.clone();
                    valuation::coverage_of(&mut pricing, list)
                };
                let more = num_val(b.get("counted")) - num_val(a.get("counted"));
                if more > 0.0 {
                    let added = b.get("lower").and_then(|v| v.as_f64()).unwrap_or(0.0) - a.get("lower").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    models.push(json!({"key": key, "tokens": tok_json(more), "lower": added, "agents": agents_of(list)}));
                    tokens += more;
                    usd += added;
                }
            }
            models.sort_by(|a, b| num_val(b.get("tokens")).total_cmp(&num_val(a.get("tokens"))));
            json!({"models": models, "tokens": tok_json(tokens), "lower": usd})
        };
        let final_rules = rules(if partial { &step_c } else { &step_b });
        let before = {
            let mut pricing = self.current_pricing();
            valuation::coverage_of(&mut pricing, &records)
        };
        let after = {
            let mut pricing = final_rules.clone();
            valuation::coverage_of(&mut pricing, &records)
        };
        let fallback_view = match &fallback {
            Some(fallback) => {
                let mut view = json!({"target": fallback});
                let gained = gain(&rules(&step_a), &rules(&step_b));
                if let Value::Object(gained) = gained {
                    for (key, value) in gained {
                        view[&key] = value;
                    }
                }
                view
            }
            None => Value::Null,
        };
        Ok(json!({
            "before": before, "matched": matched, "undecided": lefts,
            "fallback": fallback_view, "floor": gain(&rules(&step_b), &rules(&step_c)),
            "after": after, "mappings": mappings
        }))
    }

    pub fn set_price(&mut self, entry: &Value, remove: bool) -> Result<Value, String> {
        if !entry.is_object() {
            return Err("PRICE_SETTING_INVALID".to_owned());
        }
        let mut checked = entry.clone();
        if remove {
            checked["inputUncached"] = json!(0);
            checked["output"] = json!(0);
            checked["cacheRead"] = Value::Null;
            checked["cacheWrite"] = Value::Null;
        }
        let value = validate(&checked)?;
        let provider = value["provider"].as_str().ok_or("PRICE_SETTING_INVALID")?;
        let model = value["model"].as_str().ok_or("PRICE_SETTING_INVALID")?;
        let key = format!("{provider}/{model}");
        let mut next = self.overrides.as_object().cloned().unwrap_or_default();
        if remove {
            next.remove(&key);
        } else {
            next.insert(key, value["rates"].clone());
        }
        let next = Value::Object(next);
        valuation::check_price_references(&self.billing, (&self.overrides, &self.model_catalog), (&next, &self.model_catalog))?;
        atomic(Path::new(&path::join(&[&self.dir, "pricing.json"])), &next, false).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.overrides = next;
        self.snapshot_cache = None;
        self.workbench_cache = None;
        self.pricing(None)
    }

    /// Price-only refresh while the host has released its statistics ledger.
    pub fn install_catalog_in_directory(dir: &Path, value: &Value) -> Result<Value, String> {
        let billing = load(&dir.join("billing.json"), default_billing(), None, false)?;
        let overrides = load(&dir.join("pricing.json"), json!({}), None, false)?;
        let saved = load(&dir.join("model-pricing.json"), Value::Null, None, false)?;
        let previous = if saved.is_null() {
            runtime_catalog::verify(&runtime_catalog::embedded())?
        } else {
            runtime_catalog::verify(&saved)
                .or_else(|_| runtime_catalog::verify(&runtime_catalog::embedded()))?
        };
        if value["models"].as_object().map_or(0, Map::len) * 2 < previous["models"].as_object().map_or(0, Map::len) {
            return Err("PRICE_DOWNLOAD_INCOMPLETE".to_owned());
        }
        let previous_models = runtime_catalog::merged(Some(&previous));
        let (verified, _) = checked_catalog(&billing, &overrides, &previous_models, value)?;
        atomic(&dir.join("model-pricing.json"), &verified, false).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(json!({
            "enabled": billing["autoSync"] == true,
            "lastSuccess": verified["obtainedAt"],
            "builtInAt": verified["obtainedAt"],
            "modelCount": verified["models"].as_object().map_or(0, Map::len)
        }))
    }

    pub fn install_catalog(&mut self, value: &Value) -> Result<(), String> {
        let (verified, models) = checked_catalog(&self.billing, &self.overrides, &self.model_catalog, value)?;
        let hash = runtime_catalog::hash(&models);
        atomic(Path::new(&path::join(&[&self.dir, "model-pricing.json"])), &verified, false).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.remote_catalog = Some(verified);
        self.downloaded_catalog = true;
        self.model_catalog = models;
        self.model_catalog_hash = hash;
        self.snapshot_cache = None;
        self.workbench_cache = None;
        Ok(())
    }

    pub fn validate_billing(&self, value: &Value, allow_missing: bool) -> Result<Value, String> {
        valuation::validate_billing(value, &self.overrides, &self.model_catalog, &self.catalog(), allow_missing)
    }

    pub fn set_billing(&mut self, value: &Value) -> Result<Value, String> {
        let next = self.validate_billing(value, false)?;
        atomic(Path::new(&path::join(&[&self.dir, "billing.json"])), &next, false).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.billing = next;
        self.snapshot_cache = None;
        self.workbench_cache = None;
        self.pricing(None)
    }

    pub fn resume(&self, key: &str) -> Option<String> {
        let meta = self.state["sessions"].get(key)?;
        resume_command(meta.get("agent").and_then(|v| v.as_str()).unwrap_or(""), Some(meta))
    }

    pub fn directory(&self, key: &str) -> Option<String> {
        self.state["sessions"].get(key).and_then(|meta| meta.get("cwd")).and_then(|v| v.as_str()).filter(|c| !c.is_empty()).map(|s| s.to_string())
    }

    pub fn clear(&mut self) -> Result<(), String> {
        let mut next = self.state.as_object().cloned().unwrap_or_default();
        next.insert("records".into(), json!({}));
        next.insert("duplicateIds".into(), json!({}));
        next.insert("sessions".into(), json!({}));
        next.insert("statuses".into(), json!({}));
        next.insert("sequence".into(), json!(self.state["sequence"].as_i64().unwrap_or(0) + 1));
        next.insert("updatedAt".into(), Value::Null);
        if let Some(Value::Object(custom)) = self.state.get("customSources") {
            let cleared: Map<String, Value> = custom
                .iter()
                .map(|(id, source)| {
                    let mut next = source.as_object().cloned().unwrap_or_default();
                    next.insert("files".into(), json!({}));
                    next.insert("previous".into(), Value::Null);
                    (id.clone(), Value::Object(next))
                })
                .collect();
            next.insert("customSources".into(), Value::Object(cleared));
        }
        let next = Value::Object(next);
        atomic(Path::new(&path::join(&[&self.dir, "statistics.json"])), &next, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.state = next;
        self.snapshot_cache = None;
        self.workbench_cache = None;
        self.persisted_digest = None;
        Ok(())
    }
}

pub fn empty_scan() -> Scan {
    sources().into_iter().map(|agent| (agent, Default::default())).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyUsageImportReport {
    pub imported_records: usize,
    pub skipped_records: usize,
    pub merged_files: Vec<String>,
}

fn ensure_ordinary_legacy_path(path: &Path, expect_dir: bool) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "LEGACY_USAGE_MISSING".to_owned()
        } else {
            "LEGACY_USAGE_UNREADABLE".to_owned()
        }
    })?;
    if meta.file_type().is_symlink() {
        return Err("LEGACY_USAGE_LINK_REJECTED".to_owned());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("LEGACY_USAGE_LINK_REJECTED".to_owned());
        }
    }
    if expect_dir && !meta.is_dir() {
        return Err("LEGACY_USAGE_INVALID".to_owned());
    }
    if !expect_dir && !meta.is_file() {
        return Err("LEGACY_USAGE_INVALID".to_owned());
    }
    Ok(())
}

fn read_legacy_json(dir: &Path, name: &str, max_bytes: u64) -> Result<Option<Value>, String> {
    let file = dir.join(name);
    match ensure_ordinary_legacy_path(&file, false) {
        Ok(()) => {}
        Err(code) if code == "LEGACY_USAGE_MISSING" => return Ok(None),
        Err(code) => return Err(code),
    }
    let handle = File::open(&file).map_err(|_| "LEGACY_USAGE_UNREADABLE".to_owned())?;
    let mut bytes = Vec::new();
    handle
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| "LEGACY_USAGE_UNREADABLE".to_owned())?;
    if bytes.len() as u64 > max_bytes {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<Value>(&bytes).ok())
}

fn merge_json_objects(base: &Value, extra: &Value, base_wins: bool) -> Map<String, Value> {
    let mut merged = Map::new();
    let base_map = base.as_object();
    let extra_map = extra.as_object();
    if base_wins {
        if let Some(m) = extra_map {
            for (k, v) in m {
                merged.insert(k.clone(), v.clone());
            }
        }
        if let Some(m) = base_map {
            for (k, v) in m {
                merged.insert(k.clone(), v.clone());
            }
        }
    } else {
        if let Some(m) = base_map {
            for (k, v) in m {
                merged.insert(k.clone(), v.clone());
            }
        }
        if let Some(m) = extra_map {
            for (k, v) in m {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    merged
}

pub fn import_legacy_usage_dir(target_dir: &Path, source_dir: &Path) -> Result<LegacyUsageImportReport, String> {
    ensure_ordinary_legacy_path(source_dir, true)?;
    let src_canon = std::fs::canonicalize(source_dir).map_err(|_| "LEGACY_USAGE_UNREADABLE".to_owned())?;
    if target_dir.exists() {
        ensure_ordinary_legacy_path(target_dir, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let tgt_canon = std::fs::canonicalize(target_dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        if src_canon == tgt_canon || src_canon.starts_with(&tgt_canon) || tgt_canon.starts_with(&src_canon) {
            return Err("SOURCE_PRODUCT_OVERLAP".to_owned());
        }
    }
    let src_stats_path = source_dir.join("statistics.json");
    ensure_ordinary_legacy_path(&src_stats_path, false)?;
    let mut src_stats = load(&src_stats_path, Value::Null, None, true).map_err(|_| "LEGACY_USAGE_INVALID".to_owned())?;
    if !valid_state(&src_stats) {
        return Err("LEGACY_USAGE_INVALID".to_owned());
    }
    if src_stats.get("duplicateIds").map(|v| v.is_null()).unwrap_or(true) {
        src_stats["duplicateIds"] = json!({});
    }
    if src_stats.get("sessions").map(|v| v.is_null()).unwrap_or(true) {
        src_stats["sessions"] = json!({});
    }

    std::fs::create_dir_all(target_dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    let tgt_stats_path = target_dir.join("statistics.json");
    let tgt_stats = if tgt_stats_path.exists() {
        let loaded = load(&tgt_stats_path, Value::Null, None, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        if valid_state(&loaded) { Some(loaded) } else { None }
    } else {
        None
    };

    let src_records = src_stats["records"].as_object().cloned().unwrap_or_default();
    let src_salt = src_stats["salt"].as_str().unwrap_or("").to_owned();
    let tgt_salt = tgt_stats.as_ref().and_then(|s| s["salt"].as_str()).unwrap_or("").to_owned();
    let tgt_records_len = tgt_stats
        .as_ref()
        .and_then(|s| s["records"].as_object())
        .map(Map::len)
        .unwrap_or(0);

    let (mut imported_records, mut skipped_records) = (0usize, 0usize);
    let mut next_state = match tgt_stats {
        None => {
            let mut next = src_stats.clone();
            next["sequence"] = json!(src_stats["sequence"].as_i64().unwrap_or(0) + 1);
            imported_records = src_records.len();
            next
        }
        Some(existing) if tgt_records_len == 0 => {
            let mut next = src_stats.clone();
            if let Some(existing_device) = existing.get("deviceId").filter(|v| truthy(Some(v))) {
                next["deviceId"] = existing_device.clone();
            }
            let tgt_seq = existing["sequence"].as_i64().unwrap_or(0);
            let src_seq = src_stats["sequence"].as_i64().unwrap_or(0);
            next["sequence"] = json!(tgt_seq.max(src_seq) + 1);
            imported_records = src_records.len();
            next
        }
        Some(mut existing) if !src_salt.is_empty() && src_salt == tgt_salt => {
            if existing.get("duplicateIds").map(|v| v.is_null()).unwrap_or(true) {
                existing["duplicateIds"] = json!({});
            }
            if existing.get("sessions").map(|v| v.is_null()).unwrap_or(true) {
                existing["sessions"] = json!({});
            }
            let mut records_map = existing["records"].as_object().cloned().unwrap_or_default();
            for (id, src_record) in &src_records {
                match records_map.get(id).cloned() {
                    None => {
                        records_map.insert(id.clone(), src_record.clone());
                        imported_records += 1;
                    }
                    Some(old_record) => {
                        let choice = select_usage_snapshot(Some(&old_record), src_record);
                        let chosen = if stringify(&choice.record) == stringify(&old_record) {
                            skipped_records += 1;
                            old_record
                        } else {
                            imported_records += 1;
                            keep_identity(&old_record, &choice.record)
                        };
                        records_map.insert(id.clone(), chosen);
                    }
                }
            }
            existing["records"] = Value::Object(records_map);
            let dups = merge_json_objects(&existing["duplicateIds"], &src_stats["duplicateIds"], true);
            existing["duplicateIds"] = Value::Object(dups);
            let sessions = merge_json_objects(&existing["sessions"], &src_stats["sessions"], true);
            existing["sessions"] = Value::Object(sessions);
            let statuses = merge_json_objects(&existing["statuses"], &src_stats["statuses"], true);
            existing["statuses"] = Value::Object(statuses);
            let custom = merge_json_objects(
                existing.get("customSources").unwrap_or(&Value::Null),
                src_stats.get("customSources").unwrap_or(&Value::Null),
                true,
            );
            if !custom.is_empty() {
                existing["customSources"] = Value::Object(custom);
            }
            let tgt_seq = existing["sequence"].as_i64().unwrap_or(0);
            let src_seq = src_stats["sequence"].as_i64().unwrap_or(0);
            existing["sequence"] = json!(tgt_seq.max(src_seq) + 1);
            existing
        }
        Some(existing) => {
            // Different salts: preserve existing target ledger in backups/, adopt legacy
            // Electron salt & historical archive so subsequent disk scans match IDs
            // without double-counting on-disk records.
            let existing_seq = existing["sequence"].as_i64().unwrap_or(0);
            let backup = target_dir
                .join("backups")
                .join(format!("statistics-before-legacy-import-{existing_seq}.json"));
            let _ = atomic(&backup, &existing, true);
            let mut next = src_stats.clone();
            if let Some(existing_device) = existing.get("deviceId").filter(|v| truthy(Some(v))) {
                next["deviceId"] = existing_device.clone();
            }
            let src_seq = src_stats["sequence"].as_i64().unwrap_or(0);
            next["sequence"] = json!(existing_seq.max(src_seq) + 1);
            imported_records = src_records.len();
            next
        }
    };

    reconcile(&mut next_state, &mut |_| {}, &crate::policy::labels());
    atomic(&tgt_stats_path, &next_state, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    let mut merged_files = vec!["statistics.json".to_owned()];

    if let Some(src_pricing) = read_legacy_json(source_dir, "pricing.json", 4 * 1024 * 1024)? {
        if src_pricing.is_object() {
            let tgt_pricing = load(&target_dir.join("pricing.json"), json!({}), None, false).unwrap_or_else(|_| json!({}));
            let merged = Value::Object(merge_json_objects(&tgt_pricing, &src_pricing, true));
            if atomic(&target_dir.join("pricing.json"), &merged, false).is_ok() {
                merged_files.push("pricing.json".to_owned());
            }
        }
    }

    if let Some(src_billing) = read_legacy_json(source_dir, "billing.json", 4 * 1024 * 1024)? {
        if src_billing.is_object() {
            let tgt_billing_path = target_dir.join("billing.json");
            let mut tgt_billing = load(&tgt_billing_path, default_billing(), None, false).unwrap_or_else(|_| default_billing());
            if let Some(obj) = tgt_billing.as_object_mut() {
                let merged_mappings = merge_json_objects(
                    obj.get("mappings").unwrap_or(&Value::Null),
                    src_billing.get("mappings").unwrap_or(&Value::Null),
                    true,
                );
                let merged_defaults = merge_json_objects(
                    obj.get("defaults").unwrap_or(&Value::Null),
                    src_billing.get("defaults").unwrap_or(&Value::Null),
                    true,
                );
                obj.insert("mappings".into(), Value::Object(merged_mappings));
                obj.insert("defaults".into(), Value::Object(merged_defaults));
                if !truthy(obj.get("fallback")) && truthy(src_billing.get("fallback")) {
                    obj.insert("fallback".into(), src_billing["fallback"].clone());
                }
                if obj.get("partialLowerBound").is_none() && src_billing.get("partialLowerBound") == Some(&json!(true)) {
                    obj.insert("partialLowerBound".into(), json!(true));
                }
            }
            if atomic(&tgt_billing_path, &tgt_billing, false).is_ok() {
                merged_files.push("billing.json".to_owned());
            }
        }
    }

    if let Some(src_catalog) = read_legacy_json(source_dir, "model-pricing.json", 16 * 1024 * 1024)? {
        if let Ok(verified) = runtime_catalog::verify(&src_catalog) {
            let tgt_path = target_dir.join("model-pricing.json");
            let tgt_catalog = load(&tgt_path, Value::Null, None, false).unwrap_or(Value::Null);
            let src_at = verified.get("obtainedAt").and_then(|v| v.as_str()).and_then(crate::time::parse_iso).unwrap_or(0);
            let tgt_at = tgt_catalog.get("obtainedAt").and_then(|v| v.as_str()).and_then(crate::time::parse_iso).unwrap_or(-1);
            if tgt_catalog.is_null() || src_at > tgt_at {
                if atomic(&tgt_path, &verified, false).is_ok() {
                    merged_files.push("model-pricing.json".to_owned());
                }
            }
        }
    }

    if let Some(src_labels) = read_legacy_json(source_dir, "session-labels.json", 8 * 1024 * 1024)? {
        if src_labels.get("schemaVersion").and_then(|v| v.as_str()) == Some("SessionLabelsV1") {
            let tgt_path = target_dir.join("session-labels.json");
            let tgt_labels = load(&tgt_path, json!({"schemaVersion": "SessionLabelsV1", "labels": {}}), None, false)
                .unwrap_or_else(|_| json!({"schemaVersion": "SessionLabelsV1", "labels": {}}));
            let mut merged = merge_json_objects(
                tgt_labels.get("labels").unwrap_or(&Value::Null),
                src_labels.get("labels").unwrap_or(&Value::Null),
                true,
            );
            while merged.len() > 10_000 {
                if let Some(last) = merged.keys().last().cloned() {
                    merged.shift_remove(&last);
                } else {
                    break;
                }
            }
            let next = json!({"schemaVersion": "SessionLabelsV1", "labels": merged});
            if atomic(&tgt_path, &next, false).is_ok() {
                merged_files.push("session-labels.json".to_owned());
            }
        }
    }

    for name in ["preferences.json", "workbench.json"] {
        let tgt_file = target_dir.join(name);
        if !tgt_file.exists() {
            if let Some(src_val) = read_legacy_json(source_dir, name, 2 * 1024 * 1024)? {
                if src_val.is_object() && atomic(&tgt_file, &src_val, false).is_ok() {
                    merged_files.push(name.to_owned());
                }
            }
        }
    }

    Ok(LegacyUsageImportReport {
        imported_records,
        skipped_records,
        merged_files,
    })
}

fn round_tps(tokens: f64, span_ms: f64) -> f64 {
    let rate = tokens / (span_ms / 1000.0);
    if rate >= 1.0 {
        rate.round()
    } else {
        (rate * 1000.0).round() / 1000.0
    }
}

fn compute_request_tps(
    output: Option<f64>,
    dur: Option<f64>,
    ft: Option<f64>,
    conflict: bool,
) -> (Option<f64>, Option<f64>) {
    let out_f = output.filter(|n| !conflict && n.is_finite() && *n >= 100.0);
    let decode_tps = match (out_f, dur, ft) {
        (Some(o), Some(d), Some(f)) if d - f >= 1000.0 => Some(round_tps(o, d - f)),
        _ => None,
    };
    let e2e_tps = match (out_f, dur) {
        (Some(o), Some(d)) if d >= 1000.0 => Some(round_tps(o, d)),
        _ => None,
    };
    (decode_tps, e2e_tps)
}

#[cfg(test)]
mod request_speed_tests {
    use super::{compute_request_tps, Store};
    use serde_json::json;

    #[test]
    fn sub_second_decode_bursts_are_excluded_while_e2e_and_full_decode_remain() {
        // Tool-call-only burst: 9,072 tokens over 169ms decode span (53,680 tok/s artifact)
        let (decode, e2e) = compute_request_tps(Some(9072.0), Some(3169.0), Some(3000.0), false);
        assert_eq!(decode, None, "sub-second decode span (<1000ms) must not emit decodeTps");
        assert_eq!(e2e, Some(2863.0));

        // Exact 999ms / 1000ms boundaries
        assert_eq!(compute_request_tps(Some(200.0), Some(999.0), None, false), (None, None));
        assert_eq!(compute_request_tps(Some(200.0), Some(1999.0), Some(1000.0), false), (None, Some(100.0)));
        assert_eq!(compute_request_tps(Some(200.0), Some(2000.0), Some(1000.0), false), (Some(200.0), Some(100.0)));

        // Slow valid requests (< 1 tok/s) keep positive fractional rate rather than rounding to 0
        assert_eq!(compute_request_tps(Some(100.0), Some(300_000.0), None, false), (None, Some(0.333)));
        assert_eq!(compute_request_tps(Some(100.0), Some(3_600_000.0), None, false), (None, Some(0.028)));

        // Conflicting or tiny output emits neither
        assert_eq!(compute_request_tps(Some(500.0), Some(5000.0), Some(1000.0), true), (None, None));
        assert_eq!(compute_request_tps(Some(99.0), Some(5000.0), Some(1000.0), false), (None, None));
    }

    #[test]
    fn store_request_logs_end_to_end_enforces_integer_timings_1s_decode_and_slow_rates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::new(dir.path().to_str().expect("utf8 path"), &json!({})).expect("store");
        let base_ts = "2026-11-28T10:00:00Z";
        store.state["records"] = json!({
            "burst": {
                "id": "burst", "timestamp": base_ts, "agent": "antigravity", "provider": "google",
                "model": "gemini-4", "entry": "desktop", "totalTokens": 9100, "output": 9072,
                "durationMs": 3169, "firstTokenMs": 3000, "quality": "measured"
            },
            "slow": {
                "id": "slow", "timestamp": "2026-11-28T10:01:00Z", "agent": "claude", "provider": "anthropic",
                "model": "claude-sonnet", "entry": "cli", "totalTokens": 500, "output": 100,
                "durationMs": 300000, "quality": "measured"
            },
            "fractional": {
                "id": "fractional", "timestamp": "2026-11-28T10:02:00Z", "agent": "codex", "provider": "openai",
                "model": "gpt-5", "entry": "cli", "totalTokens": 500, "output": 200,
                "durationMs": 2500.5, "firstTokenMs": 500, "quality": "measured"
            },
            "normal": {
                "id": "normal", "timestamp": "2026-11-28T10:03:00Z", "agent": "codex", "provider": "openai",
                "model": "gpt-5", "entry": "cli", "totalTokens": 500, "output": 200,
                "durationMs": 2000, "firstTokenMs": 1000, "quality": "measured"
            }
        });
        let page = store.request_logs(&json!({ "period": "all", "page": 1, "pageSize": 20 })).expect("logs");
        let rows = page["rows"].as_array().expect("rows");
        let by_id = |id: &str| rows.iter().find(|r| r["id"] == id).expect("row");

        assert_eq!(by_id("burst")["decodeTps"], json!(null));
        assert_eq!(by_id("burst")["e2eTps"], json!(2863.0));
        assert_eq!(by_id("slow")["firstTokenMs"], json!(null));
        assert_eq!(by_id("slow")["decodeTps"], json!(null));
        assert_eq!(by_id("slow")["e2eTps"], json!(0.333));
        assert_eq!(by_id("fractional")["durationMs"], json!(null));
        assert_eq!(by_id("fractional")["e2eTps"], json!(null));
        assert_eq!(by_id("normal")["decodeTps"], json!(200.0));
        assert_eq!(by_id("normal")["e2eTps"], json!(100.0));
    }
}
