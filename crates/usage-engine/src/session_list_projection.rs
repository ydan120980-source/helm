use crate::{
    aggregate::add_perf_fields,
    ledger_db::CompactRecord,
    session_aggregate::add_session_compact,
    session_list::{self, SessionList, MAX_SESSIONS},
    session_list_codec::{self, SessionListBytes},
    sessions::{project_name, resume_command},
    store::Store,
    time::now_ms,
    usage_math::{local_day, start_for},
    usage_projection::Calendar,
    valuation::Pricing,
};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const INVALID_SELECTION: &str = "SESSION_SELECTION_INVALID";
const RECENT_PER_AGENT: usize = 5;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub count: usize,
    pub agents: IndexMap<String, usize>,
    pub date: String,
    pub model: String,
}

fn day_shape(day: &str) -> bool {
    day.len() == 10
        && day.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7) {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

struct Selection<'a> {
    range: &'a str,
    recent: bool,
    global_recent_limit: Option<usize>,
}

impl<'a> TryFrom<&'a Value> for Selection<'a> {
    type Error = String;

    fn try_from(raw: &'a Value) -> Result<Self, Self::Error> {
        let rejected = || INVALID_SELECTION.to_owned();
        let fields = raw.as_object().ok_or_else(rejected)?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "range" | "recent"))
        {
            return Err(rejected());
        }
        let range = match fields.get("range") {
            None => "all",
            Some(value) => value
                .as_str()
                .filter(|range| matches!(*range, "today" | "7" | "30" | "all"))
                .ok_or_else(rejected)?,
        };
        let recent = match fields.get("recent") {
            None => false,
            Some(value) => value.as_bool().ok_or_else(rejected)?,
        };
        Ok(Self {
            range,
            recent,
            global_recent_limit: None,
        })
    }
}

struct Group {
    agent: String,
    start: String,
    end: String,
    records: Vec<CompactRecord>,
    meta_only: bool,
}

fn window(from: &str, to: &str, all: bool, day: &str) -> bool {
    all || (from <= day && day <= to)
}

