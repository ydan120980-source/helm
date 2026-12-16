// The ledger owner: startup recovery, SQLite-backed collection transactions,
// cached/incremental snapshot projection, indexed request-log & pricing queries,
// and workbench views.
use crate::agent_catalog;
use crate::aggregate::BucketAcc;
use crate::batch1_sources::copilot_intervals;
use crate::js_json::{stringify, write_statistics};
use crate::jsonl_adapter::valid_saved;
use crate::ledger_db::{
    delete_record_tx, remove_duplicate_tx, set_duplicate_tx, set_meta_tx, upsert_record_tx,
    upsert_record_tx_with_raw, upsert_session_tx, upsert_status_tx, CompactRecord, LedgerDb,
    DB_FILE, LEGACY_JSON_FILE,
};
use crate::ledger_view::reconcile;
use crate::model_aliases;
use crate::normalize::parse_ts_ms;
use crate::operation_metrics::OperationMetrics;
use crate::pathx as path;
use crate::policy::{local_path, sources};
use crate::pricing::{self, evaluate, is_identifier, validate, Eval, FIELDS};
use crate::pricing_labels::FIXABLE;
use crate::runtime_catalog;
use crate::sessions::resume_command;
use crate::source_scope as scope;
use crate::sources::Scan;
use crate::store_io::{atomic, load, quarantine_file, Recovery};
use crate::time::{iso_from_ms, now_ms};
use crate::usage_math::{local_day, local_day_range_ms};
use crate::usage_projection::{assemble_snapshot, semantics, Calendar};
use crate::usage_snapshot::{keep_identity, select_usage_snapshot, CONFLICT};
use crate::valuation::{self, Pricing};
use crate::workbench;
use indexmap::IndexMap;
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

fn truthy(value: Option<&Value>) -> bool {
    value.map(crate::normalize::truthy).unwrap_or(false)
}

pub(crate) fn uuid_v4() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn fresh_state() -> Value {
    let salt: String = rand::random::<[u8; 32]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    json!({
        "version": 1,
        "deviceId": uuid_v4(),
        "salt": salt,
        "sequence": 0,
        "updatedAt": null,
        "records": {},
        "duplicateIds": {},
        "sessions": {},
        "statuses": {}
    })
}

fn valid_state(state: &Value) -> bool {
    state.get("version").and_then(|v| v.as_i64()) == Some(1)
        && state
            .get("deviceId")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false)
        && state.get("salt").map(|v| v.is_string()).unwrap_or(false)
        && state.get("records").map(|v| v.is_object()).unwrap_or(false)
        && state.get("statuses").map(|v| v.is_object()).unwrap_or(false)
        && state
            .get("sequence")
            .and_then(|v| v.as_i64())
            .map(|s| s.abs() <= 9_007_199_254_740_991)
            .unwrap_or(false)
        && valid_saved(state.get("customSources"))
}

fn recovery_value(recovery: &Recovery) -> Value {
    json!({"file": recovery.file, "quarantined": recovery.quarantined, "code": recovery.code})
}

fn sha256_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[path = "codex_maintenance.rs"]
mod maintenance;
pub use maintenance::CodexMaintenance;

fn default_billing() -> Value {
    json!({"autoSync": true, "defaults": {}, "mappings": {}})
}

fn checked_catalog(
    billing: &Value,
    overrides: &Value,
    previous: &Value,
    catalog: &Value,
) -> Result<(Value, Value), String> {
    let verified = runtime_catalog::verify(catalog)?;
    let models = runtime_catalog::merged(Some(&verified));
    valuation::check_price_references(billing, (overrides, previous), (overrides, &models))?;
    Ok((verified, models))
}

fn durable_status_signature(status: Option<&Value>) -> String {
    let Some(obj) = status.and_then(Value::as_object) else {
        return String::new();
    };
    let mut durable = obj.clone();
    durable.remove("lastAttempt");
    durable.remove("lastSuccess");
    durable.remove("durationMs");
    stringify(&Value::Object(durable))
}

fn is_stale_workbuddy_pair(old: &Value, record: &Value) -> bool {
    !truthy(record.get("usageConflict"))
        && old.get("agent").and_then(Value::as_str) == Some("workbuddy")
        && old.get("totalTokens") == record.get("totalTokens")
        && (truthy(old.get("usageConflict"))
            || old.get("quality").and_then(Value::as_str) == Some("invalid-reasoning")
            || (old.get("cacheRead").and_then(Value::as_i64) == Some(0)
                && record
                    .get("cacheRead")
                    .and_then(Value::as_i64)
                    .is_some_and(|c| c > 0)
                && old.get("inputUncached").and_then(Value::as_i64)
                    == record
                        .get("inputUncached")
                        .and_then(Value::as_i64)
                        .and_then(|iu| {
                            record
                                .get("cacheRead")
                                .and_then(Value::as_i64)
                                .map(|cr| iu + cr)
                        })))
}

#[derive(Clone)]
struct DirtyBucket {
    ts_ms: Option<i64>,
    agent: String,
    entry: String,
    provider: String,
    model: String,
}

impl DirtyBucket {
    fn from_value(record: &Value) -> Self {
        Self {
            ts_ms: parse_ts_ms(record.get("timestamp")),
            agent: record
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            entry: record
                .get("entry")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            provider: record
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            model: record
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        }
    }
}

pub struct Store {
    pub dir: String,
    pub recovered: Vec<Recovery>,
    /// Lightweight ledger metadata (`version`, `deviceId`, `salt`, `sequence`, `updatedAt`,
    /// `statuses`, `customSources`). Records, duplicates and sessions live in `db` (`statistics.db`).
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
    overrides_hash: String,
    billing_hash: String,
    db: LedgerDb,
    next_seq_order: i64,
    metrics: OperationMetrics,
    snapshot_cache: Option<Value>,
    selected_snapshot_cache: Option<(String, Arc<Value>, [u8; 32])>,
    projection_basis: Option<(i64, String, String, String)>,
    projection_calendar: Option<Calendar>,
    pricing_core: Option<(String, Pricing)>,
}

#[derive(Clone)]
pub struct WorkbenchCache {
    snapshot_key: String,
    settings: String,
    scope: String,
    views: Map<String, Value>,
}

fn refresh_interval_ms(value: &Value) -> Option<u64> {
    let value = value.as_f64()?;
    [0, 5_000, 15_000, 30_000, 60_000, 300_000]
        .into_iter()
        .find(|&interval| value == interval as f64)
}

impl Store {
    pub fn new(dir: &str, defaults: &Value) -> Result<Store, String> {
        let mut recovered = Vec::new();
        Self::check_roots_for_dir(dir, defaults)?;

        let saved = load(
            Path::new(&path::join(&[dir, "preferences.json"])),
            json!({"enabled": true}),
            Some(&mut recovered),
            false,
        )?;
        let saved = if saved.is_object() {
            saved
        } else {
            json!({"enabled": true})
        };
        let saved_roots = saved.get("roots").cloned();
        let saved_scope = saved.get("sources").cloned();
        let mut settings_map = saved.as_object().cloned().unwrap_or_default();
        settings_map.remove("roots");
        settings_map.remove("sources");
        let sources_scope = scope::sanitize(saved_scope.as_ref())
            .or_else(|| scope::migrate(saved_roots.as_ref(), defaults))
            .unwrap_or_else(scope::empty);
        settings_map.insert("sources".into(), sources_scope);
        let settings = Value::Object(settings_map);
        Self::check_roots_for_dir(dir, &scope::effective(&settings["sources"], defaults))?;

        let validation = load(
            Path::new(&path::join(&[dir, "validation.json"])),
            json!({}),
            Some(&mut recovered),
            false,
        )?;
        let overrides = load(
            Path::new(&path::join(&[dir, "pricing.json"])),
            json!({}),
            Some(&mut recovered),
            false,
        )?;
        let billing = load(
            Path::new(&path::join(&[dir, "billing.json"])),
            default_billing(),
            Some(&mut recovered),
            false,
        )?;
        let workbench_file = path::join(&[dir, "workbench.json"]);
        let loaded_wb = load(
            Path::new(&workbench_file),
            workbench::empty_settings(),
            Some(&mut recovered),
            false,
        )?;
        let workbench_settings = match workbench::settings(&loaded_wb) {
            Ok(settings) => settings,
            Err(_) => {
                let recovery = quarantine_file(Path::new(&workbench_file), "LOCAL_STORAGE_INVALID");
                let quarantined = recovery.quarantined.is_some();
                recovered.push(recovery);
                if !quarantined {
                    return Err("LOCAL_STORAGE_INVALID".to_string());
                }
                workbench::empty_settings()
            }
        };
        let saved_catalog = load(
            Path::new(&path::join(&[dir, "model-pricing.json"])),
            Value::Null,
            Some(&mut recovered),
            false,
        )?;
        let (remote_catalog, downloaded_catalog, model_catalog, model_catalog_hash) =
            if truthy(Some(&saved_catalog)) {
                match runtime_catalog::verify(&saved_catalog) {
                    Ok(remote) => {
                        let merged = runtime_catalog::merged(Some(&remote));
                        let hash = runtime_catalog::hash(&merged);
                        (Some(remote), true, merged, hash)
                    }
                    Err(_) => {
                        let bundle = runtime_catalog::embedded_bundle();
                        (
                            Some(bundle.verified.clone()),
                            false,
                            bundle.merged.clone(),
                            bundle.merged_hash.clone(),
                        )
                    }
                }
            } else {
                let bundle = runtime_catalog::embedded_bundle();
                (
                    Some(bundle.verified.clone()),
                    false,
                    bundle.merged.clone(),
                    bundle.merged_hash.clone(),
                )
            };
        let overrides_hash = sha256_text(&stringify(&overrides));
        let billing_hash = sha256_text(&stringify(&billing));

        // Open existing SQLite ledger, migrate legacy statistics.json via streaming,
        // or initialize a fresh SQLite ledger atomically.
        let dir_path = Path::new(dir);
        let (db, meta) = if let Some(pair) = LedgerDb::open_existing(dir_path, &mut recovered)? {
            pair
        } else if let Some(pair) = LedgerDb::migrate_from_json(dir_path, &mut recovered)? {
            pair
        } else {
            LedgerDb::create_fresh(dir_path, &fresh_state())?
        };

        Ok(Store {
            dir: dir.to_string(),
            recovered,
            state: meta.state,
            defaults: defaults.clone(),
            settings,
            validation,
            overrides,
            billing,
            workbench_settings,
            workbench_cache: None,
            remote_catalog,
            downloaded_catalog,
            model_catalog,
            model_catalog_hash,
            persisted_digest: None,
            overrides_hash,
            billing_hash,
            db,
            next_seq_order: meta.next_seq_order,
            metrics: OperationMetrics::new(
                &["clone", "digest", "persist", "projection"],
                &[
                    "snapshotHit",
                    "initial",
                    "ledger",
                    "timezone",
                    "day",
                    "invalidated",
                ],
            ),
            snapshot_cache: None,
            selected_snapshot_cache: None,
            projection_basis: None,
            projection_calendar: None,
            pricing_core: None,
        })
    }

    pub(crate) fn invalidate_snapshot_caches(&mut self) {
        self.snapshot_cache = None;
        self.selected_snapshot_cache = None;
        self.projection_basis = None;
        self.workbench_cache = None;
    }

    pub fn db(&self) -> &LedgerDb {
        &self.db
    }

    pub fn db_mut(&mut self) -> &mut LedgerDb {
        &mut self.db
    }

    pub fn record_count(&self) -> usize {
        self.db.active_record_count()
    }

    pub fn session_count(&self) -> usize {
        self.db.session_count()
    }

    pub fn has_session(&self, key: &str) -> bool {
        self.db.has_session(key)
    }

    pub fn get_session(&self, key: &str) -> Option<Value> {
        self.db.get_session(key)
    }

    /// Replaces records, duplicateIds, sessions, statuses, sequence or customSources in the
    /// SQLite ledger (intended for synthetic test fixtures that previously assigned `store.state`).
    pub fn replace_state_for_test(&mut self, patch: &Value) -> Result<(), String> {
        let mut full = self.db.export_full_state_value(&self.state);
        if let (Some(target), Some(obj)) = (full.as_object_mut(), patch.as_object()) {
            for (k, v) in obj {
                target.insert(k.clone(), v.clone());
            }
        }
        self.next_seq_order = self.db.replace_all_from_state(&full)?;
        let reloaded = self.db.reload_meta()?;
        self.state = reloaded.state;
        self.invalidate_snapshot_caches();
        Ok(())
    }

