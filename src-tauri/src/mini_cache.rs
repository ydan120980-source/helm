//! Ultra-compact in-memory summary for the mini-window and DIY widgets.
//!
//! Populated before the heavy ledger `Store` is released on close-to-mini,
//! allowing the mini-window to render quota, stats, and all 14 `@ui/kit`
//! widgets with zero disk reads and without reopening the ledger.

use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
};
use usage_engine::{
    store::Store,
    time::{iso_from_ms, now_ms},
};

const MAX_DAILY_DAYS: usize = 185;
const MAX_HOURLY_ROWS: usize = 512;
const MAX_RECENT_SESSIONS: usize = 6;

#[derive(Clone, Default)]
pub struct MiniCache {
    summary: Arc<Mutex<Option<Value>>>,
}

#[derive(Debug, Default)]
pub struct MiniSessionsInput {
    pub today_sessions: usize,
    pub total_sessions: usize,
    pub recent_sessions: Vec<Value>,
}

impl MiniCache {
    pub fn store_from_snapshot(
        &self,
        snapshot: &Value,
        sessions: MiniSessionsInput,
        collection_enabled: bool,
        collecting: bool,
        checked_at: Option<&str>,
    ) {
        let projected = project_mini_summary(
            snapshot,
            sessions,
            collection_enabled,
            collecting,
            checked_at,
        );
        if let Ok(mut slot) = self.summary.lock() {
            *slot = Some(projected);
        }
    }

    pub fn get(&self) -> Option<Value> {
        self.summary.lock().ok().and_then(|slot| slot.clone())
    }
}

/// Projects accurate local-timezone today session count and recent sessions from a live `Store`,
/// using `session_summary` and `session_list` (since raw `store.state["sessions"]` omits `end`/`days`).
pub fn project_sessions_from_store(store: &mut Store) -> MiniSessionsInput {
    let today_sessions = store
        .session_summary(&json!({}))
        .map(|summary| summary.count)
        .unwrap_or(0);
    let total_meta = store
        .state
        .get("sessions")
        .and_then(Value::as_object)
        .map_or(0, |map| map.len());

    let list = store
        .session_list(&json!({"range": "30d"}))
        .ok()
        .filter(|list| !list.sessions.is_empty())
        .or_else(|| store.session_list(&json!({})).ok());

    let Some(mut list) = list else {
        return MiniSessionsInput {
            today_sessions,
            total_sessions: total_meta,
            recent_sessions: Vec::new(),
        };
    };

    let total_sessions = total_meta.max(list.sessions.len());
    list.sessions.sort_by(|a, b| b.end.cmp(&a.end));
    let recent_sessions = list
        .sessions
        .into_iter()
        .take(MAX_RECENT_SESSIONS)
        .map(|row| {
            let project = row
                .project
                .as_deref()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    row.cwd.as_deref().and_then(|cwd| {
                        cwd.trim_end_matches(['/', '\\'])
                            .rsplit(['/', '\\'])
                            .next()
                            .filter(|s| !s.is_empty())
                    })
                })
                .unwrap_or("未知项目")
                .to_owned();
            let models: Vec<String> = row.models.into_iter().take(2).collect();
            let days: Vec<Value> = row
                .days
                .into_iter()
                .map(|day| {
                    json!({
                        "date": day.date,
                        "totalTokens": day.total_tokens.round(),
                        "inputUncached": round_int_opt(day.input_uncached),
                        "output": round_int_opt(day.output),
                        "cacheRead": round_int_opt(day.cache_read),
                        "cacheWrite": round_int_opt(day.cache_write),
                        "pricedTokens": day.priced_tokens.round(),
                        "estimatedCostUsd": round_opt(day.estimated_cost_usd),
                        "estimatedCostUpperUsd": round_opt(day.estimated_cost_upper_usd),
                    })
                })
                .collect();
            json!({
                "key": row.key,
                "agent": row.agent,
                "title": row.title,
                "project": project,
                "cwd": row.cwd.unwrap_or_default(),
                "models": models,
                "start": row.start,
                "end": row.end,
                "days": days,
            })
        })
        .collect();

    MiniSessionsInput {
        today_sessions,
        total_sessions,
        recent_sessions,
    }
}

