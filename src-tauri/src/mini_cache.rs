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

const MAX_DAILY_DAYS: usize = 260;
const MAX_HOURLY_ROWS: usize = 512;
const MAX_RECENT_SESSIONS: usize = 6;

#[derive(Clone, Default)]
pub struct MiniCache {
    summary: Arc<Mutex<Option<Value>>>,
    basis: Arc<Mutex<Option<(i64, [u8; 32])>>>,
}

#[derive(Debug, Default)]
pub struct MiniSessionsInput {
    pub today_sessions: usize,
    pub total_sessions: usize,
    pub recent_sessions: Vec<Value>,
}

impl MiniCache {
    pub fn try_patch_live_meta(
        &self,
        seq: i64,
        fingerprint: &[u8; 32],
        collection_enabled: bool,
        collecting: bool,
        checked_at: Option<&str>,
    ) -> bool {
        let same_basis = self
            .basis
            .lock()
            .ok()
            .is_some_and(|b| b.as_ref() == Some(&(seq, *fingerprint)));
        if !same_basis {
            return false;
        }
        if let Ok(mut slot) = self.summary.lock() {
            if let Some(summary) = slot.as_mut() {
                if let Some(col) = summary.get_mut("collection").and_then(Value::as_object_mut) {
                    col.insert("enabled".to_owned(), json!(collection_enabled));
                    col.insert("collecting".to_owned(), json!(collecting));
                    if let Some(at) = checked_at {
                        col.insert("checkedAt".to_owned(), json!(at));
                    }
                }
                if let Some(at) = checked_at {
                    summary["collectedAt"] = json!(at);
                }
                return true;
            }
        }
        false
    }

    pub fn store_from_snapshot_with_basis(
        &self,
        seq: i64,
        fingerprint: [u8; 32],
        snapshot: &Value,
        sessions: MiniSessionsInput,
        collection_enabled: bool,
        collecting: bool,
        checked_at: Option<&str>,
    ) {
        self.store_from_snapshot(snapshot, sessions, collection_enabled, collecting, checked_at);
        if let Ok(mut b) = self.basis.lock() {
            *b = Some((seq, fingerprint));
        }
    }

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
/// using indexed SQLite queries (`session_summary` + top-N `recent_sessions_for_mini`).
pub fn project_sessions_from_store(store: &mut Store) -> MiniSessionsInput {
    let today_sessions = store
        .session_summary(&json!({}))
        .map(|summary| summary.count)
        .unwrap_or(0);
    let total_sessions = store
        .db()
        .distinct_session_count()
        .max(store.session_count());

    let Ok(mut list) = store.recent_sessions_for_mini(MAX_RECENT_SESSIONS) else {
        return MiniSessionsInput {
            today_sessions,
            total_sessions,
            recent_sessions: Vec::new(),
        };
    };

    let total_sessions = total_sessions.max(list.sessions.len());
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
    records: u64,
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
        self.records += row["records"]
            .as_u64()
            .or_else(|| row["records"].as_f64().map(|v| v.max(0.0).round() as u64))
            .unwrap_or(0);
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
    let mut all_time_by_agent: BTreeMap<String, Bucket> = BTreeMap::new();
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
        all_time_by_agent
            .entry(agent.to_owned())
            .or_default()
            .add_row(row);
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
                "records": b.records,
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

    let all_time_by_agent_json: serde_json::Map<String, Value> = all_time_by_agent
        .into_iter()
        .map(|(agent, b)| {
            (
                agent,
                json!({
                    "totalTokens": b.total_tokens.round(),
                    "pricedTokens": b.priced_tokens.round(),
                    "estimatedCostUsd": round_opt(b.cost_lower),
                    "estimatedCostUpperUsd": round_opt(b.cost_upper),
                }),
            )
        })
        .collect();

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
        "allTimeByAgent": all_time_by_agent_json,
        "todayActiveAgents": today_agents.len(),
        "todaySessions": today_sessions,
        "daily": daily,
        "hourly": hourly,
        "sources": sources,
        "recentSessions": recent_sessions,
    })
}

/// Gently returns free allocator segments to the OS without trimming the active working set.
#[cfg(windows)]
pub fn reclaim_idle_allocator_pages() {
    #[cfg(not(test))]
    {
        unsafe extern "C" {
            fn mi_collect(force: bool);
        }
        // SAFETY: mimalloc is our global allocator; non-forced collect returns abandoned
        // segments cheaply without disrupting active UI working set.
        unsafe { mi_collect(false) };
    }
}