    fn check_roots_for_dir(dir: &str, selected: &Value) -> Result<(), String> {
        let own = local_path(dir)?.to_lowercase();
        if let Some(lists) = selected.as_object() {
            for list in lists.values() {
                if let Some(items) = list.as_array() {
                    for source in items.iter().filter_map(|v| v.as_str()) {
                        let normalized = local_path(source)?.to_lowercase();
                        if normalized == own
                            || normalized.starts_with(&format!("{own}\\"))
                            || own.starts_with(&format!("{normalized}\\"))
                        {
                            return Err("SOURCE_PRODUCT_OVERLAP".to_string());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn check_roots(&self, selected: &Value) -> Result<(), String> {
        Self::check_roots_for_dir(&self.dir, selected)
    }

    fn price_basis_key(&self) -> String {
        let remote_at = self
            .remote_catalog
            .as_ref()
            .and_then(|r| r.get("obtainedAt"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let catalog_rev = agent_catalog::revision(&self.catalog());
        format!(
            "{}\0{}\0{}\0{}\0{}\0{}",
            self.model_catalog_hash,
            self.overrides_hash,
            self.billing_hash,
            self.downloaded_catalog,
            remote_at,
            catalog_rev
        )
    }

    fn sync_live_snapshot_fields(&self, snapshot: &mut Value) {
        let recovered: Vec<Value> = self.recovered.iter().map(recovery_value).collect();
        snapshot["recovered"] = json!(recovered);
        let source_catalog = self.catalog();
        let sources_val: Vec<Value> = source_catalog
            .as_object()
            .map(|catalog| {
                catalog
                    .keys()
                    .map(|agent| {
                        self.state["statuses"].get(agent).cloned().unwrap_or_else(|| {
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
        snapshot["sources"] = json!(sources_val);
    }

    pub fn catalog(&self) -> Value {
        agent_catalog::catalog(&self.state)
    }

    pub fn workbench(&mut self, selection: &Value) -> Result<Value, String> {
        let value = workbench::request(selection)?;
        let snapshot = self.snapshot()?;
        let key = stringify(&value);
        let snapshot_key = format!(
            "{}\0{}\0{}\0{}\0{}",
            snapshot["sequence"].as_i64().unwrap_or(0),
            snapshot["timezone"].as_str().unwrap_or(""),
            snapshot["today"].as_str().unwrap_or(""),
            self.price_basis_key(),
            stringify(&snapshot["sources"])
        );
        let settings_key = stringify(&self.workbench_settings);
        let scope_key = stringify(&self.settings["sources"]);
        let stale = self
            .workbench_cache
            .as_ref()
            .map(|c| {
                c.snapshot_key != snapshot_key || c.settings != settings_key || c.scope != scope_key
            })
            .unwrap_or(true);
        if stale {
            self.workbench_cache = Some(WorkbenchCache {
                snapshot_key,
                settings: settings_key,
                scope: scope_key,
                views: Map::new(),
            });
        }
        let mut cache = self
            .workbench_cache
            .take()
            .ok_or("WORKBENCH_SCOPE_INVALID")?;
        if !cache.views.contains_key(&key) {
            if cache.views.len() >= 8 {
                cache.views.clear();
            }
            let calendar = self
                .projection_calendar
                .clone()
                .filter(|c| c.timezone() == snapshot["timezone"].as_str().unwrap_or(""));
            let estimator = self.current_pricing();
            let catalog = self.catalog();
            let disabled_sources = self.settings["sources"]["disabled"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let session_cwds = self.db.session_cwd_map()?;
            let salt = self.state["salt"].as_str().unwrap_or("");
            let ctx = workbench::CompactBuildContext {
                settings: &self.workbench_settings,
                catalog,
                estimator,
                db: &self.db,
                session_cwds: &session_cwds,
                salt,
                custom_sources: self.state.get("customSources"),
                disabled_sources,
            };
            let view = match workbench::build_compact(ctx, &value, &snapshot, calendar.as_ref()) {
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
        let next = workbench::change(&current, &salt, value, |selection| {
            self.workbench(selection)
        })?;
        let file = path::join(&[&self.dir, "workbench.json"]);
        atomic(Path::new(&file), &next, true).map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.workbench_settings = next;
        self.workbench_cache = None;
        let period = value.get("period").cloned().unwrap_or(Value::Null);
        let selection = json!({
            "project": value.get("project").cloned().unwrap_or(Value::Null),
            "period": period
        });
        match self.workbench(&selection) {
            Err(error) if error == "WORKBENCH_SCOPE_INVALID" => {
                self.workbench(&json!({"project": "all", "period": period}))
            }
            result => result,
        }
    }

    pub fn records(&self) -> Vec<Value> {
        self.db.all_active_record_values().unwrap_or_default()
    }

    pub fn request_logs(&mut self, query: &Value) -> Result<Value, String> {
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string()),
        );
        let today = local_day(&timezone, now_ms());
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

        let sql_res = self.db.query_request_logs(
            &timezone,
            &today,
            day_filter.as_deref(),
            min_day.as_deref(),
            agent_filter.as_deref(),
            model_filter.as_deref(),
            search.as_deref(),
            page,
            page_size,
        )?;
        let total = sql_res.total;
        let total_pages = total.div_ceil(page_size).max(1);
        let safe_page = page.min(total_pages);

        let mut estimator = self.current_pricing();
        let mut rows: Vec<Value> = Vec::with_capacity(sql_res.rows.len());
        for item in &sql_res.rows {
            let rec = &item.record;
            let est = estimator.estimate_compact(rec);
            let input_uncached = rec.input_uncached.map(|v| v as i64);
            let output = rec.output.map(|v| v as i64);
            let reasoning = rec.reasoning.map(|v| v as i64);
            let cache_read = rec.cache_read.map(|v| v as i64);
            let cache_write = rec.cache_write.map(|v| v as i64);
            let total_tokens = rec.total_tokens as i64;
            let cacheable =
                input_uncached.unwrap_or(0) + cache_read.unwrap_or(0) + cache_write.unwrap_or(0);
            let cache_hit_pct = match cache_read {
                Some(cr) if cacheable > 0 => {
                    Some(((cr as f64 / cacheable as f64) * 1000.0).round() / 10.0)
                }
                _ => None,
            };
            let output_f = rec.output.filter(|n| n.is_finite());
            let dur = rec
                .duration_ms
                .filter(|n| n.is_finite() && *n >= 1.0 && *n <= 3_600_000.0 && n.fract() == 0.0);
            let ft = rec
                .first_token_ms
                .filter(|n| n.is_finite() && *n >= 1.0 && dur.is_some_and(|d| *n <= d) && n.fract() == 0.0);
            let (decode_tps, e2e_tps) = compute_request_tps(output_f, dur, ft, rec.usage_conflict);
            let session_title = item
                .session_title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| json!(s))
                .unwrap_or(Value::Null);
            let session_project = item
                .session_cwd
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|cwd| Path::new(cwd).file_name().and_then(|n| n.to_str()))
                .filter(|s| !s.trim().is_empty())
                .map(|s| json!(s))
                .unwrap_or(Value::Null);
            let str_or_null = |s: &str| {
                if s.is_empty() {
                    Value::Null
                } else {
                    json!(s)
                }
            };
            rows.push(json!({
                "id": str_or_null(&rec.id),
                "timestamp": str_or_null(&rec.timestamp),
                "agent": str_or_null(&rec.agent),
                "provider": str_or_null(&rec.provider),
                "model": str_or_null(&rec.model),
                "entry": str_or_null(&rec.entry),
                "sessionKey": rec.session_key.as_deref().map(|s| json!(s)).unwrap_or(Value::Null),
                "sessionTitle": session_title,
                "project": session_project,
                "inputUncached": input_uncached,
                "output": output,
                "reasoning": reasoning,
                "cacheRead": cache_read,
                "cacheWrite": cache_write,
                "totalTokens": total_tokens,
                "cacheHitPct": cache_hit_pct,
                "costLower": est.eval.lower,
                "costUpper": est.eval.upper,
                "firstTokenMs": ft.map(|v| v.round() as i64),
                "durationMs": dur.map(|v| v.round() as i64),
                "decodeTps": decode_tps,
                "e2eTps": e2e_tps,
            }));
        }

        let agent_facets: Vec<Value> = sql_res
            .agent_counts
            .into_iter()
            .map(|(id, count)| json!({"id": id, "count": count}))
            .collect();

        Ok(json!({
            "total": total,
            "page": safe_page,
            "pageSize": page_size,
            "totalPages": total_pages,
            "providers": sql_res.providers,
            "models": sql_res.models,
            "agents": agent_facets,
            "rows": rows,
        }))
    }

    pub fn diagnostics(&self) -> Value {
        self.metrics.state()
    }

    pub fn reprice(&mut self) -> Result<Value, String> {
        self.invalidate_snapshot_caches();
        self.db.clear_snapshot_cache();
        let snapshot = self.snapshot()?;
        Ok(json!({
            "recalculated": true,
            "records": self.record_count(),
            "sequence": self.state["sequence"],
            "priceBasis": snapshot["priceCatalog"]
        }))
    }

    pub fn source_roots(&self) -> Value {
        scope::effective(&self.settings["sources"], &self.defaults)
    }

    pub fn save_preferences(&mut self, next: &Value) -> Result<(), String> {
        let mut saved = next.as_object().cloned().unwrap_or_default();
        saved.insert(
            "roots".into(),
            scope::effective(&next["sources"], &self.defaults),
        );
        atomic(
            Path::new(&path::join(&[&self.dir, "preferences.json"])),
            &Value::Object(saved),
            false,
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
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
        let settings: Value =
            serde_json::from_reader(std::io::BufReader::new(input.take(1024 * 1024)))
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

    pub fn change_sources(
        &mut self,
        name: &str,
        agent: &str,
        file: &str,
        enabled: bool,
    ) -> Result<(), String> {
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
        (
            self.overrides.clone(),
            self.model_catalog.clone(),
            self.billing.clone(),
        )
    }

    pub(crate) fn current_pricing(&mut self) -> Pricing {
        let key = format!(
            "{}\0{}\0{}",
            self.overrides_hash, self.model_catalog_hash, self.billing_hash
        );
        if let Some((cached_key, pricing)) = &self.pricing_core {
            if cached_key == &key {
                return pricing.clone();
            }
        }
        let pricing = Pricing::new(
            self.overrides.clone(),
            self.model_catalog.clone(),
            self.billing.clone(),
        );
        self.pricing_core = Some((key, pricing.clone()));
        pricing
    }

    pub fn estimate(&mut self, record: &Value) -> Value {
        self.current_pricing().estimate(record)
    }

    pub fn resolve_price(&mut self, record: &Value) -> Value {
        self.current_pricing().resolve_price(record)
    }

    fn build_full_snapshot_from_db(
        &mut self,
        sequence: i64,
        timezone: &str,
        today: &str,
        now: i64,
    ) -> Result<Value, String> {
        let source_catalog = self.catalog();
        let price_catalog = valuation::price_basis(
            &self.model_catalog,
            &self.overrides,
            self.remote_catalog.as_ref(),
            &self.billing,
        );
        let recovered: Vec<Value> = self.recovered.iter().map(recovery_value).collect();
        let mut pricing = self.current_pricing();
        if self
            .projection_calendar
            .as_ref()
            .map(|c| c.timezone() != timezone)
            .unwrap_or(true)
        {
            self.projection_calendar = Some(Calendar::new(timezone));
        }
        let mut calendar = self.projection_calendar.take().unwrap();
        let mut id_intern: HashMap<(String, String, String, String), u32> = HashMap::new();
        let mut daily_groups: IndexMap<(String, u32), BucketAcc> = IndexMap::new();
        let mut hour_groups: IndexMap<(String, u32, u32), BucketAcc> = IndexMap::new();

        let stream_res = self.db.stream_active_compact(|rec: CompactRecord| {
            let (date, hour) = calendar.at_ms(rec.ts_ms);
            let est = pricing.estimate_compact(&rec);
            let ident_key = (
                rec.agent.clone(),
                rec.entry.clone(),
                rec.provider.clone(),
                rec.model.clone(),
            );
            let next_id = id_intern.len() as u32;
            let ident_id = *id_intern.entry(ident_key).or_insert(next_id);
            let make_acc = || {
                BucketAcc::new(
                    json!(rec.agent),
                    json!(rec.entry),
                    json!(rec.provider),
                    json!(rec.model),
                )
            };
            daily_groups
                .entry((date.clone(), ident_id))
                .or_insert_with(make_acc)
                .add_compact(
                    &rec,
                    &est.eval,
                    &est.parts,
                    est.savings,
                    est.lower_bound,
                );
            hour_groups
                .entry((date, hour, ident_id))
                .or_insert_with(make_acc)
                .add_compact(
                    &rec,
                    &est.eval,
                    &est.parts,
                    est.savings,
                    est.lower_bound,
                );
        });
        self.projection_calendar = Some(calendar);
        stream_res?;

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
            a["date"]
                .as_str()
                .unwrap_or("")
                .cmp(b["date"].as_str().unwrap_or(""))
                .then(
                    a["hour"]
                        .as_f64()
                        .unwrap_or(0.0)
                        .total_cmp(&b["hour"].as_f64().unwrap_or(0.0)),
                )
        });

        let updated_at = self
            .state
            .get("updatedAt")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let device_id = self.state["deviceId"].as_str().unwrap_or("").to_owned();
        let statuses = self.state["statuses"].clone();
        Ok(assemble_snapshot(
            daily,
            hourly,
            sequence,
            updated_at.as_deref(),
            &device_id,
            &source_catalog,
            &price_catalog,
            &statuses,
            &recovered,
            timezone,
            today,
            now,
        ))
    }

    fn try_incremental_snapshot_update(
        &mut self,
        mut prev_snapshot: Value,
        dirty_buckets: &[DirtyBucket],
        sequence: i64,
        timezone: &str,
        today: &str,
        now: i64,
    ) -> Result<Option<Value>, String> {
        if prev_snapshot.get("timezone").and_then(Value::as_str) != Some(timezone)
            || prev_snapshot.get("today").and_then(Value::as_str) != Some(today)
        {
            return Ok(None);
        }
        if dirty_buckets.len() > 2048 {
            return Ok(None);
        }

        if self
            .projection_calendar
            .as_ref()
            .map(|c| c.timezone() != timezone)
            .unwrap_or(true)
        {
            self.projection_calendar = Some(Calendar::new(timezone));
        }
        let mut calendar = self.projection_calendar.take().unwrap();
        let mut dirty_by_date: HashMap<String, HashSet<(String, String, String, String)>> =
            HashMap::new();
        for b in dirty_buckets {
            let Some(ts_ms) = b.ts_ms else {
                // Records with NULL ts_ms are excluded by SQL `ts_ms >= ? AND ts_ms < ?`;
                // fall back to full streaming projection for exact parity.
                self.projection_calendar = Some(calendar);
                return Ok(None);
            };
            let (date, _) = calendar.at_ms(ts_ms);
            if date.as_str() <= "1970-01-02" {
                self.projection_calendar = Some(calendar);
                return Ok(None);
            }
            dirty_by_date.entry(date).or_default().insert((
                b.agent.clone(),
                b.entry.clone(),
                b.provider.clone(),
                b.model.clone(),
            ));
        }
        if dirty_by_date.len() > 31 {
            self.projection_calendar = Some(calendar);
            return Ok(None);
        }

        let mut pricing = self.current_pricing();
        let mut new_daily: IndexMap<(String, String, String, String, String), BucketAcc> =
            IndexMap::new();
        let mut new_hourly: IndexMap<(String, u32, String, String, String, String), BucketAcc> =
            IndexMap::new();

        for (date, wanted_idents) in &dirty_by_date {
            let Some((start_ms, end_ms, _)) = local_day_range_ms(timezone, date, date) else {
                self.projection_calendar = Some(calendar);
                return Ok(None);
            };
            let stream_res =
                self.db
                    .stream_active_compact_in_range(start_ms, end_ms, |rec: CompactRecord| {
                        let (rec_date, rec_hour) = calendar.at_ms(rec.ts_ms);
                        if &rec_date != date {
                            return;
                        }
                        let ident = (
                            rec.agent.clone(),
                            rec.entry.clone(),
                            rec.provider.clone(),
                            rec.model.clone(),
                        );
                        if !wanted_idents.contains(&ident) {
                            return;
                        }
                        let est = pricing.estimate_compact(&rec);
                        let make_acc = || {
                            BucketAcc::new(
                                json!(rec.agent),
                                json!(rec.entry),
                                json!(rec.provider),
                                json!(rec.model),
                            )
                        };
                        let d_key = (
                            rec_date.clone(),
                            ident.0.clone(),
                            ident.1.clone(),
                            ident.2.clone(),
                            ident.3.clone(),
                        );
                        new_daily
                            .entry(d_key)
                            .or_insert_with(make_acc)
                            .add_compact(
                                &rec,
                                &est.eval,
                                &est.parts,
                                est.savings,
                                est.lower_bound,
                            );
                        let h_key = (
                            rec_date, rec_hour, ident.0, ident.1, ident.2, ident.3,
                        );
                        new_hourly
                            .entry(h_key)
                            .or_insert_with(make_acc)
                            .add_compact(
                                &rec,
                                &est.eval,
                                &est.parts,
                                est.savings,
                                est.lower_bound,
                            );
                    });
            if stream_res.is_err() {
                self.projection_calendar = Some(calendar);
                return Ok(None);
            }
        }
        self.projection_calendar = Some(calendar);

        let sem = semantics();
        let mut new_daily_map: IndexMap<(String, String, String, String, String), Value> =
            new_daily
                .into_iter()
                .map(|(k, acc)| {
                    let row = acc.into_value(&k.0, None, sem.clone());
                    (k, row)
                })
                .collect();
        let mut new_hourly_map: IndexMap<(String, u32, String, String, String, String), Value> =
            new_hourly
                .into_iter()
                .map(|(k, acc)| {
                    let row = acc.into_value(&k.0, Some(k.1), sem.clone());
                    (k, row)
                })
                .collect();

        let prev_daily = prev_snapshot
            .as_object_mut()
            .and_then(|m| m.remove("daily"))
            .and_then(|v| match v {
                Value::Array(arr) => Some(arr),
                _ => None,
            })
            .unwrap_or_default();
        let mut daily: Vec<Value> = Vec::with_capacity(prev_daily.len() + new_daily_map.len());
        for row in prev_daily {
            let date = row.get("date").and_then(Value::as_str).unwrap_or("");
            if let Some(idents) = dirty_by_date.get(date) {
                let ident = (
                    row.get("agent").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("entry").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("provider").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("model").and_then(Value::as_str).unwrap_or("").to_owned(),
                );
                if idents.contains(&ident) {
                    let full_key = (date.to_owned(), ident.0, ident.1, ident.2, ident.3);
                    if let Some(replacement) = new_daily_map.shift_remove(&full_key) {
                        daily.push(replacement);
                    }
                    continue;
                }
            }
            daily.push(row);
        }
        let added_daily = !new_daily_map.is_empty();
        for (_, row) in new_daily_map {
            daily.push(row);
        }
        if added_daily {
            daily.sort_by(|a, b| a["date"].as_str().unwrap_or("").cmp(b["date"].as_str().unwrap_or("")));
        }

        let prev_hourly = prev_snapshot
            .as_object_mut()
            .and_then(|m| m.remove("hourly"))
            .and_then(|v| match v {
                Value::Array(arr) => Some(arr),
                _ => None,
            })
            .unwrap_or_default();
        let mut hourly: Vec<Value> = Vec::with_capacity(prev_hourly.len() + new_hourly_map.len());
        for row in prev_hourly {
            let date = row.get("date").and_then(Value::as_str).unwrap_or("");
            if let Some(idents) = dirty_by_date.get(date) {
                let ident = (
                    row.get("agent").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("entry").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("provider").and_then(Value::as_str).unwrap_or("").to_owned(),
                    row.get("model").and_then(Value::as_str).unwrap_or("").to_owned(),
                );
                if idents.contains(&ident) {
                    let hour = row.get("hour").and_then(Value::as_u64).unwrap_or(0) as u32;
                    let full_key = (date.to_owned(), hour, ident.0, ident.1, ident.2, ident.3);
                    if let Some(replacement) = new_hourly_map.shift_remove(&full_key) {
                        hourly.push(replacement);
                    }
                    continue;
                }
            }
            hourly.push(row);
        }
        let added_hourly = !new_hourly_map.is_empty();
        for (_, row) in new_hourly_map {
            hourly.push(row);
        }
        if added_hourly {
            hourly.sort_by(|a, b| {
                a["date"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["date"].as_str().unwrap_or(""))
                    .then(
                        a["hour"]
                            .as_f64()
                            .unwrap_or(0.0)
                            .total_cmp(&b["hour"].as_f64().unwrap_or(0.0)),
                    )
            });
        }

        let source_catalog = self.catalog();
        let price_catalog = valuation::price_basis(
            &self.model_catalog,
            &self.overrides,
            self.remote_catalog.as_ref(),
            &self.billing,
        );
        let recovered: Vec<Value> = self.recovered.iter().map(recovery_value).collect();
        let updated_at = self
            .state
            .get("updatedAt")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let device_id = self.state["deviceId"].as_str().unwrap_or("").to_owned();
        let statuses = self.state["statuses"].clone();
        Ok(Some(assemble_snapshot(
            daily,
            hourly,
            sequence,
            updated_at.as_deref(),
            &device_id,
            &source_catalog,
            &price_catalog,
            &statuses,
            &recovered,
            timezone,
            today,
            now,
        )))
    }

    pub fn snapshot(&mut self) -> Result<Value, String> {
        let now = now_ms();
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string()),
        );
        let today = local_day(&timezone, now);
        let sequence = self.state["sequence"].as_i64().unwrap_or(0);
        let price_key = self.price_basis_key();

        if let Some(cache) = &self.snapshot_cache {
            if self.projection_basis.as_ref().is_some_and(|(seq, tz, day, pk)| {
                *seq == sequence && tz == &timezone && day == &today && pk == &price_key
            }) {
                let _ = self.metrics.count("snapshotHit");
                return Ok(cache.clone());
            }
        }

        // Fast persistent cache lookup across restarts & cold-tray drops (<2 ms!).
        if let Some(mut persisted) = self
            .db
            .get_cached_snapshot(sequence, &timezone, &today, &price_key)
        {
            // Keep `recovered` and `sources` synced with the live Store instance.
            self.sync_live_snapshot_fields(&mut persisted);
            let _ = self.metrics.count("snapshotHit");
            self.projection_basis = Some((sequence, timezone, today, price_key));
            self.snapshot_cache = Some(persisted.clone());
            self.selected_snapshot_cache = None;
            return Ok(persisted);
        }

        let reason = match &self.projection_basis {
            None => "initial",
            Some((seq, tz, day, _)) => {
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

        let started = std::time::Instant::now();
        let build_res = self.build_full_snapshot_from_db(sequence, &timezone, &today, now);
        self.metrics.record_ms(
            "projection",
            started.elapsed().as_secs_f64() * 1000.0,
            build_res.is_err(),
        );
        let snapshot = build_res?;
        self.db
            .put_cached_snapshot(sequence, &timezone, &today, &price_key, &snapshot);
        self.projection_basis = Some((sequence, timezone, today, price_key));
        self.snapshot_cache = Some(snapshot.clone());
        self.selected_snapshot_cache = None;
        self.workbench_cache = None;
        Ok(snapshot)
    }

    pub fn snapshot_with_fingerprint_arc(&mut self) -> Result<(Arc<Value>, [u8; 32]), String> {
        let now = now_ms();
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string()),
        );
        let today = local_day(&timezone, now);
        let sequence = self.state["sequence"].as_i64().unwrap_or(0);
        let price_key = self.price_basis_key();
        let cache_key = format!("{sequence}\0{timezone}\0{today}\0{price_key}");
        if let Some((cached_key, selected, digest)) = &self.selected_snapshot_cache {
            if cached_key == &cache_key && self.snapshot_cache.is_some() {
                return Ok((Arc::clone(selected), *digest));
            }
        }
        let raw = self.snapshot()?;
        let selected = Arc::new(crate::local_snapshot::select_snapshot(
            &raw,
            Some(&self.catalog()),
        )?);
        let mut hasher = Sha256::new();
        write_statistics(&selected, &mut |text| hasher.update(text.as_bytes()));
        let digest: [u8; 32] = hasher.finalize().into();
        self.selected_snapshot_cache = Some((cache_key, Arc::clone(&selected), digest));
        Ok((selected, digest))
    }

    pub fn snapshot_with_fingerprint(&mut self) -> Result<(Value, [u8; 32]), String> {
        let (selected, digest) = self.snapshot_with_fingerprint_arc()?;
        Ok(((*selected).clone(), digest))
    }

    fn write_backup_if_needed(&self, backed_up: &mut bool, prefix: &str) {
        if !*backed_up {
            let file = path::join(&[
                &self.dir,
                "backups",
                &format!("{prefix}{}.json", self.state["sequence"].as_i64().unwrap_or(0)),
            ]);
            let _ = self.db.write_full_json_backup(Path::new(&file), &self.state);
            *backed_up = true;
        }
    }

    pub fn ingest(&mut self, scan: &Scan, native: &Value) -> Result<Value, String> {
        self.ingest_collection_with_delta(Some(scan), None, native, None)
    }

    pub fn ingest_collection(
        &mut self,
        scan: Option<&Scan>,
        native: &Value,
        custom: Option<&Value>,
    ) -> Result<Value, String> {
        self.ingest_collection_with_delta(scan, None, native, custom)
    }

    pub fn ingest_collection_with_delta(
        &mut self,
        scan: Option<&Scan>,
        delta: Option<&crate::sources::ScanDeltaInfo>,
        native: &Value,
        custom: Option<&Value>,
    ) -> Result<Value, String> {
        let custom_changed = custom
            .and_then(|c| c.as_object())
            .map(|entries| {
                entries.iter().any(|(id, result)| {
                    let source = self.state.get("customSources").and_then(|s| s.get(id));
                    match source {
                        Some(source)
                            if truthy(source.get("enabled")) && !truthy(source.get("archived")) =>
                        {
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
            return self.snapshot();
        }

        // Capture prior cached snapshot (from RAM or SQLite) BEFORE mutating so incremental
        // bucket splicing works even on the first collect right after reopen!
        let now = now_ms();
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string()),
        );
        let today = local_day(&timezone, now);
        let prev_seq = self.state["sequence"].as_i64().unwrap_or(0);
        let price_key = self.price_basis_key();
        let prior_snapshot = if self.projection_basis.as_ref().is_some_and(|(s, tz, d, pk)| {
            *s == prev_seq && tz == &timezone && d == &today && pk == &price_key
        }) {
            self.snapshot_cache.take()
        } else {
            None
        }
        .or_else(|| {
            self.db
                .get_cached_snapshot(prev_seq, &timezone, &today, &price_key)
        });

        let mut dirty_buckets: Vec<DirtyBucket> = Vec::new();
        let mut can_incremental = prior_snapshot.is_some();

        if let Some(scan) = scan {
            self.ingest_scan_sqlite(scan, delta, native, &mut dirty_buckets)?;
        }
        if let Some(custom) = custom {
            if custom_changed {
                self.ingest_custom(custom)?;
                can_incremental = false;
            }
        }

        let new_seq = self.state["sequence"].as_i64().unwrap_or(0);
        if can_incremental && new_seq != prev_seq {
            if let Some(prev) = prior_snapshot {
                let started = std::time::Instant::now();
                let updated_res = self.try_incremental_snapshot_update(
                    prev,
                    &dirty_buckets,
                    new_seq,
                    &timezone,
                    &today,
                    now_ms(),
                );
                self.metrics.record_ms(
                    "projection",
                    started.elapsed().as_secs_f64() * 1000.0,
                    updated_res.is_err(),
                );
                let updated = updated_res?;
                if let Some(snap) = updated {
                    self.db
                        .put_cached_snapshot(new_seq, &timezone, &today, &price_key, &snap);
                    self.projection_basis = Some((new_seq, timezone, today, price_key));
                    self.snapshot_cache = Some(snap.clone());
                    self.selected_snapshot_cache = None;
                    self.workbench_cache = None;
                    return Ok(snap);
                }
            }
        } else if can_incremental && new_seq == prev_seq {
            // Only status timestamps updated; refresh `sources` and `recovered` in RAM without
            // rewriting SQLite `snapshot_cache` on disk (`sync_live_snapshot_fields` refreshes on load).
            if let Some(mut prev) = prior_snapshot {
                self.sync_live_snapshot_fields(&mut prev);
                prev["generatedAt"] = json!(iso_from_ms(now_ms()));
                self.projection_basis = Some((new_seq, timezone, today, price_key));
                self.snapshot_cache = Some(prev.clone());
                self.selected_snapshot_cache = None;
                self.workbench_cache = None;
                return Ok(prev);
            }
        }

        self.snapshot_cache = None;
        self.selected_snapshot_cache = None;
        self.workbench_cache = None;
        self.snapshot()
    }

    fn ingest_scan_sqlite(
        &mut self,
        scan: &Scan,
        delta: Option<&crate::sources::ScanDeltaInfo>,
        native: &Value,
        dirty_buckets: &mut Vec<DirtyBucket>,
    ) -> Result<(), String> {
        let at = iso_from_ms(now_ms());
        let previous_success: HashMap<String, Value> = self.state["statuses"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(agent, status)| {
                        (
                            agent.clone(),
                            status.get("lastSuccess").cloned().unwrap_or(Value::Null),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut conflicts: Vec<String> = Vec::new();
        let mut backed_up = false;

        // Pre-transaction read-only checks & backups (O(log N) indexed queries).
        let codex_parser = self.state["statuses"]
            .get("codex")
            .and_then(|s| s.get("parserVersion"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if codex_parser != format!("m1-projection/2 + tokscale/{}", crate::native::TOKSCALE_VERSION)
            && self.db.has_agent_records("codex")
        {
            let file = path::join(&[
                &self.dir,
                "backups",
                &format!("statistics-before-parser2-{}.json", at.replace(':', "-")),
            ]);
            self.db.write_full_json_backup(Path::new(&file), &self.state)?;
        }

        let workbuddy_clean_scan = scan
            .get("workbuddy")
            .is_some_and(|w| !w.records.is_empty() && !w.errors.iter().any(|e| e == CONFLICT));
        if workbuddy_clean_scan && self.db.has_workbuddy_stale_conflict() {
            let will_heal = scan
                .get("workbuddy")
                .into_iter()
                .flat_map(|w| w.records.iter())
                .any(|record| {
                    let record_id = record.get("id").and_then(Value::as_str).unwrap_or("");
                    let owner_id = self
                        .db
                        .find_duplicate_owner(record_id)
                        .unwrap_or_else(|| record_id.to_owned());
                    self.db
                        .get_record_payload(&owner_id)
                        .is_some_and(|old| is_stale_workbuddy_pair(&old, record))
                });
            if will_heal {
                self.write_backup_if_needed(&mut backed_up, "statistics-before-workbuddy-heal-");
            }
        }

        // Gather incoming detailed workbuddy/codex sessions & check DB aggregates.
        let mut incoming_detailed: HashSet<(String, String)> = HashSet::new();
        for record in scan
            .get("workbuddy")
            .into_iter()
            .flat_map(|w| w.records.iter())
            .chain(scan.get("codex").into_iter().flat_map(|c| c.records.iter()))
        {
            let record_agent = record.get("agent").and_then(Value::as_str).unwrap_or("");
            if matches!(record_agent, "workbuddy" | "codex")
                && record.get("accountingKind").and_then(Value::as_str)
                    != Some("session-aggregate")
            {
                if let Some(key) = record.get("sessionKey").and_then(Value::as_str) {
                    incoming_detailed.insert((record_agent.to_owned(), key.to_owned()));
                }
            }
        }
        let existing_aggs = self.db.find_session_aggregates(&["workbuddy", "codex"]);
        let mut aggs_to_remove: Vec<String> = Vec::new();
        for (id, ag, sk) in existing_aggs {
            if incoming_detailed.contains(&(ag.clone(), sk.clone()))
                || self.db.has_detailed_session(&ag, &sk)
            {
                aggs_to_remove.push(id);
            }
        }

        // Codex TUR superseding across incoming + DB.
        let codex_incoming = scan
            .get("codex")
            .map(|r| r.records.as_slice())
            .unwrap_or(&[]);
        let mut incoming_tur_min_ts: HashMap<String, i64> = HashMap::new();
        let mut incoming_codex_non_tur_sessions: HashSet<String> = HashSet::new();
        for record in codex_incoming {
            if record.get("agent").and_then(Value::as_str) != Some("codex") {
                continue;
            }
            let Some(sk) = record
                .get("sessionKey")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if record.get("accountingKind").and_then(Value::as_str) == Some("token-usage-record") {
                if let Some(ts) = parse_ts_ms(record.get("timestamp")) {
                    incoming_tur_min_ts
                        .entry(sk.to_owned())
                        .and_modify(|prev| *prev = (*prev).min(ts))
                        .or_insert(ts);
                }
            } else {
                incoming_codex_non_tur_sessions.insert(sk.to_owned());
            }
        }
        let mut codex_tur_min_ts = incoming_tur_min_ts.clone();
        let mut query_sessions = incoming_codex_non_tur_sessions;
        for sk in incoming_tur_min_ts.keys() {
            query_sessions.insert(sk.clone());
        }
        for (sk, db_min) in self.db.codex_tur_min_ts_for_sessions(&query_sessions) {
            codex_tur_min_ts
                .entry(sk)
                .and_modify(|prev| *prev = (*prev).min(db_min))
                .or_insert(db_min);
        }
        let tur_to_remove = self.db.find_codex_non_tur_to_supersede(&codex_tur_min_ts);
        if !tur_to_remove.is_empty() {
            self.write_backup_if_needed(&mut backed_up, "statistics-before-tur-");
        }

        // Pre-query copilot/cursor modes and copilot CLI records (only if scan has them).
        let copilot_db_entries = if scan
            .get("copilot")
            .is_some_and(|r| !r.records.is_empty())
        {
            self.db.distinct_entries_for_agent("copilot")
        } else {
            HashSet::new()
        };
        let cursor_db_entries = if scan.get("cursor").is_some_and(|r| !r.records.is_empty()) {
            self.db.distinct_entries_for_agent("cursor")
        } else {
            HashSet::new()
        };

        // Pre-compute per-agent incoming adjusted results & check if copilot CLI needs backup.
        let mut agent_results: Vec<(String, crate::sources::AgentResult, Vec<String>)> = Vec::new();
        for agent in sources() {
            let mut result = scan.get(&agent).cloned().unwrap_or_default();
            let mut copilot_remove_ids = Vec::new();
            if agent == "copilot" && !result.records.is_empty() {
                let mut modes = copilot_db_entries.clone();
                for record in &result.records {
                    if let Some(entry) = record.get("entry").and_then(Value::as_str) {
                        modes.insert(entry.to_owned());
                    }
                }
                if modes.len() > 1 {
                    result.records.clear();
                    result.partial = true;
                    if !result
                        .errors
                        .iter()
                        .any(|e| e == "COPILOT_SOURCE_MODE_CONFLICT")
                    {
                        result
                            .errors
                            .push("COPILOT_SOURCE_MODE_CONFLICT".to_owned());
                    }
                } else if result
                    .records
                    .iter()
                    .any(|r| r.get("entry").and_then(Value::as_str) == Some("cli"))
                {
                    let previous = self.db.active_copilot_cli_records()?;
                    let mut combined = previous.clone();
                    combined.extend(result.records.iter().cloned());
                    let intervals = copilot_intervals(&combined);
                    result.partial = result.partial || !intervals.warnings.is_empty();
                    for warning in &intervals.warnings {
                        if !result.errors.contains(warning) {
                            result.errors.push(warning.clone());
                        }
                    }
                    let next: HashMap<String, Value> = intervals
                        .records
                        .iter()
                        .filter_map(|r| Some((r.get("id")?.as_str()?.to_owned(), r.clone())))
                        .collect();
                    for record in &previous {
                        let id = record.get("id").and_then(Value::as_str).unwrap_or("");
                        if !next.contains_key(id) || stringify(record) != stringify(&next[id]) {
                            copilot_remove_ids.push(id.to_owned());
                        }
                    }
                    if !copilot_remove_ids.is_empty() {
                        self.write_backup_if_needed(&mut backed_up, "statistics-before-identity-");
                    }
                    result.records = intervals.records;
                }
            }
            if agent == "cursor" && !result.records.is_empty() {
                let mut modes = cursor_db_entries.clone();
                for record in &result.records {
                    if let Some(entry) = record.get("entry").and_then(Value::as_str) {
                        modes.insert(entry.to_owned());
                    }
                }
                if modes.len() > 1 {
                    result.records.clear();
                    result.partial = true;
                    if !result
                        .errors
                        .iter()
                        .any(|e| e == "CURSOR_SOURCE_MODE_CONFLICT")
                    {
                        result.errors.push("CURSOR_SOURCE_MODE_CONFLICT".to_owned());
                    }
                }
            }
            agent_results.push((agent, result, copilot_remove_ids));
        }

        // Check whether any incoming record will trigger a NEW identity/dedupe mutation BEFORE
        // opening the write tx (so the backup captures exact pre-ingest DB bytes without
        // re-writing backups on steady-state unchanged scans).
        let needs_identity_backup = |store: &Store, agent_results: &[(String, crate::sources::AgentResult, Vec<String>)]| -> bool {
            let db_has_shared_keys = store.db.has_any_shared_key();
            let mut local_exports: HashMap<String, String> = HashMap::new();
            let mut local_shared: HashMap<String, String> = HashMap::new();
            for (_, result, _) in agent_results {
                for record in &result.records {
                    let has_csv = record.get("csvIdentity").and_then(Value::as_str).is_some();
                    let has_shared = record.get("sharedKey").and_then(Value::as_str).is_some();
                    if !has_csv && !has_shared && !db_has_shared_keys {
                        continue;
                    }
                    let record_id = record.get("id").and_then(Value::as_str).unwrap_or("");
                    let mut owner_id = store
                        .db
                        .find_duplicate_owner(record_id)
                        .unwrap_or_else(|| record_id.to_owned());
                    if let Some(csv_id) = record.get("csvIdentity").and_then(Value::as_str) {
                        owner_id = local_exports
                            .get(csv_id)
                            .cloned()
                            .or_else(|| store.db.find_by_csv_identity(csv_id))
                            .unwrap_or(owner_id);
                        local_exports.insert(csv_id.to_owned(), owner_id.clone());
                        if owner_id != record_id {
                            let already_dup = store.db.find_duplicate_owner(record_id).as_deref()
                                == Some(owner_id.as_str());
                            let exists = store.db.get_record_seq_order(record_id).is_some();
                            if !already_dup || !exists {
                                return true;
                            }
                        }
                    }
                    if let Some(shared_key) = record.get("sharedKey").and_then(Value::as_str) {
                        let mut candidate_ids: Vec<String> = record
                            .get("sharedRecordIds")
                            .and_then(Value::as_array)
                            .map(|l| {
                                l.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        if let Some(existing) = local_shared.get(shared_key) {
                            candidate_ids.push(existing.clone());
                        }
                        candidate_ids.push(owner_id.clone());
                        let mut existing = store.db.find_existing_ids_ordered(&candidate_ids);
                        for (sid, sseq) in store.db.find_by_shared_key(shared_key) {
                            if !existing.iter().any(|(id, _)| *id == sid) {
                                existing.push((sid, sseq));
                            }
                        }
                        existing.sort_by_key(|(_, seq)| *seq);
                        let resolved_owner = existing
                            .first()
                            .map(|(id, _)| id.clone())
                            .unwrap_or(owner_id.clone());
                        if store.db.is_truthy_duplicate(&resolved_owner) {
                            return true;
                        }
                        for (other_id, _) in existing.iter().filter(|(id, _)| *id != resolved_owner) {
                            if store.db.find_duplicate_owner(other_id).as_deref()
                                != Some(resolved_owner.as_str())
                            {
                                return true;
                            }
                            if let (Some(owner_val), Some(cand_val)) = (
                                store.db.get_record_payload(&resolved_owner),
                                store.db.get_record_payload(other_id),
                            ) {
                                let choice = select_usage_snapshot(Some(&owner_val), &cand_val);
                                let updated_owner = keep_identity(&owner_val, &choice.record);
                                if stringify(&updated_owner) != stringify(&owner_val) {
                                    return true;
                                }
                            }
                        }
                        if resolved_owner != record_id {
                            let already_dup = store.db.find_duplicate_owner(record_id).as_deref()
                                == Some(resolved_owner.as_str());
                            let exists = store.db.get_record_seq_order(record_id).is_some();
                            if !already_dup || !exists {
                                return true;
                            }
                        }
                        local_shared.insert(shared_key.to_owned(), resolved_owner.clone());
                        owner_id = resolved_owner;
                    }
                    if let Some(old) = store.db.get_record_payload(&owner_id) {
                        if old
                            .get("sharedKey")
                            .and_then(Value::as_str)
                            .is_some_and(|k| Some(k) != record.get("sharedKey").and_then(Value::as_str))
                        {
                            return true;
                        }
                    }
                }
            }
            false
        };
        if !backed_up && needs_identity_backup(self, &agent_results) {
            self.write_backup_if_needed(&mut backed_up, "statistics-before-identity-");
        }

        // Execute ALL mutations atomically in ONE SQLite transaction!
        let mut next_seq_order = self.next_seq_order;
        let mut durable_changed = false;
        let previous_statuses = self.state["statuses"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut new_statuses = previous_statuses.clone();
        let validation_ref = &self.validation;

        let tx_res = (|| -> Result<(), String> {
            let tx = self
                .db
                .conn_mut()
                .transaction()
                .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;

            let get_payload_tx = |tx: &rusqlite::Transaction<'_>, id: &str| -> Option<Value> {
                let raw: String = tx
                    .prepare_cached("SELECT raw_json FROM record_payloads WHERE id = ?1")
                    .ok()?
                    .query_row([id], |r| r.get(0))
                    .optional()
                    .ok()??;
                serde_json::from_str(&raw).ok()
            };

            let get_payload_with_raw_tx = |tx: &rusqlite::Transaction<'_>, id: &str| -> Option<(String, Value)> {
                let raw: String = tx
                    .prepare_cached("SELECT raw_json FROM record_payloads WHERE id = ?1")
                    .ok()?
                    .query_row([id], |r| r.get(0))
                    .optional()
                    .ok()??;
                let parsed = serde_json::from_str(&raw).ok()?;
                Some((raw, parsed))
            };

            let get_seq_tx = |tx: &rusqlite::Transaction<'_>, id: &str| -> Option<i64> {
                tx.prepare_cached("SELECT seq_order FROM records WHERE id = ?1")
                    .ok()?
                    .query_row([id], |r| r.get(0))
                    .optional()
                    .ok()
                    .flatten()
            };

            let is_dup_tx = |tx: &rusqlite::Transaction<'_>, id: &str| -> bool {
                tx.prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                    .ok()
                    .and_then(|mut s| s.query_row([id], |r| r.get::<_, String>(0)).optional().ok().flatten())
                    .as_deref()
                    .and_then(|r| serde_json::from_str::<Value>(r).ok())
                    .is_some_and(|v| truthy(Some(&v)))
            };

            let dup_owner_tx = |tx: &rusqlite::Transaction<'_>, id: &str| -> Option<String> {
                tx.prepare_cached("SELECT owner_json FROM duplicate_ids WHERE id = ?1")
                    .ok()?
                    .query_row([id], |r| r.get::<_, String>(0))
                    .optional()
                    .ok()??
                    .as_str()
                    .pipe_parse_str()
            };

            // 1. Delete superseded session-aggregate rows.
            for id in &aggs_to_remove {
                if let Some(old) = get_payload_tx(&tx, id) {
                    dirty_buckets.push(DirtyBucket::from_value(&old));
                    delete_record_tx(&tx, id)?;
                    durable_changed = true;
                }
            }

            // 2. Delete superseded Codex non-TUR rows and clean duplicate_ids.
            if !tur_to_remove.is_empty() {
                let removed_set: HashSet<&str> = tur_to_remove.iter().map(String::as_str).collect();
                for id in &tur_to_remove {
                    if let Some(old) = get_payload_tx(&tx, id) {
                        dirty_buckets.push(DirtyBucket::from_value(&old));
                        delete_record_tx(&tx, id)?;
                        remove_duplicate_tx(&tx, id)?;
                        durable_changed = true;
                    }
                }
                let orphan_dups: Vec<(String, String)> = {
                    let mut stmt = tx
                        .prepare_cached("SELECT id, owner_json FROM duplicate_ids")
                        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                    let rows = stmt
                        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
                    rows.collect::<Result<Vec<_>, _>>()
                        .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?
                };
                for (dup_id, owner_json) in orphan_dups {
                    let owner_str = serde_json::from_str::<Value>(&owner_json)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned));
                    if owner_str.as_deref().is_some_and(|o| removed_set.contains(o)) {
                        remove_duplicate_tx(&tx, &dup_id)?;
                        if let Some(old) = get_payload_tx(&tx, &dup_id) {
                            dirty_buckets.push(DirtyBucket::from_value(&old));
                        }
                        durable_changed = true;
                    }
                }
            }

            // 3. Process each agent's scanned records, sessions, and statuses.
            let mut local_shared: HashMap<String, String> = HashMap::new();
            let mut local_exports: HashMap<String, String> = HashMap::new();
            for (agent, mut result, copilot_remove_ids) in agent_results {
                for id in &copilot_remove_ids {
                    if let Some(old) = get_payload_tx(&tx, id) {
                        dirty_buckets.push(DirtyBucket::from_value(&old));
                        delete_record_tx(&tx, id)?;
                        durable_changed = true;
                    }
                }

                let mut errors = result.errors.clone();
                let add_error = |errors: &mut Vec<String>, code: &str| {
                    if !errors.iter().any(|e| e == code) {
                        errors.push(code.to_owned());
                    }
                };

                for record in &result.records {
                    let record_id = record
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    if matches!(agent.as_str(), "workbuddy" | "codex")
                        && record.get("accountingKind").and_then(Value::as_str)
                            == Some("session-aggregate")
                    {
                        if let Some(sk) = record.get("sessionKey").and_then(Value::as_str) {
                            let has_detailed = incoming_detailed
                                .contains(&(agent.clone(), sk.to_owned()))
                                || tx
                                    .prepare_cached(
                                        "SELECT 1 FROM records
                                         WHERE is_duplicate = 0
                                           AND agent = ?1 AND session_key = ?2
                                           AND COALESCE(accounting_kind, '') != 'session-aggregate'
                                         LIMIT 1",
                                    )
                                    .and_then(|mut s| {
                                        s.query_row(rusqlite::params![&agent, sk], |r| {
                                            r.get::<_, i64>(0)
                                        })
                                        .optional()
                                    })
                                    .ok()
                                    .flatten()
                                    .is_some();
                            if has_detailed {
                                continue;
                            }
                        }
                    }
                    if agent == "codex"
                        && record.get("accountingKind").and_then(Value::as_str)
                            != Some("token-usage-record")
                    {
                        if let (Some(sk), Some(ts)) = (
                            record.get("sessionKey").and_then(Value::as_str),
                            parse_ts_ms(record.get("timestamp")),
                        ) {
                            if codex_tur_min_ts
                                .get(sk)
                                .is_some_and(|&min_ts| ts >= min_ts.saturating_sub(10_000))
                            {
                                continue;
                            }
                        }
                    }

                    let mut owner_id =
                        dup_owner_tx(&tx, &record_id).unwrap_or_else(|| record_id.clone());

                    if let Some(csv_id) = record.get("csvIdentity").and_then(Value::as_str) {
                        owner_id = local_exports
                            .get(csv_id)
                            .cloned()
                            .or_else(|| {
                                tx.prepare_cached(
                                    "SELECT id FROM records
                                     WHERE is_duplicate = 0 AND csv_identity = ?1
                                     ORDER BY seq_order ASC LIMIT 1",
                                )
                                .ok()?
                                .query_row([csv_id], |r| r.get::<_, String>(0))
                                .optional()
                                .ok()
                                .flatten()
                            })
                            .unwrap_or(owner_id);
                        local_exports.insert(csv_id.to_owned(), owner_id.clone());
                        if owner_id != record_id {
                            let already_dup = dup_owner_tx(&tx, &record_id).as_deref()
                                == Some(owner_id.as_str());
                            let exists_in_db = get_seq_tx(&tx, &record_id).is_some();
                            if !already_dup {
                                set_duplicate_tx(&tx, &record_id, &json!(owner_id))?;
                                durable_changed = true;
                                if let Some(old_dup) = get_payload_tx(&tx, &record_id) {
                                    dirty_buckets.push(DirtyBucket::from_value(&old_dup));
                                }
                            }
                            if !exists_in_db {
                                let order = next_seq_order;
                                next_seq_order += 1;
                                upsert_record_tx(&tx, &record_id, order, record, true)?;
                                durable_changed = true;
                            }
                        }
                    }

                    if let Some(shared_key) = record
                        .get("sharedKey")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    {
                        let mut identities: Vec<String> = record
                            .get("sharedRecordIds")
                            .and_then(Value::as_array)
                            .map(|l| {
                                l.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        if let Some(existing) = local_shared.get(&shared_key) {
                            identities.push(existing.clone());
                        }
                        if get_seq_tx(&tx, &owner_id).is_some() {
                            identities.push(owner_id.clone());
                        }
                        let mut existing: Vec<(String, i64)> = Vec::new();
                        let mut seen = HashSet::new();
                        for cid in &identities {
                            if seen.insert(cid.clone()) {
                                if let Some(seq) = get_seq_tx(&tx, cid) {
                                    existing.push((cid.clone(), seq));
                                }
                            }
                        }
                        if let Ok(mut stmt) = tx.prepare_cached(
                            "SELECT id, seq_order FROM records WHERE shared_key = ?1 ORDER BY seq_order ASC",
                        ) {
                            if let Ok(rows) = stmt.query_map([&shared_key], |r| {
                                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                            }) {
                                for (cid, seq) in rows.flatten() {
                                    if seen.insert(cid.clone()) {
                                        existing.push((cid, seq));
                                    }
                                }
                            }
                        }
                        existing.sort_by_key(|(_, seq)| *seq);
                        owner_id = existing
                            .first()
                            .map(|(id, _)| id.clone())
                            .unwrap_or(owner_id);
                        if is_dup_tx(&tx, &owner_id) {
                            remove_duplicate_tx(&tx, &owner_id)?;
                            if let Some(owner_val) = get_payload_tx(&tx, &owner_id) {
                                dirty_buckets.push(DirtyBucket::from_value(&owner_val));
                            }
                            durable_changed = true;
                        }
                        for (other_id, _) in existing.iter().filter(|(id, _)| *id != owner_id) {
                            let Some(candidate) = get_payload_tx(&tx, other_id) else {
                                continue;
                            };
                            let Some(owner) = get_payload_tx(&tx, &owner_id) else {
                                continue;
                            };
                            let choice = select_usage_snapshot(Some(&owner), &candidate);
                            let updated_owner = keep_identity(&owner, &choice.record);
                            let owner_changed = stringify(&updated_owner) != stringify(&owner);
                            let other_was_dup = dup_owner_tx(&tx, other_id).as_deref()
                                == Some(owner_id.as_str());
                            if choice.issue == Some(CONFLICT) {
                                add_error(&mut errors, CONFLICT);
                                let owner_agent = owner
                                    .get("agent")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned();
                                if !conflicts.contains(&owner_agent) {
                                    conflicts.push(owner_agent);
                                }
                            }
                            if owner_changed {
                                let owner_seq = get_seq_tx(&tx, &owner_id).unwrap_or(next_seq_order);
                                dirty_buckets.push(DirtyBucket::from_value(&owner));
                                dirty_buckets.push(DirtyBucket::from_value(&updated_owner));
                                upsert_record_tx(&tx, &owner_id, owner_seq, &updated_owner, false)?;
                                durable_changed = true;
                            }
                            if !other_was_dup {
                                dirty_buckets.push(DirtyBucket::from_value(&candidate));
                                set_duplicate_tx(&tx, other_id, &json!(owner_id))?;
                                durable_changed = true;
                            }
                        }
                        if owner_id != record_id {
                            let was_dup = dup_owner_tx(&tx, &record_id).as_deref()
                                == Some(owner_id.as_str());
                            if !was_dup {
                                set_duplicate_tx(&tx, &record_id, &json!(owner_id))?;
                                durable_changed = true;
                            }
                            if get_seq_tx(&tx, &record_id).is_none() {
                                let order = next_seq_order;
                                next_seq_order += 1;
                                upsert_record_tx(&tx, &record_id, order, record, true)?;
                                durable_changed = true;
                            }
                        }
                        local_shared.insert(shared_key, owner_id.clone());
                    }

                    let old_pair = get_payload_with_raw_tx(&tx, &owner_id);
                    let old_raw = old_pair.as_ref().map(|(raw, _)| raw.as_str());
                    let old = old_pair.as_ref().map(|(_, val)| val);
                    let replace_stale_workbuddy = agent == "workbuddy"
                        && workbuddy_clean_scan
                        && old.is_some_and(|o| is_stale_workbuddy_pair(o, record));
                    let choice = if replace_stale_workbuddy {
                        select_usage_snapshot(None, record)
                    } else {
                        select_usage_snapshot(old, record)
                    };
                    if let Some(issue) = choice.issue {
                        add_error(&mut errors, issue);
                    }
                    if choice.issue == Some(CONFLICT) {
                        let conflict_agent = old
                            .and_then(|o| o.get("agent"))
                            .and_then(Value::as_str)
                            .or_else(|| record.get("agent").and_then(Value::as_str))
                            .unwrap_or("")
                            .to_owned();
                        if !conflicts.contains(&conflict_agent) {
                            conflicts.push(conflict_agent);
                        }
                    }

                    let mut unchanged_from_old = false;
                    let mut saved = match (old, old_raw) {
                        (Some(old_val), Some(raw_str)) => {
                            if stringify(&choice.record) == raw_str {
                                unchanged_from_old = true;
                                old_val.clone()
                            } else {
                                keep_identity(old_val, &choice.record)
                            }
                        }
                        _ => choice.record,
                    };
                    if record.get("sharedKey").and_then(Value::as_str).is_some()
                        && (saved.get("sharedKey") != record.get("sharedKey")
                            || stringify(saved.get("sharedRecordIds").unwrap_or(&Value::Null))
                                != stringify(record.get("sharedRecordIds").unwrap_or(&Value::Null)))
                    {
                        saved["sharedKey"] = record["sharedKey"].clone();
                        saved["sharedRecordIds"] =
                            record.get("sharedRecordIds").cloned().unwrap_or(Value::Null);
                        unchanged_from_old = false;
                    }
                    if record.get("csvIdentity").and_then(Value::as_str).is_some()
                        && saved.get("csvIdentity") != record.get("csvIdentity")
                    {
                        saved["csvIdentity"] = record["csvIdentity"].clone();
                        unchanged_from_old = false;
                    }

                    let changed_raw = if unchanged_from_old {
                        None
                    } else {
                        let candidate_raw = stringify(&saved);
                        match old_raw {
                            None => Some(candidate_raw),
                            Some(raw_str) if candidate_raw != raw_str => Some(candidate_raw),
                            Some(_) => None,
                        }
                    };
                    if let Some(saved_raw) = changed_raw {
                        if let Some(old_val) = old {
                            dirty_buckets.push(DirtyBucket::from_value(old_val));
                        }
                        dirty_buckets.push(DirtyBucket::from_value(&saved));
                        let owner_seq = match get_seq_tx(&tx, &owner_id) {
                            Some(seq) => seq,
                            None => {
                                let seq = next_seq_order;
                                next_seq_order += 1;
                                seq
                            }
                        };
                        let owner_dup = is_dup_tx(&tx, &owner_id);
                        upsert_record_tx_with_raw(&tx, &owner_id, owner_seq, &saved, &saved_raw, owner_dup)?;
                        durable_changed = true;
                    }
                }

                result.errors = errors.clone();
                result.partial = result.partial || !errors.is_empty();

                for entry in &result.sessions {
                    let key = entry.get("key").and_then(Value::as_str).unwrap_or("");
                    let existing_sess: Option<String> = tx
                        .prepare_cached("SELECT raw_json FROM sessions WHERE session_key = ?1")
                        .ok()
                        .and_then(|mut s| s.query_row([key], |r| r.get(0)).optional().ok().flatten());
                    let existing_val = existing_sess
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok());
                    let mut meta = json!({
                        "agent": agent,
                        "id": entry.get("id"),
                        "cwd": entry.get("cwd").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)
                    });
                    if truthy(entry.get("title")) {
                        meta["title"] = entry["title"].clone();
                    }
                    if truthy(entry.get("at")) {
                        meta["at"] = entry["at"].clone();
                    }
                    let explicit_main = entry.get("isSubagent").and_then(Value::as_bool) == Some(false);
                    let is_sub = if explicit_main {
                        false
                    } else {
                        entry.get("isSubagent").and_then(Value::as_bool).unwrap_or(false)
                            || existing_val.as_ref().and_then(|v| v.get("isSubagent")).and_then(Value::as_bool).unwrap_or(false)
                    };
                    if is_sub {
                        meta["isSubagent"] = json!(true);
                        for field in ["parentKey", "parentId", "subagentRole"] {
                            if let Some(val) = entry
                                .get(field)
                                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                                .or_else(|| existing_val.as_ref().and_then(|v| v.get(field)).filter(|v| v.as_str().is_some_and(|s| !s.is_empty())))
                            {
                                meta[field] = val.clone();
                            }
                        }
                    }
                    let next_raw = stringify(&meta);
                    if existing_sess.as_deref() != Some(next_raw.as_str()) {
                        upsert_session_tx(&tx, key, &meta)?;
                        durable_changed = true;
                    }
                }

                let previous = new_statuses.get(&agent).cloned();
                let delta_override = delta.and_then(|d| d.agent_overrides.get(&agent));
                let (observed_records, coverage_start, coverage_end, field_support, has_non_measured, quality_issues) =
                    if let Some(ov) = delta_override {
                        let mut field_support = Map::new();
                        for (idx, field) in ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"].iter().enumerate() {
                            let known = ov.field_known[idx];
                            field_support.insert(
                                (*field).into(),
                                json!(if known == 0 {
                                    "unobserved"
                                } else if known == ov.observed_records {
                                    "observed-all-records"
                                } else {
                                    "observed-some-records"
                                }),
                            );
                        }
                        let mut qi = Map::new();
                        let mut sorted_qi: Vec<(&String, &u64)> = ov.quality_issues.iter().collect();
                        sorted_qi.sort_by(|a, b| a.0.cmp(b.0));
                        for (q, cnt) in sorted_qi {
                            qi.insert(q.clone(), json!(cnt));
                        }
                        (
                            ov.observed_records,
                            ov.coverage_start.clone(),
                            ov.coverage_end.clone(),
                            field_support,
                            ov.has_non_measured,
                            qi,
                        )
                    } else {
                        let mut times: Vec<String> = result
                            .records
                            .iter()
                            .filter_map(|r| {
                                r.get("timestamp")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned)
                            })
                            .collect();
                        times.sort();
                        let mut field_support = Map::new();
                        for field in ["inputUncached", "output", "cacheRead", "cacheWrite", "reasoning"] {
                            let known = result
                                .records
                                .iter()
                                .filter(|r| {
                                    !truthy(r.get("usageConflict"))
                                        && r.get(field).map(|v| !v.is_null()).unwrap_or(false)
                                })
                                .count();
                            field_support.insert(
                                field.into(),
                                json!(if known == 0 {
                                    "unobserved"
                                } else if known == result.records.len() {
                                    "observed-all-records"
                                } else {
                                    "observed-some-records"
                                }),
                            );
                        }
                        let has_non_measured = result
                            .records
                            .iter()
                            .any(|r| r.get("quality").and_then(Value::as_str) != Some("measured"));
                        let mut quality_issues = Map::new();
                        for record in &result.records {
                            let quality = record.get("quality").and_then(Value::as_str).unwrap_or("");
                            if quality != "measured" {
                                let count = quality_issues
                                    .get(quality)
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                quality_issues.insert(quality.to_owned(), json!(count + 1));
                            }
                        }
                        (
                            result.records.len(),
                            times.first().cloned(),
                            times.last().cloned(),
                            field_support,
                            has_non_measured,
                            quality_issues,
                        )
                    };
                let validation_verified = validation_ref
                    .get(&agent)
                    .and_then(|v| v.get("verified"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let parser_ok = agent != "codex"
                    || validation_ref
                        .get(&agent)
                        .and_then(|v| v.get("parserVersion"))
                        .and_then(Value::as_str)
                        == Some("m1-projection/2");
                let real_sample_verified = validation_verified && parser_ok;
                let status = if !result.detected {
                    "not-detected"
                } else if !result.errors.is_empty() && observed_records == 0 {
                    "error"
                } else if result.partial || has_non_measured {
                    "partial"
                } else if real_sample_verified {
                    "verified"
                } else {
                    "unverified"
                };
                let mut fields = Map::new();
                fields.insert(
                    "totalTokens".into(),
                    json!(if observed_records == 0 {
                        "unobserved"
                    } else {
                        "observed"
                    }),
                );
                for (field, value) in field_support {
                    fields.insert(field, value);
                }
                fields.insert("accountQuota".into(), json!(false));
                fields.insert("actualBill".into(), json!(false));
                let last_success = if !result.errors.is_empty() || result.partial {
                    previous
                        .as_ref()
                        .and_then(|p| p.get("lastSuccess"))
                        .filter(|v| !v.is_null())
                        .cloned()
                        .unwrap_or(Value::Null)
                } else {
                    json!(at)
                };
                let next_status = json!({
                    "schemaVersion": "SourceCapability",
                    "agent": agent,
                    "label": crate::policy::labels().get(&agent).cloned().unwrap_or(Value::Null),
                    "detected": result.detected,
                    "observedRecords": observed_records,
                    "fileCount": result.file_count,
                    "status": status,
                    "lastAttempt": at,
                    "lastSuccess": last_success,
                    "errors": result.errors,
                    "malformedLines": result.skipped,
                    "durationMs": result.duration_ms,
                    "qualityIssues": quality_issues,
                    "parserVersion": format!("{} + tokscale/{}", if agent == "codex" { "m1-projection/2" } else { "m1-projection/1" }, crate::native::TOKSCALE_VERSION),
                    "realSampleVerified": real_sample_verified,
                    "coverageStart": coverage_start.map(|t| json!(t)).unwrap_or_else(|| previous.as_ref().and_then(|p| p.get("coverageStart")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)),
                    "coverageEnd": coverage_end.map(|t| json!(t)).unwrap_or_else(|| previous.as_ref().and_then(|p| p.get("coverageEnd")).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null)),
                    "fields": fields,
                    "nativeVerification": native.get("status").cloned().unwrap_or(Value::Null)
                });
                new_statuses.insert(agent, next_status);
            }

            for agent in &conflicts {
                if let Some(status) = new_statuses.get_mut(agent) {
                    let mut errors: Vec<Value> = status
                        .get("errors")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if !errors.iter().any(|e| e.as_str() == Some(CONFLICT)) {
                        errors.push(json!(CONFLICT));
                    }
                    status["errors"] = Value::Array(errors);
                    status["status"] = json!(if truthy(status.get("detected")) {
                        "partial"
                    } else {
                        "not-detected"
                    });
                    status["lastSuccess"] = previous_success
                        .get(agent)
                        .filter(|v| !v.is_null())
                        .cloned()
                        .unwrap_or(Value::Null);
                }
            }

            for (agent, status) in &new_statuses {
                if durable_status_signature(previous_statuses.get(agent))
                    != durable_status_signature(Some(status))
                {
                    durable_changed = true;
                }
                upsert_status_tx(&tx, agent, status)?;
            }
            if durable_changed {
                let next_sequence = self.state["sequence"].as_i64().unwrap_or(0) + 1;
                set_meta_tx(&tx, "sequence", &json!(next_sequence))?;
                set_meta_tx(&tx, "updatedAt", &json!(at))?;
            }
            tx.commit().map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            Ok(())
        })();

        tx_res?;
        self.next_seq_order = next_seq_order;
        self.state["statuses"] = Value::Object(new_statuses);
        if durable_changed {
            self.state["sequence"] = json!(self.state["sequence"].as_i64().unwrap_or(0) + 1);
            self.state["updatedAt"] = json!(at);
        }
        Ok(())
    }

    pub fn commit_custom(&mut self, source: &Value, records: &[Value]) -> Result<bool, String> {
        let source_id = source.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let old = self
            .state
            .get("customSources")
            .and_then(|s| s.get(source_id))
            .cloned();
        if stringify(old.as_ref().unwrap_or(&Value::Null)) == stringify(source) {
            return Ok(false);
        }
        let updated_at = iso_from_ms(now_ms());
        let next_sequence = self.state["sequence"].as_i64().unwrap_or(0) + 1;
        let d = source.get("diagnostics").cloned().unwrap_or(json!({}));
        let mut errors: Vec<Value> = d
            .get("errors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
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
        let status_name = if !errors.is_empty()
            || records
                .iter()
                .any(|r| r.get("quality").and_then(|v| v.as_str()) != Some("measured"))
        {
            "partial"
        } else {
            "unverified"
        };
        let last_success = if errors.is_empty() {
            json!(updated_at)
        } else {
            self.state["statuses"]
                .get(source_id)
                .and_then(|s| s.get("lastSuccess"))
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(Value::Null)
        };
        let status_val = json!({
            "agent": source_id,
            "status": status_name,
            "lastSuccess": last_success,
            "observedRecords": records.len(),
            "realSampleVerified": false,
            "errors": errors,
            "parserVersion": format!("custom-jsonl/1:{}", source.get("version").and_then(|v| v.as_i64()).unwrap_or(1))
        });

        if truthy(source.get("previous"))
            && old.as_ref().and_then(|o| o.get("version")) != source.get("version")
        {
            if let Some(old) = &old {
                let file = path::join(&[
                    &self.dir,
                    "backups",
                    &format!("custom-{source_id}-{next_sequence}.json"),
                ]);
                atomic(Path::new(&file), old, false)
                    .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
            }
        }
        if self
            .state
            .get("customSources")
            .and_then(|v| v.as_object())
            .map(|m| m.is_empty())
            .unwrap_or(true)
        {
            let suffix: String = rand::random::<[u8; 4]>()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let file = path::join(&[
                &self.dir,
                "backups",
                &format!("statistics-before-custom-v1-{}-{suffix}.json", now_ms()),
            ]);
            self.db.write_full_json_backup(Path::new(&file), &self.state)?;
        }

        let mut next_seq_order = self.next_seq_order;
        self.db.commit_custom_source(
            source_id,
            source,
            records,
            &status_val,
            next_sequence,
            &updated_at,
            &mut next_seq_order,
        )?;
        self.next_seq_order = next_seq_order;
        let mut custom_sources = self
            .state
            .get("customSources")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        custom_sources.insert(source_id.to_owned(), source.clone());
        self.state["customSources"] = Value::Object(custom_sources);
        self.state["statuses"][source_id] = status_val;
        self.state["sequence"] = json!(next_sequence);
        self.state["updatedAt"] = json!(updated_at);
        self.invalidate_snapshot_caches();
        Ok(true)
    }

    pub fn ingest_custom(&mut self, results: &Value) -> Result<(), String> {
        if let Some(entries) = results.as_object() {
            for (id, result) in entries {
                let source = self
                    .state
                    .get("customSources")
                    .and_then(|s| s.get(id))
                    .cloned();
                if let Some(source) = source {
                    if truthy(source.get("enabled")) && !truthy(source.get("archived")) {
                        let mut next = source.as_object().cloned().unwrap_or_default();
                        for key in ["files", "diagnostics", "fileCount"] {
                            if let Some(value) = result.get(key) {
                                next.insert(key.into(), value.clone());
                            }
                        }
                        let records: Vec<Value> = result
                            .get("records")
                            .and_then(|v| v.as_array())
                            .cloned()
                            .unwrap_or_default();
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
        self.overrides_hash.clone()
    }

    pub fn pricing(&mut self, view: Option<&str>) -> Result<Value, String> {
        if view == Some("coverage") {
            let fallback = truthy(self.billing.get("fallback"));
            let floor = truthy(self.billing.get("partialLowerBound"));
            return Ok(if fallback || floor {
                let mut pricing = self.current_pricing();
                let mut acc = valuation::CoverageAcc::default();
                self.db.stream_active_compact(|rec| {
                    acc.add_compact(&mut pricing, &rec);
                })?;
                acc.into_value()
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
                    json!({
                        "provider": &key[..cut],
                        "model": &key[cut + 1..],
                        "rates": rates,
                        "origin": rates.get("provenance").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or(json!("reference-unverified")),
                        "source": rates.get("source").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["source"].clone())
                    }),
                );
            }
        }
        let mut pricing = self.current_pricing();
        // Fast SQLite DISTINCT query returns only ~5-100 distinct model tuples instead of scanning 50k+ rows!
        let distinct_tuples = self.db.distinct_pricing_tuples()?;
        for (agent, provider, model, has_cr, has_cw) in distinct_tuples {
            let key = format!("{provider}/{model}");
            let prov_val = json!(provider);
            let model_val = json!(model);
            let row = models.entry(key).or_insert_with(|| {
                json!({
                    "provider": prov_val,
                    "model": model_val,
                    "rates": {},
                    "origin": "unpriced",
                    "source": null,
                    "numbered": is_identifier(&model_val) && is_identifier(&prov_val)
                })
            });
            let probe_rec = json!({
                "agent": agent,
                "provider": provider,
                "model": model,
                "cacheRead": if has_cr { 1 } else { 0 },
                "cacheWrite": if has_cw { 1 } else { 0 },
            });
            let resolved = pricing.resolve_price(&probe_rec);
            row["observed"] = json!(true);
            let rates = resolved.get("rates").filter(|v| !v.is_null());
            if rates
                .map(|r| r.get("provenance").and_then(|v| v.as_str()) != Some("reference-unverified"))
                .unwrap_or(false)
            {
                row["rates"] = rates.cloned().unwrap_or(Value::Null);
                row["origin"] = resolved.get("origin").cloned().unwrap_or(Value::Null);
                row["target"] = resolved.get("target").cloned().unwrap_or(Value::Null);
            }
        }
        if let Some(entries) = self.overrides.as_object() {
            for (key, rates) in entries {
                let cut = key.find('/').unwrap_or(0);
                let mut row = models
                    .get(key)
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                row.insert("provider".into(), json!(&key[..cut]));
                row.insert("model".into(), json!(&key[cut + 1..]));
                row.insert("rates".into(), rates.clone());
                row.insert("origin".into(), json!("manual"));
                row.insert("source".into(), Value::Null);
                row.insert("numbered".into(), json!(true));
                models.insert(key.clone(), Value::Object(row));
            }
        }
        let observed_rows: Vec<Value> = models
            .values()
            .filter(|row| truthy(row.get("observed")))
            .cloned()
            .collect();
        let suggestions =
            model_aliases::suggest(&observed_rows, &self.model_catalog, &self.overrides);
        let observed: Vec<Value> = observed_rows
            .iter()
            .map(|row| {
                json!({
                    "provider": row.get("provider"),
                    "model": row.get("model"),
                    "target": row.get("target").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null),
                    "priced": !["unpriced", "reference-unverified"].contains(&row.get("origin").and_then(|v| v.as_str()).unwrap_or(""))
                })
            })
            .collect();
        let priced = models
            .values()
            .filter(|row| {
                ![
                    "unpriced",
                    "reference-unverified",
                    "official-thirdparty-unverified",
                ]
                .contains(&row.get("origin").and_then(|v| v.as_str()).unwrap_or(""))
                    && row
                        .get("rates")
                        .and_then(|r| r.get("inputUncached"))
                        .and_then(|v| v.as_f64())
                        .map(|v| v.is_finite())
                        .unwrap_or(false)
                    && row
                        .get("rates")
                        .and_then(|r| r.get("output"))
                        .and_then(|v| v.as_f64())
                        .map(|v| v.is_finite())
                        .unwrap_or(false)
            })
            .count();
        let unpriced = models
            .values()
            .filter(|row| row.get("origin").and_then(|v| v.as_str()) == Some("unpriced"))
            .count();
        let manual = models
            .values()
            .filter(|row| row.get("origin").and_then(|v| v.as_str()) == Some("manual"))
            .count();
        let model_count = models.len();
        let model_rows: Vec<Value> = models
            .into_values()
            .map(|mut row| {
                if let Some(obj) = row.as_object_mut() {
                    let scaled: Map<String, Value> = {
                        let rates = obj.get("rates");
                        FIELDS
                            .iter()
                            .map(|field| {
                                let value = rates
                                    .and_then(|r| r.get(*field))
                                    .and_then(|v| v.as_f64())
                                    .filter(|v| v.is_finite());
                                (
                                    (*field).to_owned(),
                                    value.map(|v| json!(v * 1e6)).unwrap_or(Value::Null),
                                )
                            })
                            .collect()
                    };
                    obj.insert("rates".into(), Value::Object(scaled));
                }
                row
            })
            .collect();
        let version = if self.remote_catalog.is_some() {
            json!(format!(
                "{}+models-dev/1",
                base["version"].as_str().unwrap_or("")
            ))
        } else {
            base["version"].clone()
        };
        Ok(json!({
            "version": version,
            "obtainedAt": self.remote_catalog.as_ref().and_then(|r| r.get("obtainedAt")).filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or_else(|| base["obtainedAt"].clone()),
            "sha256": self.catalog_hash(),
            "overrideSha256": self.override_hash(),
            "basis": base["basis"],
            "source": base["source"],
            "currencies": ["USD"],
            "tiers": base.get("tiers").cloned().unwrap_or(json!({})),
            "billing": self.billing,
            "suggestions": suggestions,
            "observed": observed,
            "counts": {"models": model_count, "priced": priced, "unpriced": unpriced, "manual": manual},
            "models": model_rows
        }))
    }

    pub fn probe(&mut self, entry: &Value) -> Result<Value, String> {
        let value = validate(entry)?;
        let provider = value["provider"]
            .as_str()
            .ok_or("PRICE_IDENTIFIER_INVALID")?;
        let model = value["model"].as_str().ok_or("PRICE_IDENTIFIER_INVALID")?;
        let key = format!("{provider}/{model}");
        let previous = self
            .overrides
            .get(&key)
            .filter(|v| !v.is_null())
            .cloned()
            .or_else(|| {
                self.model_catalog
                    .get(&key)
                    .filter(|v| !v.is_null())
                    .cloned()
            });
        let matching = self
            .db
            .active_record_values_by_provider_model(provider, model)?;
        let affected_records = matching.len() as u64;
        let affected_tokens: f64 = matching
            .iter()
            .map(|r| {
                r.get("totalTokens")
                    .and_then(|v| v.as_f64())
                    .filter(|n| n.is_finite())
                    .unwrap_or(0.0)
            })
            .sum();
        let mut overrides = self.overrides.as_object().cloned().unwrap_or_default();
        overrides.insert(key.clone(), value["rates"].clone());
        let mut pricing = Pricing::new(
            Value::Object(overrides),
            self.model_catalog.clone(),
            self.billing.clone(),
        );
        let coverage = valuation::coverage_of(&mut pricing, &matching);
        let sample = matching.first();
        let mut sample_eval: Option<Eval> = None;
        if let Some(sample) = sample {
            let mut rates = value["rates"].as_object().cloned().unwrap_or_default();
            rates.insert("provenance".into(), json!("manual"));
            rates.insert("billingProvider".into(), value["provider"].clone());
            let mut eval = evaluate(sample, &json!({}), Some(&Value::Object(rates)));
            if eval.lower.is_some() {
                let multiplier = self
                    .billing
                    .get("defaults")
                    .and_then(|d| {
                        d.get(sample.get("agent").and_then(|v| v.as_str()).unwrap_or(""))
                    })
                    .and_then(|d| d.get("multiplier"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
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
                        let value = previous
                            .get(*field)
                            .and_then(|v| v.as_f64())
                            .filter(|v| v.is_finite());
                        (
                            field.to_string(),
                            value.map(|v| json!(v * 1e6)).unwrap_or(Value::Null),
                        )
                    })
                    .collect::<Map<String, Value>>(),
            )
        });
        Ok(json!({
            "key": key,
            "provider": value["provider"],
            "model": value["model"],
            "rates": value["rates"],
            "origin": if self.overrides.get(&key).map(|v| !v.is_null()).unwrap_or(false) { json!("manual") }
                else { previous.as_ref().map(|p| p.get("provenance").filter(|v| crate::normalize::truthy(v)).cloned().unwrap_or(json!("reference-unverified"))).unwrap_or(json!("unpriced")) },
            "previous": previous_rates.unwrap_or(Value::Null),
            "affectedRecords": affected_records,
            "affectedTokens": affected_tokens,
            "coverage": coverage,
            "sample": sample_eval.map(|eval| json!({"reason": eval.reason, "lower": eval.lower, "upper": eval.upper})).unwrap_or(Value::Null)
        }))
    }

    pub fn price_try(&mut self, request: &Value) -> Result<Value, String> {
        let key = request.get("key").and_then(|v| v.as_str()).unwrap_or("");
        let targets = request
            .get("targets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if request.get("key").map(|v| !v.is_string()).unwrap_or(true)
            || targets.len() > 16
            || targets
                .iter()
                .any(|target| !valuation::valid_price_target(target, &self.overrides, &self.model_catalog))
        {
            return Err("PRICE_SETTING_INVALID".to_string());
        }
        let (provider, model) = key.split_once('/').unwrap_or((key, ""));
        let records = self
            .db
            .active_record_values_by_provider_model(provider, model)?;
        let base_pricing = self.current_pricing();
        let current = {
            let mut pricing = base_pricing.clone();
            valuation::coverage_of(&mut pricing, &records)
        };
        let mut results = Vec::new();
        for target in &targets {
            let mut billing = self.billing.as_object().cloned().unwrap_or_default();
            let mut mappings = billing
                .get("mappings")
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_default();
            mappings.insert(key.to_string(), target.clone());
            billing.insert("mappings".into(), Value::Object(mappings));
            let mut pricing = Pricing::new(
                self.overrides.clone(),
                self.model_catalog.clone(),
                Value::Object(billing),
            );
            results.push(json!({
                "target": target,
                "coverage": valuation::coverage_of(&mut pricing, &records)
            }));
        }
        Ok(json!({
            "key": key,
            "manual": self.overrides.get(key).map(|v| !v.is_null()).unwrap_or(false),
            "current": current,
            "results": results
        }))
    }

    pub fn price_plan(&mut self, request: &Value) -> Result<Value, String> {
        let auto = request.get("auto").and_then(|v| v.as_bool()).unwrap_or(true);
        let partial = request
            .get("partial")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let fallback = request.get("fallback").filter(|v| !v.is_null()).cloned();
        if let Some(fallback) = &fallback {
            if !valuation::valid_price_target(fallback, &self.overrides, &self.model_catalog) {
                return Err("PRICE_SETTING_INVALID".to_string());
            }
        }
        let mut before_pricing = self.current_pricing();
        let mut before_acc = valuation::CoverageAcc::default();
        let mut groups: IndexMap<String, Vec<CompactRecord>> = IndexMap::new();
        self.db.stream_active_compact(|record| {
            before_acc.add_compact(&mut before_pricing, &record);
            let key = format!("{}/{}", record.provider, record.model);
            groups.entry(key).or_default().push(record);
        })?;
        let observed: Vec<Value> = groups
            .values()
            .map(|list| {
                json!({
                    "provider": list[0].provider,
                    "model": list[0].model
                })
            })
            .collect();
        let suggestions = model_aliases::suggest(&observed, &self.model_catalog, &self.overrides);
        let plan_overrides = Arc::new(self.overrides.clone());
        let plan_models = Arc::new(self.model_catalog.clone());
        let rules = |billing: &Value| {
            Pricing::from_shared(
                Arc::clone(&plan_overrides),
                Arc::clone(&plan_models),
                Arc::new(billing.clone()),
            )
        };
        let tok_json = |n: f64| -> Value {
            if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
                json!(n as i64)
            } else {
                json!(n)
            }
        };
        let mut base = self.billing.as_object().cloned().unwrap_or_default();
        base.remove("fallback");
        base.remove("partialLowerBound");
        let base = Value::Object(base);
        let mut start = rules(&base);
        let agents_of = |list: &[CompactRecord]| -> Vec<Value> {
            let mut agents: Vec<Value> = Vec::new();
            for record in list {
                let agent = json!(record.agent);
                if !agents.contains(&agent) {
                    agents.push(agent);
                }
            }
            agents
        };
        let mut matched: Vec<Value> = Vec::new();
        let mut undecided: Vec<Value> = Vec::new();
        for (key, list) in &groups {
            let current = valuation::coverage_acc_compact(&mut start, list);
            let open = current.closable_tokens(&FIXABLE);
            if open <= 0.0 {
                continue;
            }
            let candidates: Vec<Value> = if self
                .overrides
                .get(key)
                .map(|v| !v.is_null())
                .unwrap_or(false)
            {
                Vec::new()
            } else {
                suggestions
                    .get(key)
                    .and_then(|s| s.get("candidates"))
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
            };
            let mut whole: Vec<(Value, valuation::CoverageAcc)> = Vec::new();
            for candidate in &candidates {
                let mut billing = base.as_object().cloned().unwrap_or_default();
                let mut mappings = billing
                    .get("mappings")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                mappings.insert(key.clone(), candidate["target"].clone());
                billing.insert("mappings".into(), Value::Object(mappings));
                let mut cand_pricing = rules(&Value::Object(billing));
                let coverage = valuation::coverage_acc_compact(&mut cand_pricing, list);
                if coverage.closable_tokens(&FIXABLE) <= 0.0 && coverage.counted > current.counted {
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
            const OFFICIAL_VENDORS: [&str; 12] = [
                "openai",
                "anthropic",
                "google",
                "deepseek",
                "xiaomi",
                "zai",
                "minimax",
                "alibaba",
                "moonshot",
                "tencent",
                "opencode",
                "qwen",
            ];
            let observed_provider = key.split('/').next().unwrap_or("");
            let pick_single_price =
                |items: &[&(Value, valuation::CoverageAcc)]| -> Option<(Value, valuation::CoverageAcc)> {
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
                let same_provider: Vec<&(Value, valuation::CoverageAcc)> = whole
                    .iter()
                    .filter(|(c, _)| {
                        c.get("provider").and_then(|v| v.as_str()) == Some(observed_provider)
                    })
                    .collect();
                let official_only: Vec<&(Value, valuation::CoverageAcc)> = whole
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
                matched.push(json!({
                    "key": key,
                    "target": candidate["target"],
                    "tokens": tok_json(coverage.counted - current.counted),
                    "lower": if coverage.has_priced { json!(coverage.lower) } else { Value::Null },
                    "agents": agents_of(list)
                }));
            } else {
                let why = if self
                    .overrides
                    .get(key)
                    .map(|v| !v.is_null())
                    .unwrap_or(false)
                {
                    "manual-incomplete"
                } else if prices.len() > 1 {
                    "several-prices"
                } else if !candidates.is_empty() {
                    "no-whole-candidate"
                } else {
                    "no-candidate"
                };
                undecided.push(json!({
                    "key": key,
                    "tokens": tok_json(open),
                    "agents": agents_of(list),
                    "candidates": candidates.len(),
                    "why": why
                }));
            }
        }
        let mut mappings = Map::new();
        if auto {
            for item in &matched {
                mappings.insert(
                    item["key"].as_str().unwrap_or("").to_string(),
                    item["target"].clone(),
                );
            }
        }
        let mut step_a = base.as_object().cloned().unwrap_or_default();
        let mut base_mappings = step_a
            .get("mappings")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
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
            let mut rows: Vec<Value> = matched
                .iter()
                .map(|item| {
                    json!({
                        "key": item["key"],
                        "tokens": item["tokens"],
                        "agents": item["agents"],
                        "candidates": 1,
                        "why": "auto-off"
                    })
                })
                .collect();
            rows.extend(undecided.iter().cloned());
            rows
        };

        let mut p_b = rules(&step_b);
        let mut p_c = rules(&step_c);
        let mut step_b_covs: Vec<valuation::CoverageAcc> = Vec::with_capacity(groups.len());
        let mut step_c_covs: Vec<valuation::CoverageAcc> = Vec::with_capacity(groups.len());
        let mut step_a_covs: Option<Vec<valuation::CoverageAcc>> = if fallback.is_some() {
            let mut p_a = rules(&step_a);
            let mut v = Vec::with_capacity(groups.len());
            for list in groups.values() {
                v.push(valuation::coverage_acc_compact(&mut p_a, list));
            }
            Some(v)
        } else {
            None
        };
        for list in groups.values() {
            step_b_covs.push(valuation::coverage_acc_compact(&mut p_b, list));
            step_c_covs.push(valuation::coverage_acc_compact(&mut p_c, list));
        }
        let gain_from = |from_covs: &[valuation::CoverageAcc],
                         to_covs: &[valuation::CoverageAcc]|
         -> Value {
            let mut models: Vec<Value> = Vec::new();
            let mut tokens = 0.0f64;
            let mut usd = 0.0f64;
            for ((key, list), (a, b)) in groups.iter().zip(from_covs.iter().zip(to_covs.iter())) {
                let more = b.counted - a.counted;
                if more > 0.0 {
                    let added = (if b.has_priced { b.lower } else { 0.0 })
                        - (if a.has_priced { a.lower } else { 0.0 });
                    models.push(json!({
                        "key": key,
                        "tokens": tok_json(more),
                        "lower": added,
                        "agents": agents_of(list)
                    }));
                    tokens += more;
                    usd += added;
                }
            }
            models.sort_by(|a, b| {
                b.get("tokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .total_cmp(&a.get("tokens").and_then(Value::as_f64).unwrap_or(0.0))
            });
            json!({"models": models, "tokens": tok_json(tokens), "lower": usd})
        };
        let before = before_acc.into_value();
        let mut after_acc = valuation::CoverageAcc::default();
        for cov in if partial { &step_c_covs } else { &step_b_covs } {
            after_acc.merge(cov);
        }
        let after = after_acc.into_value();
        let fallback_view = match (&fallback, step_a_covs.take()) {
            (Some(fallback), Some(a_covs)) => {
                let mut view = json!({"target": fallback});
                let gained = gain_from(&a_covs, &step_b_covs);
                if let Value::Object(gained) = gained {
                    for (key, value) in gained {
                        view[&key] = value;
                    }
                }
                view
            }
            _ => Value::Null,
        };
        Ok(json!({
            "before": before,
            "matched": matched,
            "undecided": lefts,
            "fallback": fallback_view,
            "floor": gain_from(&step_b_covs, &step_c_covs),
            "after": after,
            "mappings": mappings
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
        let provider = value["provider"]
            .as_str()
            .ok_or("PRICE_SETTING_INVALID")?;
        let model = value["model"].as_str().ok_or("PRICE_SETTING_INVALID")?;
        let key = format!("{provider}/{model}");
        let mut next = self.overrides.as_object().cloned().unwrap_or_default();
        if remove {
            next.remove(&key);
        } else {
            next.insert(key, value["rates"].clone());
        }
        let next = Value::Object(next);
        valuation::check_price_references(
            &self.billing,
            (&self.overrides, &self.model_catalog),
            (&next, &self.model_catalog),
        )?;
        atomic(
            Path::new(&path::join(&[&self.dir, "pricing.json"])),
            &next,
            false,
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.overrides_hash = sha256_text(&stringify(&next));
        self.overrides = next;
        self.invalidate_snapshot_caches();
        self.db.clear_snapshot_cache();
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
        if value["models"].as_object().map_or(0, Map::len) * 2
            < previous["models"].as_object().map_or(0, Map::len)
        {
            return Err("PRICE_DOWNLOAD_INCOMPLETE".to_owned());
        }
        let previous_models = runtime_catalog::merged(Some(&previous));
        let (verified, _) = checked_catalog(&billing, &overrides, &previous_models, value)?;
        atomic(&dir.join("model-pricing.json"), &verified, false)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        Ok(json!({
            "enabled": billing["autoSync"] == true,
            "lastSuccess": verified["obtainedAt"],
            "builtInAt": verified["obtainedAt"],
            "modelCount": verified["models"].as_object().map_or(0, Map::len)
        }))
    }

    pub fn install_catalog(&mut self, value: &Value) -> Result<(), String> {
        let (verified, models) =
            checked_catalog(&self.billing, &self.overrides, &self.model_catalog, value)?;
        let hash = runtime_catalog::hash(&models);
        atomic(
            Path::new(&path::join(&[&self.dir, "model-pricing.json"])),
            &verified,
            false,
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.remote_catalog = Some(verified);
        self.downloaded_catalog = true;
        self.model_catalog = models;
        self.model_catalog_hash = hash;
        self.invalidate_snapshot_caches();
        self.db.clear_snapshot_cache();
        Ok(())
    }

    pub fn validate_billing(&self, value: &Value, allow_missing: bool) -> Result<Value, String> {
        valuation::validate_billing(
            value,
            &self.overrides,
            &self.model_catalog,
            &self.catalog(),
            allow_missing,
        )
    }

    pub fn set_billing(&mut self, value: &Value) -> Result<Value, String> {
        let next = self.validate_billing(value, false)?;
        atomic(
            Path::new(&path::join(&[&self.dir, "billing.json"])),
            &next,
            false,
        )
        .map_err(|_| "LOCAL_STORAGE_INVALID".to_string())?;
        self.billing_hash = sha256_text(&stringify(&next));
        self.billing = next;
        self.invalidate_snapshot_caches();
        self.db.clear_snapshot_cache();
        self.pricing(None)
    }

    pub fn resume(&self, key: &str) -> Option<String> {
        let meta = self.db.get_session(key)?;
        resume_command(
            meta.get("agent").and_then(|v| v.as_str()).unwrap_or(""),
            Some(&meta),
        )
    }

    pub fn directory(&self, key: &str) -> Option<String> {
        self.db
            .get_session(key)
            .and_then(|meta| {
                meta.get("cwd")
                    .and_then(|v| v.as_str())
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned)
            })
    }

    pub fn clear(&mut self) -> Result<(), String> {
        let next_sequence = self.state["sequence"].as_i64().unwrap_or(0) + 1;
        let cleared_custom = self
            .state
            .get("customSources")
            .and_then(Value::as_object)
            .map(|custom| {
                custom
                    .iter()
                    .map(|(id, source)| {
                        let mut next = source.as_object().cloned().unwrap_or_default();
                        next.insert("files".into(), json!({}));
                        next.insert("previous".into(), Value::Null);
                        (id.clone(), Value::Object(next))
                    })
                    .collect::<Map<String, Value>>()
            });
        self.db
            .clear_ledger_data(next_sequence, cleared_custom.as_ref())?;
        self.state["statuses"] = json!({});
        self.state["sequence"] = json!(next_sequence);
        self.state["updatedAt"] = Value::Null;
        if let Some(custom) = cleared_custom {
            self.state["customSources"] = Value::Object(custom);
        }
        self.next_seq_order = 0;
        self.invalidate_snapshot_caches();
        Ok(())
    }
}

trait ParseJsonStr {
    fn pipe_parse_str(&self) -> Option<String>;
}

impl ParseJsonStr for str {
    fn pipe_parse_str(&self) -> Option<String> {
        serde_json::from_str::<Value>(self)
            .ok()
            .and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
    }
}

pub fn empty_scan() -> Scan {
    sources()
        .into_iter()
        .map(|agent| (agent, Default::default()))
        .collect()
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

pub fn import_legacy_usage_dir(
    target_dir: &Path,
    source_dir: &Path,
) -> Result<LegacyUsageImportReport, String> {
    ensure_ordinary_legacy_path(source_dir, true)?;
    let src_canon =
        std::fs::canonicalize(source_dir).map_err(|_| "LEGACY_USAGE_UNREADABLE".to_owned())?;
    if target_dir.exists() {
        ensure_ordinary_legacy_path(target_dir, true)
            .map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        let tgt_canon =
            std::fs::canonicalize(target_dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
        if src_canon == tgt_canon
            || src_canon.starts_with(&tgt_canon)
            || tgt_canon.starts_with(&src_canon)
        {
            return Err("SOURCE_PRODUCT_OVERLAP".to_owned());
        }
    }
    let src_stats_path = source_dir.join(LEGACY_JSON_FILE);
    ensure_ordinary_legacy_path(&src_stats_path, false)?;
    let mut src_stats = load(&src_stats_path, Value::Null, None, true)
        .map_err(|_| "LEGACY_USAGE_INVALID".to_owned())?;
    if !valid_state(&src_stats) {
        return Err("LEGACY_USAGE_INVALID".to_owned());
    }
    if src_stats
        .get("duplicateIds")
        .map(|v| v.is_null())
        .unwrap_or(true)
    {
        src_stats["duplicateIds"] = json!({});
    }
    if src_stats
        .get("sessions")
        .map(|v| v.is_null())
        .unwrap_or(true)
    {
        src_stats["sessions"] = json!({});
    }

    std::fs::create_dir_all(target_dir).map_err(|_| "LOCAL_STORAGE_INVALID".to_owned())?;
    let mut target_recovered = Vec::new();
    let existing_db = match LedgerDb::open_existing(target_dir, &mut target_recovered)? {
        Some(pair) => Some(pair),
        None => LedgerDb::migrate_from_json(target_dir, &mut target_recovered)?,
    };

    let tgt_stats: Option<Value> = existing_db
        .as_ref()
        .map(|(db, meta)| db.export_full_state_value(&meta.state));

    let src_records = src_stats["records"].as_object().cloned().unwrap_or_default();
    let src_salt = src_stats["salt"].as_str().unwrap_or("").to_owned();
    let tgt_salt = tgt_stats
        .as_ref()
        .and_then(|s| s["salt"].as_str())
        .unwrap_or("")
        .to_owned();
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
            if existing
                .get("duplicateIds")
                .map(|v| v.is_null())
                .unwrap_or(true)
            {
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
    match existing_db {
        Some((mut db, _)) => {
            db.replace_all_from_state(&next_state)?;
        }
        None => {
            let _ = LedgerDb::create_fresh(target_dir, &next_state)?;
        }
    }
    let mut merged_files = vec![DB_FILE.to_owned()];

    if let Some(src_pricing) = read_legacy_json(source_dir, "pricing.json", 4 * 1024 * 1024)? {
        if src_pricing.is_object() {
            let tgt_pricing = load(&target_dir.join("pricing.json"), json!({}), None, false)
                .unwrap_or_else(|_| json!({}));
            let merged = Value::Object(merge_json_objects(&tgt_pricing, &src_pricing, true));
            if atomic(&target_dir.join("pricing.json"), &merged, false).is_ok() {
                merged_files.push("pricing.json".to_owned());
            }
        }
    }

    if let Some(src_billing) = read_legacy_json(source_dir, "billing.json", 4 * 1024 * 1024)? {
        if src_billing.is_object() {
            let tgt_billing_path = target_dir.join("billing.json");
            let mut tgt_billing = load(&tgt_billing_path, default_billing(), None, false)
                .unwrap_or_else(|_| default_billing());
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
                if obj.get("partialLowerBound").is_none()
                    && src_billing.get("partialLowerBound") == Some(&json!(true))
                {
                    obj.insert("partialLowerBound".into(), json!(true));
                }
            }
            if atomic(&tgt_billing_path, &tgt_billing, false).is_ok() {
                merged_files.push("billing.json".to_owned());
            }
        }
    }

    if let Some(src_catalog) = read_legacy_json(source_dir, "model-pricing.json", 16 * 1024 * 1024)?
    {
        if let Ok(verified) = runtime_catalog::verify(&src_catalog) {
            let tgt_path = target_dir.join("model-pricing.json");
            let tgt_catalog = load(&tgt_path, Value::Null, None, false).unwrap_or(Value::Null);
            let src_at = verified
                .get("obtainedAt")
                .and_then(|v| v.as_str())
                .and_then(crate::time::parse_iso)
                .unwrap_or(0);
            let tgt_at = tgt_catalog
                .get("obtainedAt")
                .and_then(|v| v.as_str())
                .and_then(crate::time::parse_iso)
                .unwrap_or(-1);
            if tgt_catalog.is_null() || src_at > tgt_at {
                if atomic(&tgt_path, &verified, false).is_ok() {
                    merged_files.push("model-pricing.json".to_owned());
                }
            }
        }
    }

    if let Some(src_labels) = read_legacy_json(source_dir, "session-labels.json", 8 * 1024 * 1024)?
    {
        if src_labels.get("schemaVersion").and_then(|v| v.as_str()) == Some("SessionLabelsV1") {
            let tgt_path = target_dir.join("session-labels.json");
            let tgt_labels = load(
                &tgt_path,
                json!({"schemaVersion": "SessionLabelsV1", "labels": {}}),
                None,
                false,
            )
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
        let (decode, e2e) = compute_request_tps(Some(9072.0), Some(3169.0), Some(3000.0), false);
        assert_eq!(
            decode, None,
            "sub-second decode span (<1000ms) must not emit decodeTps"
        );
        assert_eq!(e2e, Some(2863.0));

        assert_eq!(
            compute_request_tps(Some(200.0), Some(999.0), None, false),
            (None, None)
        );
        assert_eq!(
            compute_request_tps(Some(200.0), Some(1999.0), Some(1000.0), false),
            (None, Some(100.0))
        );
        assert_eq!(
            compute_request_tps(Some(200.0), Some(2000.0), Some(1000.0), false),
            (Some(200.0), Some(100.0))
        );

        assert_eq!(
            compute_request_tps(Some(100.0), Some(300_000.0), None, false),
            (None, Some(0.333))
        );
        assert_eq!(
            compute_request_tps(Some(100.0), Some(3_600_000.0), None, false),
            (None, Some(0.028))
        );

        assert_eq!(
            compute_request_tps(Some(500.0), Some(5000.0), Some(1000.0), true),
            (None, None)
        );
        assert_eq!(
            compute_request_tps(Some(99.0), Some(5000.0), Some(1000.0), false),
            (None, None)
        );
    }

    #[test]
    fn store_request_logs_end_to_end_enforces_integer_timings_1s_decode_and_slow_rates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store =
            Store::new(dir.path().to_str().expect("utf8 path"), &json!({})).expect("store");
        let base_ts = "2026-11-28T10:00:00Z";
        store
            .replace_state_for_test(&json!({
                "records": {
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
                }
            }))
            .expect("seed records");
        let page = store
            .request_logs(&json!({ "period": "all", "page": 1, "pageSize": 20 }))
            .expect("logs");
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