fn lexical(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

struct ModelStatAcc {
    provider: String,
    model: String,
    total_tokens: f64,
    records: f64,
    buckets: [Option<f64>; 5],
    estimated_cost_usd: Option<f64>,
    estimated_cost_upper_usd: Option<f64>,
    perf: Map<String, Value>,
}

fn project(
    store: &Store,
    mut pricing: Pricing,
    selection: Selection<'_>,
) -> Result<(Value, impl Iterator<Item = Value>), String> {
    let timezone = crate::time::normalize_timezone_name(
        iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_owned()),
    );
    let today = local_day(&timezone, now_ms());
    let from = start_for(&today, selection.range, None);
    let all = selection.range == "all";
    let mut calendar = Calendar::new(&timezone);
    let mut groups = IndexMap::<String, Group>::new();
    let mut unattributed = IndexMap::<String, IndexMap<String, u64>>::new();
    let saved = if selection.recent || selection.global_recent_limit.is_some() {
        if selection.global_recent_limit.is_none() {
            store.db().stream_unattributed_timestamps(|ag, ts_ms| {
                let date = calendar.at_ms(ts_ms).0;
                if window(&from, &today, all, &date) {
                    *unattributed.entry(ag).or_default().entry(date).or_default() += 1;
                }
            })?;
        }
        for span in store.db().query_session_spans()? {
            groups.insert(
                span.session_key,
                Group {
                    agent: span.agent,
                    start: span.start,
                    end: span.end,
                    records: Vec::new(),
                    meta_only: false,
                },
            );
        }
        if let Some(limit) = selection.global_recent_limit {
            for (key, agent, stamp) in store.db().query_recent_meta_sessions(limit)? {
                groups.entry(key).or_insert_with(|| Group {
                    agent,
                    start: stamp.clone(),
                    end: stamp,
                    records: Vec::new(),
                    meta_only: true,
                });
            }
        }
        let mut ordered: Vec<_> = groups.into_iter().collect();
        ordered.sort_by(|(_, left), (_, right)| right.end.cmp(&left.end));
        if let Some(limit) = selection.global_recent_limit {
            groups = ordered.into_iter().take(limit).collect();
        } else {
            let mut counts = HashMap::<String, usize>::new();
            groups = ordered
                .into_iter()
                .filter(|(_, group)| {
                    let count = counts.entry(group.agent.clone()).or_default();
                    *count += 1;
                    *count <= RECENT_PER_AGENT
                })
                .collect();
        }
        let all_selected_keys: Vec<String> = groups.keys().cloned().collect();
        let record_keys: Vec<String> = groups
            .iter()
            .filter(|(_, g)| !g.meta_only)
            .map(|(k, _)| k.clone())
            .collect();
        store.db().stream_active_compact_for_sessions(&record_keys, |rec| {
            if let Some(sk) = rec.session_key.as_deref() {
                if let Some(group) = groups.get_mut(sk) {
                    group.records.push(rec);
                }
            }
        })?;
        store.db().get_sessions_by_keys(&all_selected_keys)?
    } else {
        let saved = store.db().all_sessions()?;
        store.db().stream_active_compact(|rec| {
            if let Some(key) = rec.session_key.as_deref().filter(|k| !k.is_empty()) {
                let group = groups.entry(key.to_owned()).or_insert_with(|| Group {
                    agent: rec.agent.clone(),
                    start: rec.timestamp.clone(),
                    end: rec.timestamp.clone(),
                    records: Vec::new(),
                    meta_only: false,
                });
                if rec.timestamp < group.start {
                    group.start = rec.timestamp.clone();
                }
                if rec.timestamp > group.end {
                    group.end = rec.timestamp.clone();
                }
                group.records.push(rec);
            } else {
                let date = calendar.at_ms(rec.ts_ms).0;
                if window(&from, &today, all, &date) {
                    *unattributed
                        .entry(rec.agent)
                        .or_default()
                        .entry(date)
                        .or_default() += 1;
                }
            }
        })?;
        for (key, meta) in &saved {
            let Some(stamp) = meta["at"].as_str().filter(|stamp| !stamp.is_empty()) else {
                continue;
            };
            groups.entry(key.clone()).or_insert_with(|| Group {
                agent: meta["agent"].as_str().unwrap_or_default().to_owned(),
                start: stamp.to_owned(),
                end: stamp.to_owned(),
                records: Vec::new(),
                meta_only: true,
            });
        }
        saved
    };

    let unattributed: Map<_, _> = unattributed
        .into_iter()
        .map(|(agent, days)| {
            (
                agent,
                Value::Object(
                    days.into_iter()
                        .map(|(date, count)| (date, json!(count)))
                        .collect(),
                ),
            )
        })
        .collect();
    let header = json!({
        "schemaVersion": "SessionListV1", "sequence": store.state["sequence"], "timezone": timezone,
        "today": today, "unattributed": unattributed
    });
    let mut rename_cache: HashMap<String, Option<String>> = HashMap::new();
    let rows = groups.into_iter().map(move |(key, group)| {
        let mut entries = IndexSet::<String>::new();
        let mut models = IndexSet::<String>::new();
        let mut days = Map::new();
        let mut row_perf = Map::new();
        let mut model_acc = IndexMap::<(String, String), ModelStatAcc>::new();
        if group.meta_only {
            let date = calendar.at(&group.start).0;
            if window(&from, &today, all, &date) {
                days.insert(date.to_owned(), json!({"date": date}));
            }
        }
        for record in &group.records {
            if !record.entry.is_empty() {
                entries.insert(record.entry.clone());
            }
            if !record.model.is_empty() {
                models.insert(record.model.clone());
            }
            let estimate = pricing.estimate_compact(record);
            add_perf_fields(
                &mut row_perf,
                record.duration_ms,
                record.first_token_ms,
                record.output,
                record.usage_conflict,
            );
            let prov = if record.provider.is_empty() {
                "unknown"
            } else {
                record.provider.as_str()
            };
            let mdl = if record.model.is_empty() {
                "模型未记录"
            } else {
                record.model.as_str()
            };
            let acc_key = (prov.to_owned(), mdl.to_owned());
            let acc = model_acc.entry(acc_key).or_insert_with(|| ModelStatAcc {
                provider: prov.to_owned(),
                model: mdl.to_owned(),
                total_tokens: 0.0,
                records: 0.0,
                buckets: [Some(0.0); 5],
                estimated_cost_usd: None,
                estimated_cost_upper_usd: None,
                perf: Map::new(),
            });
            acc.total_tokens += record.total_tokens;
            acc.records += 1.0;
            let conflict = record.usage_conflict;
            for (slot, incoming) in acc.buckets.iter_mut().zip([
                record.input_uncached,
                record.output,
                record.cache_read,
                record.cache_write,
                record.reasoning,
            ]) {
                let incoming = incoming.filter(|v| v.is_finite());
                *slot = match (*slot, incoming) {
                    (Some(a), Some(b)) if !conflict => Some(a + b),
                    _ => None,
                };
            }
            if let Some(lower) = estimate.eval.lower.filter(|v| v.is_finite()) {
                let upper = estimate.eval.upper.filter(|v| v.is_finite()).unwrap_or(0.0);
                acc.estimated_cost_usd = Some(acc.estimated_cost_usd.unwrap_or(0.0) + lower);
                acc.estimated_cost_upper_usd =
                    Some(acc.estimated_cost_upper_usd.unwrap_or(0.0) + upper);
            }
            add_perf_fields(
                &mut acc.perf,
                record.duration_ms,
                record.first_token_ms,
                record.output,
                record.usage_conflict,
            );
            let date = calendar.at_ms(record.ts_ms).0;
            if window(&from, &today, all, &date) {
                add_session_compact(&mut days, &date, record, &estimate);
            }
        }
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_by(|l, r| lexical(l, r));
        let mut models: Vec<_> = models.into_iter().collect();
        models.sort_by(|l, r| lexical(l, r));
        let mut days: Vec<_> = days.into_iter().collect();
        days.sort_by(|(left, _), (right, _)| left.cmp(right));
        let days: Vec<_> = days.into_iter().map(|(_, day)| day).collect();
        let mut model_stats_vec: Vec<_> = model_acc.into_values().collect();
        model_stats_vec.sort_by(|left, right| {
            right
                .total_tokens
                .partial_cmp(&left.total_tokens)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| lexical(&left.provider, &right.provider))
                .then_with(|| lexical(&left.model, &right.model))
        });
        let model_stats: Vec<Value> = model_stats_vec
            .into_iter()
            .map(|acc| {
                let mut item = json!({
                    "provider": acc.provider,
                    "model": acc.model,
                    "totalTokens": acc.total_tokens,
                    "records": acc.records,
                    "inputUncached": acc.buckets[0],
                    "output": acc.buckets[1],
                    "cacheRead": acc.buckets[2],
                    "cacheWrite": acc.buckets[3],
                    "reasoning": acc.buckets[4],
                    "estimatedCostUsd": acc.estimated_cost_usd,
                    "estimatedCostUpperUsd": acc.estimated_cost_upper_usd,
                });
                if !acc.perf.is_empty() {
                    item["perf"] = Value::Object(acc.perf);
                }
                item
            })
            .collect();
        let meta = saved
            .get(&key)
            .filter(|meta| meta["agent"] == group.agent)
            .unwrap_or(&Value::Null);
        let raw_parent_key = meta["parentKey"]
            .as_str()
            .filter(|pk| !pk.is_empty() && *pk != key);
        // Break any direct or short cycle (e.g. legacy poisoned parent <-> child pointers).
        let parent_key = raw_parent_key.filter(|pk| {
            let mut cursor = Some(*pk);
            for _ in 0..8 {
                let Some(cur) = cursor else { break };
                if cur == key {
                    return false;
                }
                cursor = saved
                    .get(cur)
                    .filter(|m| m["agent"] == group.agent)
                    .and_then(|m| m["parentKey"].as_str())
                    .filter(|next| !next.is_empty());
            }
            true
        });
        let parent_meta = parent_key
            .and_then(|pk| saved.get(pk))
            .filter(|pm| pm["agent"] == group.agent);
        let raw_cwd = meta["cwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| parent_meta.and_then(|pm| pm["cwd"].as_str()).filter(|s| !s.is_empty()));
        let remapped_cwd = raw_cwd.and_then(|cwd| {
            let cache_key = cwd.to_ascii_lowercase();
            rename_cache
                .entry(cache_key)
                .or_insert_with(|| {
                    project_workspace::resolve_renamed_repo_root(std::path::Path::new(cwd))
                        .map(|(canonical, _)| canonical.to_string_lossy().to_string())
                })
                .clone()
        });
        let effective_cwd = remapped_cwd.as_deref().or(raw_cwd);
        let mut row = json!({
            "key": key, "agent": group.agent, "entries": entries, "models": models, "start": group.start, "end": group.end,
            "id": meta["id"], "cwd": effective_cwd, "title": meta["title"], "project": project_name(effective_cwd),
            "resumable": resume_command(&group.agent, Some(meta)).is_some(), "days": days
        });
        if meta["isSubagent"].as_bool() == Some(true) || parent_key.is_some() {
            row["isSubagent"] = json!(true);
        }
        if let Some(pk) = parent_key {
            row["parentKey"] = json!(pk);
        }
        if let Some(pid) = meta["parentId"].as_str().filter(|s| !s.is_empty()) {
            if parent_key.is_some() || meta["isSubagent"].as_bool() == Some(true) {
                row["parentId"] = json!(pid);
            }
        }
        if let Some(role) = meta["subagentRole"].as_str().filter(|s| !s.is_empty()) {
            if parent_key.is_some() || meta["isSubagent"].as_bool() == Some(true) {
                row["subagentRole"] = json!(role);
            }
        }
        if !row_perf.is_empty() {
            row["perf"] = Value::Object(row_perf);
        }
        if !model_stats.is_empty() {
            row["modelStats"] = Value::Array(model_stats);
        }
        row
    });
    Ok((header, rows))
}