#[derive(Default)]
struct Bucket {
    total_tokens: f64,
    input_uncached: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    priced_tokens: f64,
    cost_lower: Option<f64>,
    cost_upper: Option<f64>,
    top_model: Option<(String, f64)>,
}

impl Bucket {
    fn add_row(&mut self, row: &Value) {
        let total = row["totalTokens"].as_f64().unwrap_or(0.0);
        self.total_tokens += total;
        add_opt(&mut self.input_uncached, row["inputUncached"].as_f64());
        add_opt(&mut self.output, row["output"].as_f64());
        add_opt(&mut self.cache_read, row["cacheRead"].as_f64());
        add_opt(&mut self.cache_write, row["cacheWrite"].as_f64());
        self.priced_tokens += row["pricedTokens"].as_f64().unwrap_or(0.0);
        let lower = row["estimatedCostUsd"].as_f64();
        let upper = row["estimatedCostUpperUsd"].as_f64().or(lower);
        add_opt(&mut self.cost_lower, lower);
        add_opt(&mut self.cost_upper, upper);
        if let Some(model) = row["model"].as_str().filter(|m| !m.is_empty()) {
            let replace = self
                .top_model
                .as_ref()
                .is_none_or(|(_, best)| total > *best);
            if replace {
                self.top_model = Some((model.to_owned(), total));
            }
        }
    }
}

fn add_opt(target: &mut Option<f64>, incoming: Option<f64>) {
    if let Some(value) = incoming.filter(|v| v.is_finite()) {
        *target = Some(target.unwrap_or(0.0) + value);
    }
}

fn round_opt(value: Option<f64>) -> Value {
    match value {
        Some(v) if v.is_finite() => json!((v * 1_000_000.0).round() / 1_000_000.0),
        _ => Value::Null,
    }
}

fn round_int_opt(value: Option<f64>) -> Value {
    match value {
        Some(v) if v.is_finite() => json!(v.round()),
        _ => Value::Null,
    }
}