#[cfg(not(windows))]
pub fn reclaim_idle_allocator_pages() {}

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

#[cfg(windows)]
#[cfg(windows)]
#[repr(C)]
#[allow(non_snake_case)]
struct ProcessMemoryCountersEx2 {
    cb: u32,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
    PrivateUsage: usize,
    PrivateWorkingSetSize: usize,
    SharedCommitUsage: u64,
}

#[cfg(windows)]
fn is_helm_runtime_image(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "msedgewebview2.exe"
            | "quotadock-desktop.exe"
            | "helm.exe"
            | "agent usage quota.exe"
    )
}

fn handle_private_bytes(handle: windows::Win32::Foundation::HANDLE) -> Option<usize> {
    use std::mem::{size_of, zeroed};
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    // Prefer resident PrivateWorkingSetSize (matches Windows Task Manager's Memory column)
    // rather than virtual pagefile commit `PrivateUsage` which Chromium inflates 2x-4x.
    let mut ex2: ProcessMemoryCountersEx2 = unsafe { zeroed() };
    ex2.cb = size_of::<ProcessMemoryCountersEx2>() as u32;
    let ok_ex2 = unsafe {
        K32GetProcessMemoryInfo(handle, (&mut ex2 as *mut ProcessMemoryCountersEx2).cast(), ex2.cb)
    }
    .as_bool();
    if ok_ex2 && ex2.PrivateWorkingSetSize > 0 {
        return Some(ex2.PrivateWorkingSetSize);
    }
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { zeroed() };
    counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            handle,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            counters.cb,
        )
    }
    .as_bool();
    if !ok {
        return None;
    }
    Some(if counters.WorkingSetSize > 0 {
        counters.WorkingSetSize
    } else {
        counters.PrivateUsage
    })
}

#[cfg(windows)]
fn handle_creation_time(handle: windows::Win32::Foundation::HANDLE) -> Option<u64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;
    let mut created = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: All four FILETIME pointers are valid stack locals.
    unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
    Some(((created.dwHighDateTime as u64) << 32) | (created.dwLowDateTime as u64))
}

/// Returns only the Rust host process private/working-set footprint in MiB (rounded to 0.1 MiB).
#[cfg(windows)]
pub fn host_process_memory_mb() -> Option<f64> {
    use windows::Win32::System::Threading::GetCurrentProcess;
    let bytes = handle_private_bytes(unsafe { GetCurrentProcess() })?;
    let mb = bytes as f64 / (1024.0 * 1024.0);
    Some((mb * 10.0).round() / 10.0)
}

#[cfg(not(windows))]
pub fn host_process_memory_mb() -> Option<f64> {
    None
}

/// Returns the true total private memory footprint in MiB (rounded to 0.1 MiB) across
/// the entire process tree rooted at Helm (Rust host + all child/grandchild WebView2
/// browser, GPU, network, and renderer processes).
#[cfg(windows)]
pub fn process_memory_mb() -> Option<f64> {
    use std::collections::VecDeque;
    use std::mem::{size_of, zeroed};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    let self_pid = unsafe { GetCurrentProcessId() };
    let self_handle = unsafe { GetCurrentProcess() };
    let self_bytes = handle_private_bytes(self_handle)?;
    let self_created = handle_creation_time(self_handle).unwrap_or(0);

    // Build parent -> children map with image names from a single ToolHelp snapshot.
    // Strictly whitelist Helm's own runtime images so external apps opened from Helm
    // (Chrome, VS Code, Cursor, terminals) are never swept into Helm's memory readout.
    let mut children_by_parent: HashMap<u32, Vec<(u32, String)>> = HashMap::new();
    if let Ok(snap) = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if unsafe { Process32FirstW(snap, &mut entry) }.is_ok() {
            loop {
                if entry.th32ProcessID != entry.th32ParentProcessID {
                    let nul = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe_lower = String::from_utf16_lossy(&entry.szExeFile[..nul]).to_ascii_lowercase();
                    children_by_parent
                        .entry(entry.th32ParentProcessID)
                        .or_default()
                        .push((entry.th32ProcessID, exe_lower));
                }
                if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        let _ = unsafe { CloseHandle(snap) };
    }

    let mut total_bytes: u64 = self_bytes as u64;
    let mut visited: HashSet<u32> = HashSet::new();
    visited.insert(self_pid);
    let mut queue: VecDeque<(u32, u64)> = VecDeque::new();
    queue.push_back((self_pid, self_created));

    while let Some((parent_pid, parent_created)) = queue.pop_front() {
        let Some(children) = children_by_parent.get(&parent_pid) else {
            continue;
        };
        for (child_pid, exe_lower) in children {
            let child_pid = *child_pid;
            if !is_helm_runtime_image(exe_lower) || !visited.insert(child_pid) {
                continue;
            }
            let Ok(handle) =
                (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, child_pid) })
            else {
                continue;
            };
            let child_created = handle_creation_time(handle).unwrap_or(0);
            // Guard against Windows PID reuse: a real child must not predate its parent.
            if parent_created == 0 || child_created == 0 || child_created >= parent_created {
                if let Some(bytes) = handle_private_bytes(handle) {
                    total_bytes = total_bytes.saturating_add(bytes as u64);
                }
                queue.push_back((child_pid, child_created));
            }
            let _ = unsafe { CloseHandle(handle) };
        }
    }

    let mb = total_bytes as f64 / (1024.0 * 1024.0);
    Some((mb * 10.0).round() / 10.0)
}