impl Store {
    pub fn session_summary(&self, selection: &Value) -> Result<SessionSummary, String> {
        let rejected = || INVALID_SELECTION.to_owned();
        let selection = selection.as_object().ok_or_else(rejected)?;
        let option = |key| {
            selection
                .get(key)
                .map(|value| value.as_str().ok_or_else(rejected))
                .transpose()
        };
        let timezone = crate::time::normalize_timezone_name(
            iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_owned()),
        );
        let today = local_day(&timezone, now_ms());
        let date = option("date")?.unwrap_or(&today);
        let selected_agent = option("agent")?.unwrap_or("all");
        let model = option("model")?.unwrap_or("all");
        if !day_shape(date)
            || model.encode_utf16().count() > 180
            || (selected_agent != "all" && self.catalog().get(selected_agent).is_none())
        {
            return Err(rejected());
        }
        // The model filter applies to the session across its lifetime. The date
        // still needs at least one ledger row for that session, of any model.
        let by_agent = self
            .db()
            .query_session_summary(&timezone, date, selected_agent, model)?;
        Ok(SessionSummary {
            count: by_agent.values().sum(),
            agents: by_agent,
            date: date.to_owned(),
            model: model.to_owned(),
        })
    }

    /// Project saved session facts only; never open a transcript or export the raw identity.
    pub fn session_list(&mut self, selection: &Value) -> Result<SessionList, String> {
        let selected = Selection::try_from(selection)?;
        let pricing = self.current_pricing();
        let catalog = self.catalog();
        let catalog = catalog
            .as_object()
            .ok_or_else(|| session_list::InvalidSessionList.to_string())?;
        let (header, rows) = project(self, pricing, selected)?;
        let mut output =
            session_list::select_header(&header, catalog).map_err(|error| error.to_string())?;
        for row in rows {
            if output.sessions.len() >= MAX_SESSIONS {
                return Err(session_list::InvalidSessionList.to_string());
            }
            output
                .sessions
                .push(session_list::select_row(&row, catalog).map_err(|error| error.to_string())?);
        }
        Ok(output)
    }

    /// Fast top-N global recent session projection for compact mini-window cache without scanning all sessions.
    pub fn recent_sessions_for_mini(&mut self, max_sessions: usize) -> Result<SessionList, String> {
        let selected = Selection {
            range: "all",
            recent: false,
            global_recent_limit: Some(max_sessions),
        };
        let pricing = self.current_pricing();
        let catalog = self.catalog();
        let catalog = catalog
            .as_object()
            .ok_or_else(|| session_list::InvalidSessionList.to_string())?;
        let (header, rows) = project(self, pricing, selected)?;
        let mut output =
            session_list::select_header(&header, catalog).map_err(|error| error.to_string())?;
        for row in rows {
            if output.sessions.len() >= MAX_SESSIONS {
                return Err(session_list::InvalidSessionList.to_string());
            }
            output
                .sessions
                .push(session_list::select_row(&row, catalog).map_err(|error| error.to_string())?);
        }
        Ok(output)
    }

    /// Encode one projected row at a time without keeping a separate session list or cache.
    pub fn session_list_packed(&mut self, selection: &Value) -> Result<SessionListBytes, String> {
        let selected = Selection::try_from(selection)?;
        let pricing = self.current_pricing();
        let catalog = self.catalog();
        let (header, rows) = project(self, pricing, selected)?;
        session_list_codec::pack_iterable(&header, rows, Some(&catalog))
            .map_err(|error| error.to_string())
    }

    /// Lightweight single-pass aggregation of sessions that carry a `cwd` for project
    /// commit/worktree attribution without constructing full day-by-day `SessionList` rows.
    pub fn session_attribution_summaries(&mut self) -> Result<Vec<SessionAttributionSummary>, String> {
        let cwd_map = self.db().session_cwd_map()?;
        if cwd_map.is_empty() {
            return Ok(Vec::new());
        }
        let mut pricing = self.current_pricing();
        struct Acc {
            agent: String,
            cwd: String,
            first_model: Option<String>,
            start_ms: i64,
            end_ms: i64,
            tokens: f64,
            cost_usd: f64,
        }
        let mut by_key: HashMap<String, Acc> = HashMap::new();
        self.db().stream_active_compact(|record| {
            let Some(ref key) = record.session_key else {
                return;
            };
            let Some((meta_agent, Some(cwd))) = cwd_map.get(key) else {
                return;
            };
            if cwd.is_empty() || meta_agent != &record.agent {
                return;
            }
            let est = pricing.estimate_compact(&record);
            let cost = est.eval.lower.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
            let entry = by_key.entry(key.clone()).or_insert_with(|| Acc {
                agent: record.agent.clone(),
                cwd: cwd.clone(),
                first_model: None,
                start_ms: record.ts_ms,
                end_ms: record.ts_ms,
                tokens: 0.0,
                cost_usd: 0.0,
            });
            if record.ts_ms < entry.start_ms {
                entry.start_ms = record.ts_ms;
            }
            if record.ts_ms > entry.end_ms {
                entry.end_ms = record.ts_ms;
            }
            entry.tokens += record.total_tokens;
            entry.cost_usd += cost;
            if !record.model.is_empty() {
                match &mut entry.first_model {
                    None => entry.first_model = Some(record.model.clone()),
                    Some(cur) if lexical(&record.model, cur) == std::cmp::Ordering::Less => {
                        *cur = record.model.clone();
                    }
                    _ => {}
                }
            }
        })?;
        Ok(by_key
            .into_iter()
            .map(|(session_key, acc)| SessionAttributionSummary {
                session_key,
                agent: acc.agent,
                model: acc.first_model.unwrap_or_default(),
                cwd: acc.cwd,
                start_ms: acc.start_ms,
                end_ms: acc.end_ms,
                tokens: acc.tokens.round().max(0.0) as u64,
                cost_usd: acc.cost_usd,
            })
            .collect())
    }
}

#[derive(Debug, Clone)]
pub struct SessionAttributionSummary {
    pub session_key: String,
    pub agent: String,
    pub model: String,
    pub cwd: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tokens: u64,
    pub cost_usd: f64,
}