/// Projects a full usage snapshot into an ultra-compact (~6-10 KB) summary
/// preserving exact token/cost/unknown semantics (never fabricating 0 for null).
pub fn project_mini_summary(
    snapshot: &Value,
    sessions: MiniSessionsInput,
    collection_enabled: bool,
    collecting: bool,
    checked_at: Option<&str>,
) -> Value {
    let today = snapshot["today"].as_str().unwrap_or("").to_owned();
    let daily_in = snapshot["daily"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let hourly_in = snapshot["hourly"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let sources_in = snapshot["sources"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);

    let mut all_time = Bucket::default();
    let mut all_agents: HashSet<String> = HashSet::new();
    let mut today_agents: HashSet<String> = HashSet::new();
    let mut daily_map: BTreeMap<(String, String), Bucket> = BTreeMap::new();
    let mut distinct_dates: BTreeMap<String, ()> = BTreeMap::new();

    for row in daily_in {
        let date = row["date"].as_str().unwrap_or("");
        let agent = row["agent"].as_str().unwrap_or("");
        if date.is_empty() || agent.is_empty() {
            continue;
        }
        all_time.add_row(row);
        all_agents.insert(agent.to_owned());
        if date == today && row["totalTokens"].as_f64().unwrap_or(0.0) > 0.0 {
            today_agents.insert(agent.to_owned());
        }
        distinct_dates.insert(date.to_owned(), ());
        daily_map
            .entry((date.to_owned(), agent.to_owned()))
            .or_default()
            .add_row(row);
    }

    let cutoff_date = if distinct_dates.len() > MAX_DAILY_DAYS {
        distinct_dates
            .keys()
            .nth(distinct_dates.len() - MAX_DAILY_DAYS)
            .cloned()
    } else {
        None
    };

    let daily: Vec<Value> = daily_map
        .into_iter()
        .filter(|((date, _), _)| cutoff_date.as_deref().is_none_or(|cut| date.as_str() >= cut))
        .map(|((date, agent), b)| {
            json!({
                "date": date,
                "agent": agent,
                "model": b.top_model.map(|(m, _)| m).unwrap_or_default(),
                "totalTokens": b.total_tokens.round(),
                "inputUncached": round_int_opt(b.input_uncached),
                "output": round_int_opt(b.output),
                "cacheRead": round_int_opt(b.cache_read),
                "cacheWrite": round_int_opt(b.cache_write),
                "pricedTokens": b.priced_tokens.round(),
                "estimatedCostUsd": round_opt(b.cost_lower),
                "estimatedCostUpperUsd": round_opt(b.cost_upper),
            })
        })
        .collect();

    let mut hourly_map: BTreeMap<(String, u64, String), Bucket> = BTreeMap::new();
    for row in hourly_in {
        let date = row["date"].as_str().unwrap_or("");
        let agent = row["agent"].as_str().unwrap_or("");
        let Some(hour) = row["hour"].as_u64().filter(|h| *h < 24) else {
            continue;
        };
        if date.is_empty() || agent.is_empty() {
            continue;
        }
        hourly_map
            .entry((date.to_owned(), hour, agent.to_owned()))
            .or_default()
            .add_row(row);
    }
    let hourly_len = hourly_map.len();
    let skip_hourly = hourly_len.saturating_sub(MAX_HOURLY_ROWS);
    let hourly: Vec<Value> = hourly_map
        .into_iter()
        .skip(skip_hourly)
        .map(|((date, hour, agent), b)| {
            json!({
                "date": date,
                "hour": hour,
                "agent": agent,
                "totalTokens": b.total_tokens.round(),
                "pricedTokens": b.priced_tokens.round(),
                "estimatedCostUsd": round_opt(b.cost_lower),
                "estimatedCostUpperUsd": round_opt(b.cost_upper),
            })
        })
        .collect();

    let sources: Vec<Value> = sources_in
        .iter()
        .filter_map(|s| {
            let agent = s["agent"].as_str()?;
            Some(json!({
                "agent": agent,
                "status": s["status"].as_str().unwrap_or("ok"),
                "observedRecords": s["observedRecords"].as_u64().unwrap_or(0),
            }))
        })
        .collect();

    let MiniSessionsInput {
        today_sessions,
        total_sessions,
        recent_sessions,
    } = sessions;

    json!({
        "today": if today.is_empty() { Value::Null } else { json!(today) },
        "collectedAt": checked_at
            .map(str::to_owned)
            .or_else(|| snapshot["collectedAt"].as_str().map(str::to_owned))
            .unwrap_or_else(|| iso_from_ms(now_ms())),
        "collection": {
            "enabled": collection_enabled,
            "collecting": collecting,
            "checkedAt": checked_at.or_else(|| snapshot["collectedAt"].as_str()),
            "error": Value::Null
        },
        "allTime": {
            "totalTokens": all_time.total_tokens.round(),
            "inputUncached": round_int_opt(all_time.input_uncached),
            "output": round_int_opt(all_time.output),
            "cacheRead": round_int_opt(all_time.cache_read),
            "cacheWrite": round_int_opt(all_time.cache_write),
            "pricedTokens": all_time.priced_tokens.round(),
            "estimatedCostUsd": round_opt(all_time.cost_lower),
            "estimatedCostUpperUsd": round_opt(all_time.cost_upper),
            "activeAgents": all_agents.len(),
            "sessions": total_sessions
        },
        "todayActiveAgents": today_agents.len(),
        "todaySessions": today_sessions,
        "daily": daily,
        "hourly": hourly,
        "sources": sources,
        "recentSessions": recent_sessions,
    })
}

/// Reclaims idle allocator pages and trims the Windows process working set
/// when transitioning into extreme lightweight mode.
#[cfg(windows)]
pub fn reclaim_process_memory() {
    #[cfg(not(test))]
    {
        unsafe extern "C" {
            fn mi_collect(force: bool);
        }
        // SAFETY: mimalloc is our global allocator; mi_collect(true) safely
        // releases unused segments back to the OS.
        unsafe { mi_collect(true) };
    }
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: Passing usize::MAX for both min and max asks Windows to trim
    // pages out of the current process working set without restricting future growth.
    let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

#[cfg(not(windows))]
pub fn reclaim_process_memory() {}

/// Returns the current host process private/working-set footprint in MiB (rounded to 0.1 MiB),
/// so the mini-window displays real measured RAM rather than a hardcoded number.
#[cfg(windows)]
pub fn process_memory_mb() -> Option<f64> {
    use std::mem::{size_of, zeroed};
    use windows::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { zeroed() };
    counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: `counters` is properly sized and owned on the stack for the duration of the call.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            counters.cb,
        )
    }
    .as_bool();
    if !ok {
        return None;
    }
    let bytes = if counters.PrivateUsage > 0 {
        counters.PrivateUsage
    } else {
        counters.WorkingSetSize
    };
    let mb = bytes as f64 / (1024.0 * 1024.0);
    Some((mb * 10.0).round() / 10.0)
}

#[cfg(not(windows))]
pub fn process_memory_mb() -> Option<f64> {
    None
}

/// Pure helper: builds compact Dock chip items from quota window rows and up to 2 pinned keys.
pub fn select_dock_items(rows: &[Value], pinned_keys: &[String]) -> Vec<Value> {
    if pinned_keys.is_empty() {
        return Vec::new();
    }
    let by_key: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|row| Some((row["key"].as_str()?, row)))
        .collect();
    let mut selected = Vec::new();
    for key in pinned_keys.iter().take(2) {
        if let Some(row) = by_key.get(key.as_str()) {
            selected.push((*row).clone());
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_mini_summary_preserves_null_unreported_and_aggregates_daily() {
        let snapshot = json!({
            "today": "2026-11-30",
            "collectedAt": "2026-11-30T13:00:00Z",
            "daily": [
                {
                    "date": "2026-11-30",
                    "agent": "codex",
                    "model": "gpt-5.4-codex",
                    "totalTokens": 1000,
                    "inputUncached": 200,
                    "output": 100,
                    "cacheRead": 700,
                    "cacheWrite": null,
                    "pricedTokens": 1000,
                    "estimatedCostUsd": 0.42
                },
                {
                    "date": "2026-11-30",
                    "agent": "codex",
                    "model": "gpt-5-mini",
                    "totalTokens": 500,
                    "inputUncached": 100,
                    "output": 50,
                    "cacheRead": 350,
                    "cacheWrite": null,
                    "pricedTokens": 500,
                    "estimatedCostUsd": 0.08
                }
            ],
            "hourly": [
                { "date": "2026-11-30", "hour": 12, "agent": "codex", "totalTokens": 1500, "pricedTokens": 1500, "estimatedCostUsd": 0.50 }
            ],
            "sources": [
                { "agent": "codex", "status": "ok", "observedRecords": 2 }
            ]
        });
        let out = project_mini_summary(&snapshot, MiniSessionsInput::default(), true, false, None);
        assert_eq!(out["today"], "2026-11-30");
        assert_eq!(out["daily"].as_array().unwrap().len(), 1);
        assert_eq!(out["daily"][0]["totalTokens"], 1500.0);
        assert_eq!(out["daily"][0]["cacheWrite"], Value::Null);
        assert_eq!(out["daily"][0]["model"], "gpt-5.4-codex");
        assert_eq!(out["allTime"]["estimatedCostUsd"], 0.5);
        assert_eq!(out["todayActiveAgents"], 1);
    }

    #[test]
    fn select_dock_items_caps_at_two_and_preserves_pin_order() {
        let rows = vec![
            json!({"key": "a/p/1", "agent": "codex", "window": "5 小时", "remaining": 36}),
            json!({"key": "a/p/2", "agent": "codex", "window": "每周", "remaining": 62}),
            json!({"key": "b/p/1", "agent": "claude", "window": "每周", "remaining": 58}),
        ];
        let pins = vec!["a/p/2".into(), "a/p/1".into(), "b/p/1".into()];
        let picked = select_dock_items(&rows, &pins);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0]["key"], "a/p/2");
        assert_eq!(picked[1]["key"], "a/p/1");
    }
}