#[cfg(not(windows))]
pub fn process_memory_mb() -> Option<f64> {
    None
}

/// Pure helper: builds compact Dock chip items from quota window rows and up to 2 pinned keys.
#[allow(dead_code)]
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
                    "records": 12,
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
                    "records": 5,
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
        assert_eq!(out["daily"][0]["records"], 17);
        assert_eq!(out["daily"][0]["cacheWrite"], Value::Null);
        assert_eq!(out["daily"][0]["model"], "gpt-5.4-codex");
        assert_eq!(out["allTime"]["estimatedCostUsd"], 0.5);
        assert_eq!(out["todayActiveAgents"], 1);
        assert_eq!(out["allTimeByAgent"]["codex"]["totalTokens"], 1500.0);
    }

    #[test]
    fn project_mini_summary_emits_all_time_by_agent_and_keeps_260_days() {
        let mut daily = Vec::new();
        // 275 distinct days for codex (100 tokens/day) + 5 days for claude (200 tokens/day).
        let base = 2026 * 365; // monotonic synthetic calendar via chrono-free UTC math
        let _ = base;
        for i in 0..275u32 {
            // Simple valid YYYY-MM-DD progression across 2026 (months of 28 days for deterministic uniqueness)
            let day_of_year = i;
            let month = (day_of_year / 28) + 1;
            let day = (day_of_year % 28) + 1;
            let date = format!("2026-{month:02}-{day:02}");
            daily.push(json!({
                "date": date,
                "agent": "codex",
                "model": "gpt-5-codex",
                "totalTokens": 100,
                "pricedTokens": 100,
                "estimatedCostUsd": 0.01
            }));
            if i >= 270 {
                daily.push(json!({
                    "date": date,
                    "agent": "claude",
                    "model": "claude-sonnet-4-5",
                    "totalTokens": 200,
                    "pricedTokens": 200,
                    "estimatedCostUsd": 0.02
                }));
            }
        }
        let snapshot = json!({
            "today": "2026-10-23",
            "collectedAt": "2026-10-23T12:00:00Z",
            "daily": daily,
            "hourly": [],
            "sources": []
        });
        let out = project_mini_summary(&snapshot, MiniSessionsInput::default(), true, false, None);
        let daily_out = out["daily"].as_array().unwrap();
        let distinct_days: HashSet<&str> = daily_out
            .iter()
            .filter_map(|row| row["date"].as_str())
            .collect();
        assert_eq!(distinct_days.len(), MAX_DAILY_DAYS);
        // allTimeByAgent MUST retain full history beyond the 260-day daily projection cutoff.
        assert_eq!(out["allTimeByAgent"]["codex"]["totalTokens"], 27500.0);
        assert_eq!(out["allTimeByAgent"]["claude"]["totalTokens"], 1000.0);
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

    #[cfg(windows)]
    #[test]
    fn process_tree_memory_includes_at_least_host_process() {
        let host = host_process_memory_mb().expect("host process memory readable on Windows");
        let tree = process_memory_mb().expect("process tree memory readable on Windows");
        assert!(host > 0.0, "host memory should be positive: {host}");
        assert!(
            tree >= host,
            "process-tree private memory ({tree} MiB) must be >= host-only ({host} MiB)"
        );
    }
}
