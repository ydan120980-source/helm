use crate::{
    app_bus::{
        is_local_window_label, require_main_window, AppRuntime, IPC_SENDER_REJECTED,
        MAIN_WINDOW as MAIN,
    },
    desktop_io, window_shell,
};
use serde_json::{json, Value};
use std::{
    env,
    error::Error,
    fs::{self, File},
    io::{self, BufRead, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_dialog::DialogExt;
use usage_engine::{
    collection_diagnostic::{self, is_source_read_error, CollectionFailure},
    custom_sources::{self, CustomSources},
    cost_export, local_snapshot, policy,
    session_labels::SessionLabels,
    session_list::valid_key,
    source_watcher::{SourceWatcher, WatchBatch, WatchTarget},
    sources::{
        clear_ephemeral_caches, scan_sources_incremental_for_agents, source_stamp, survey,
        survey_agents, Scan, ScanCache, ScanDeltaInfo, SurveyEntry,
    },
    store::Store,
    time::{iso_from_ms, now_ms},
    transcript::{FindRequest, MarkdownRequest, PartRequest},
    transcript_store::{FileHistoryRequest, SearchRequest, TranscriptRequest},
    transcript_tasks::TranscriptTasks,
};

#[cfg(windows)]
#[path = "config_host.rs"]
mod config_host;

#[cfg(windows)]
#[path = "agent_inventory_host.rs"]
mod agent_inventory_host;

#[cfg(windows)]
#[path = "agent_install_host.rs"]
mod agent_install_host;

#[cfg(windows)]
#[path = "agent_setup_host.rs"]
mod agent_setup_host;

#[path = "codex_maintenance_host.rs"]
mod codex_maintenance_host;

#[path = "price_sync.rs"]
mod price_sync;

#[path = "project_host.rs"]
mod project_host;

#[path = "governance_host.rs"]
mod governance_host;

#[path = "agent_mesh_host.rs"]
mod agent_mesh_host;

#[tauri::command]
async fn usage_export_statistics(
    window: WebviewWindow,
    app: AppHandle,
    payload: Value,
) -> Result<Value, String> {
    let (text, rows) = blocking(app, move |reader| {
        reader.with_store(|store| local_snapshot::serialize_statistics(&payload, &store.catalog()))
    })
    .await?;
    desktop_io::save(
        window,
        "导出统计",
        "AgentUsage-statistics.json".to_owned(),
        "JSON",
        "json",
        text,
        Some(rows),
    )
    .await
}

#[tauri::command]
async fn usage_export_cost(
    window: WebviewWindow,
    app: AppHandle,
    request: Value,
) -> Result<Value, String> {
    let result = blocking(app, move |reader| {
        reader.with_store(|store| {
            let snapshot =
                local_snapshot::select_snapshot(&store.snapshot()?, Some(&store.catalog()))?;
            cost_export::cost_export(&snapshot, &request).map_err(|error| error.to_string())
        })
    })
    .await?;
    desktop_io::save(
        window,
        "导出费用",
        result.file_name,
        "CSV",
        "csv",
        result.csv,
        Some(result.rows),
    )
    .await
}

#[tauri::command]
async fn usage_export_projects(
    window: WebviewWindow,
    app: AppHandle,
    selection: Option<Value>,
) -> Result<Value, String> {
    let (text, rows) = blocking(app, move |reader| {
        reader.with_store(|store| {
            let view = store.workbench(&selection.unwrap_or_else(|| json!({})))?;
            Ok((
                usage_engine::workbench::csv(&view),
                view["projects"].as_array().map_or(0, Vec::len),
            ))
        })
    })
    .await?;
    desktop_io::save(
        window,
        "导出项目用量",
        "AgentUsage-projects.csv".to_owned(),
        "CSV",
        "csv",
        text,
        Some(rows),
    )
    .await
}

async fn transcript_markdown(
    app: AppHandle,
    key: String,
    request: &Value,
) -> Result<String, String> {
    if !valid_key(&key) {
        return Err("TRANSCRIPT_NOT_FOUND".to_owned());
    }
    let request: MarkdownRequest = serde_json::from_value(json!({
        "stamp": request["stamp"], "from": request["from"], "to": request["to"],
        "plain": request["plain"] == true
    }))
    .map_err(|_| "TRANSCRIPT_PART_INVALID".to_owned())?;
    match read(app, key, TranscriptRequest::Markdown(request)).await? {
        Value::String(text) => Ok(text),
        _ => Err("TRANSCRIPT_UNREADABLE".to_owned()),
    }
}

#[tauri::command]
async fn usage_transcript_copy(
    app: AppHandle,
    key: String,
    request: Value,
) -> Result<Value, String> {
    let text = transcript_markdown(app.clone(), key, &request).await?;
    desktop_io::clipboard(app, text).await
}

#[tauri::command]
async fn usage_transcript_export(
    window: WebviewWindow,
    app: AppHandle,
    key: String,
    request: Value,
) -> Result<Value, String> {
    let name = desktop_io::transcript_name(request["name"].as_str());
    let text = transcript_markdown(app, key, &request).await?;
    desktop_io::save(window, "导出对话", name, "Markdown", "md", text, None).await
}

#[tauri::command]
async fn usage_copy_text(app: AppHandle, text: String) -> Result<Value, String> {
    desktop_io::clipboard(app, text).await
}

#[tauri::command]
async fn usage_copy_resume(app: AppHandle, key: String) -> Result<Value, String> {
    if !valid_key(&key) {
        return Err("SESSION_NOT_FOUND".to_owned());
    }
    let text = blocking(app.clone(), move |reader| {
        reader.with_store(|store| {
            store
                .resume(&key)
                .ok_or_else(|| "SESSION_NOT_RESUMABLE".to_owned())
        })
    })
    .await?;
    desktop_io::clipboard(app, text).await
}

#[tauri::command]
async fn usage_open_link(url: String) -> Result<Value, String> {
    let url = desktop_io::link(&url)?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(|_| "LINK_OPEN_FAILED")?;
    Ok(json!({"opened": true}))
}

#[tauri::command]
async fn usage_open_folder(app: AppHandle, key: String) -> Result<Value, String> {
    if !valid_key(&key) {
        return Err("SESSION_NOT_FOUND".to_owned());
    }
    let directory = blocking(app, move |reader| {
        reader.with_store(|store| {
            store
                .directory(&key)
                .ok_or_else(|| "DIRECTORY_NOT_FOUND".to_owned())
        })
    })
    .await?;
    let raw_path = usage_engine::pathx::std_path(&directory);
    let path = project_workspace::resolve_renamed_repo_root(raw_path)
        .map(|(canonical, _)| canonical)
        .unwrap_or_else(|| raw_path.to_path_buf());
    if !path.is_dir() {
        return Err("DIRECTORY_MISSING".to_owned());
    }
    let resolved_str = path.to_string_lossy().to_string();
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|_| "DIRECTORY_OPEN_FAILED")?;
    Ok(json!({"opened": true, "path": resolved_str}))
}

#[tauri::command]
async fn usage_open_with(
    window: WebviewWindow,
    key: String,
    app_id: String,
    file_path: Option<String>,
    line: Option<u32>,
) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    if !valid_key(&key) {
        return Err("SESSION_NOT_FOUND".to_owned());
    }
    blocking(app, move |reader| {
        let directory = reader.with_store(|store| Ok(store.directory(&key)))?.map(|dir| {
            let p = usage_engine::pathx::std_path(&dir);
            project_workspace::resolve_renamed_repo_root(&p)
                .map(|(canonical, _)| canonical.to_string_lossy().to_string())
                .unwrap_or(dir)
        });
        let target = project_host::resolve_allowed_session_target(
            reader,
            directory.as_deref(),
            file_path.as_deref(),
        )?;
        let launched = project_workspace::launch_open_with(&app_id, &target, line)?;
        if !launched {
            // Security (P0-3): Never launch executables/scripts/shortcuts via ShellExecuteW.
            if project_workspace::is_blocked_system_open_target(&target) {
                let _ = project_workspace::launch_open_with("explorer", &target, None);
            } else {
                tauri_plugin_opener::open_path(&target, None::<&str>)
                    .map_err(|_| "OPEN_WITH_LAUNCH_FAILED".to_owned())?;
            }
        }
        Ok(json!({ "ok": true }))
    })
    .await
}

#[tauri::command]
async fn desktop_toggle_mini(window: WebviewWindow) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    #[cfg(windows)]
    {
        if app
            .get_webview_window(crate::app_bus::TRAY_CARD_WINDOW)
            .is_some()
        {
            crate::tray_card::close(&app);
            return Ok(json!({ "open": false }));
        }
        let gui_app = app.clone();
        let bg_app = app.clone();
        let _ = app.run_on_main_thread(move || {
            let reader = gui_app.state::<Reader>();
            let profile = reader.profile_dir.join("WebView2");
            let args = browser_arguments(reader.probe);
            crate::tray_card::open_at_bottom_right(&gui_app, &profile, &args);
        });
        tauri::async_runtime::spawn_blocking(move || {
            ensure_mini_cache_loaded(&bg_app);
            let _ = bg_app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
        });
        Ok(json!({ "open": true }))
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(json!({ "open": false }))
    }
}

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PerformanceState {
    pub worker_starts: u64,
    pub requests: u64,
    pub completed: u64,
    pub failed: u64,
    pub max_in_flight: u64,
    pub packed_snapshot_bytes: u64,
    pub in_flight: u64,
    pub worker_present: bool,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StatisticsLifecycle {
    pub worker_failures: u64,
    pub timeouts: u64,
    pub rejected: u64,
}

#[derive(Default)]
struct StatisticsMetrics {
    requests: PerformanceState,
    lifecycle: StatisticsLifecycle,
}

struct StatisticsRequest<'a> {
    metrics: &'a Mutex<StatisticsMetrics>,
    ok: bool,
}

impl<'a> StatisticsRequest<'a> {
    fn begin(metrics: &'a Mutex<StatisticsMetrics>) -> Self {
        if let Ok(mut stats) = metrics.lock() {
            stats.requests.requests += 1;
            stats.requests.in_flight += 1;
            stats.requests.max_in_flight =
                stats.requests.max_in_flight.max(stats.requests.in_flight);
        }
        Self { metrics, ok: false }
    }
}

impl Drop for StatisticsRequest<'_> {
    fn drop(&mut self) {
        if let Ok(mut stats) = self.metrics.lock() {
            stats.requests.completed += 1;
            stats.requests.in_flight -= 1;
            if !self.ok {
                stats.requests.failed += 1;
            }
        }
    }
}

struct Reader {
    store: Mutex<Option<Store>>,
    statistics: Mutex<StatisticsMetrics>,
    collection_wake: tokio::sync::Notify,
    collection_done: std::sync::Arc<tokio::sync::Notify>,
    collecting: AtomicBool,
    collection_seq: std::sync::atomic::AtomicU64,
    collection: Mutex<()>,
    opening: Mutex<()>,
    pending_command: Mutex<Option<String>>,
    active: AtomicBool,
    shutdown_pending: AtomicBool,
    labels: Mutex<SessionLabels>,
    custom: Mutex<CustomSources>,
    codex_maintenance: Mutex<Option<usage_engine::store::CodexMaintenance>>,
    #[cfg(windows)]
    config: config_host::ConfigHost,
    #[cfg(windows)]
    inventory: agent_inventory_host::InventoryHost,
    #[cfg(windows)]
    installers: agent_install_host::InstallHost,
    #[cfg(windows)]
    agent_setup: agent_setup_host::SetupHost,
    projects: project_host::ProjectHost,
    governance: helm_governance::GovernanceScheduler,
    custom_protected: Vec<String>,
    roots: Value,
    price_sync: price_sync::PriceSync,
    usage_dir: PathBuf,
    profile_dir: PathBuf,
    _ledger_lock: Option<File>,
    source_home: Option<PathBuf>,
    collection_status: Mutex<CollectionStatus>,
    scan_cache: Mutex<Option<ScanCache>>,
    last_walk: Mutex<Option<(Value, Vec<SurveyEntry>)>>,
    source_watcher: Mutex<Option<SourceWatcher>>,
    watcher_wake: std::sync::Arc<tokio::sync::Notify>,
    snapshot_version: Mutex<SnapshotVersion>,
    discovered_sources: Mutex<Value>,
    probe: bool,
    fixture_legacy_source: Option<PathBuf>,
    cold_tray_probe: bool,
    collect_in_tray: bool,
    start_in_tray: bool,
    probe_reads: [AtomicUsize; 6],
    tasks: TranscriptTasks,
    mini_cache: crate::mini_cache::MiniCache,
}

#[derive(Default)]
struct SnapshotVersion {
    revision: u64,
    fingerprint: Option<[u8; 32]>,
    last_selected: Option<(u64, std::sync::Arc<Value>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollectOutcome {
    Updated,
    Unchanged,
    Busy,
}

#[derive(Default)]
struct CollectionStatus {
    stamp: Option<String>,
    tray_input: Option<(String, Value)>,
    checked_at: Option<String>,
    scan_had_error: bool,
    partial_error: bool,
    has_custom_sources: bool,
    last_full_survey_ms: i64,
    retry: u8,
    failure: Option<CollectionFailure>,
}

fn watch_dirs_from_roots(roots: &Value) -> Vec<WatchTarget> {
    let mut out: Vec<WatchTarget> = Vec::new();
    let Some(map) = roots.as_object() else {
        return out;
    };
    for (agent, val) in map {
        let Some(arr) = val.as_array() else {
            continue;
        };
        for item in arr.iter().filter_map(Value::as_str) {
            let p = PathBuf::from(item);
            if agent == "antigravity" {
                // Watch parent product dir so `brain`, `conversations/{id}.db`, and `conversation_summaries.db` are all covered.
                if p.file_name().and_then(|s| s.to_str()) == Some("brain") {
                    if let Some(parent) = p.parent() {
                        out.push(WatchTarget::recursive_dir(agent.clone(), parent.to_path_buf()));
                        continue;
                    }
                }
            } else if agent == "codex" {
                // Watch `~/.codex` parent so `sessions`, `session_index.jsonl`, and `state_*.sqlite` are all covered.
                if p.file_name().and_then(|s| s.to_str()) == Some("sessions") {
                    if let Some(parent) = p.parent() {
                        out.push(WatchTarget::recursive_dir(agent.clone(), parent.to_path_buf()));
                        continue;
                    }
                }
            } else if agent == "continue" {
                if let Some(parent) = p.parent().and_then(Path::parent) {
                    out.push(WatchTarget::recursive_dir(agent.clone(), parent.to_path_buf()));
                    continue;
                }
            }
            out.push(WatchTarget::recursive_dir(agent.clone(), p));
        }
    }
    if let Ok(sync_csv) = env::var("QUOTADOCK_CURSOR_SYNC_CSV") {
        let trimmed = sync_csv.trim();
        if !trimmed.is_empty() {
            let sync_path = Path::new(trimmed);
            if let (Some(parent), Some(file_name)) = (
                sync_path.parent(),
                sync_path.file_name().and_then(|s| s.to_str()),
            ) {
                // Non-recursive exact filename watch so Helm's own writes to `quota/*.json`
                // (`quota-accounts.json`, `read-history.json`, `statusline/*.json`) NEVER self-trigger a scan.
                out.push(WatchTarget::exact_file(
                    "cursor".to_owned(),
                    parent.to_path_buf(),
                    file_name.to_owned(),
                ));
            }
        }
    }
    out
}

fn custom_has_read_error(custom: &Value) -> bool {
    custom
        .as_object()
        .is_some_and(|map| {
            map.values().any(|source| {
                source["diagnostics"]["errors"]
                    .as_array()
                    .is_some_and(|errors| !errors.is_empty())
            })
        })
}

struct CollectionLease<'a> {
    guard: Option<std::sync::MutexGuard<'a, ()>>,
    reader: &'a Reader,
}

impl<'a> CollectionLease<'a> {
    fn from_guard(reader: &'a Reader, guard: std::sync::MutexGuard<'a, ()>) -> Self {
        reader.collecting.store(true, Ordering::Release);
        reader.collection_seq.fetch_add(1, Ordering::AcqRel);
        Self {
            guard: Some(guard),
            reader,
        }
    }
}

impl Drop for CollectionLease<'_> {
    fn drop(&mut self) {
        // Release the collection mutex FIRST so any woken waiter sees an unlocked mutex
        // and `collecting == false` paired with a strictly newer `collection_seq`.
        let _ = self.guard.take();
        self.reader.collecting.store(false, Ordering::Release);
        self.reader.collection_seq.fetch_add(1, Ordering::AcqRel);
        self.reader.collection_done.notify_waiters();
    }
}

impl Reader {
    fn populate_mini_cache_from_store(&self, store: &mut Store) {
        let collecting = self.collecting.load(Ordering::Acquire);
        self.populate_mini_cache_from_store_with_collecting(store, collecting);
    }

    fn populate_mini_cache_from_store_with_collecting(&self, store: &mut Store, collecting: bool) {
        let checked_at = self
            .collection_status
            .lock()
            .ok()
            .and_then(|s| s.checked_at.clone());
        let enabled = store.settings["enabled"] != false;
        let store_seq = store.state["sequence"].as_i64().unwrap_or(0);
        if let Ok((selected, fingerprint)) = store.snapshot_with_fingerprint_arc() {
            if self.mini_cache.try_patch_live_meta(
                store_seq,
                &fingerprint,
                enabled,
                collecting,
                checked_at.as_deref(),
            ) {
                return;
            }
            let sessions = crate::mini_cache::project_sessions_from_store(store);
            self.mini_cache.store_from_snapshot_with_basis(
                store_seq,
                fingerprint,
                &selected,
                sessions,
                enabled,
                collecting,
                checked_at.as_deref(),
            );
        }
    }

    fn is_collecting(&self) -> bool {
        self.collecting.load(Ordering::Acquire) || self.collection.try_lock().is_err()
    }

    fn collection_state_payload(&self) -> Value {
        let seq = self.collection_seq.load(Ordering::Acquire);
        let collecting = self.is_collecting();
        let status = self.collection_status.lock().ok();
        let checked_at = status.as_ref().and_then(|s| s.checked_at.clone());
        let error = status.as_ref().and_then(|s| {
            s.failure
                .as_ref()
                .map(|failure| failure.error)
                .or_else(|| s.partial_error.then_some("部分来源读取失败，保留历史数据"))
        });
        let diagnostic = status
            .as_ref()
            .and_then(|s| s.failure.as_ref().and_then(|f| serde_json::to_value(&f.diagnostic).ok()));
        json!({
            "collecting": collecting,
            "collectionSeq": seq,
            "checkedAt": checked_at,
            "error": error,
            "diagnostic": diagnostic
        })
    }

    fn flush_scan_cache_outside_store(&self, persist_scan_cache: Option<Option<i64>>) {
        let Some(committed_seq) = persist_scan_cache else {
            return;
        };
        if let Ok(mut guard) = self.scan_cache.lock() {
            if let Some(cache) = guard.as_mut() {
                if let Some(seq) = committed_seq {
                    cache.commit_and_save(&self.usage_dir, seq);
                } else {
                    cache.save_to_dir(&self.usage_dir);
                }
            }
        }
    }

    fn count_probe_read(&self, index: usize) {
        if self.cold_tray_probe {
            self.probe_reads[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    fn directory_name(&self) -> Result<&str, String> {
        self.usage_dir
            .to_str()
            .ok_or_else(|| "READER_STORAGE_FAILED".to_owned())
    }

    fn with_store<T>(
        &self,
        read: impl FnOnce(&mut Store) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut request = StatisticsRequest::begin(&self.statistics);
        let result = self.read_store(read);
        request.ok = result.is_ok();
        result
    }

    fn read_store<T>(
        &self,
        read: impl FnOnce(&mut Store) -> Result<T, String>,
    ) -> Result<T, String> {
        if !self.can_run_collection() {
            return Err("READER_WINDOW_CLOSED".to_owned());
        }
        let mut owner = self.store.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        if !self.can_run_collection() {
            return Err("READER_WINDOW_CLOSED".to_owned());
        }
        if owner.is_none() {
            let store = Store::new(self.directory_name()?, &self.roots);
            if let Ok(mut stats) = self.statistics.lock() {
                stats.requests.worker_starts += 1;
                stats.requests.worker_present = store.is_ok();
                if store.is_err() {
                    stats.lifecycle.worker_failures += 1;
                }
            }
            *owner = Some(store?);
            self.collection_wake.notify_one();
        }
        read(owner.as_mut().ok_or("READER_STORAGE_FAILED")?)
    }

    fn collect_with_revision_packed(&self, known_revision: Option<u64>) -> Result<Value, String> {
        self.collect_data(false, None)?;
        self.collection_wake.notify_one();
        self.with_store(|store| self.usage_state_packed_for(store, known_revision))
    }

    fn collect_with_preferences(&self, require_enabled: bool) -> Result<Value, String> {
        self.collect_data(require_enabled, None)?;
        self.collection_wake.notify_one();
        self.with_store(|store| self.usage_state_packed_for(store, None))
    }

    fn ensure_watcher_for_roots(&self, roots: &Value) {
        if self.probe || self.shutdown_pending.load(Ordering::Acquire) {
            return;
        }
        let targets = watch_dirs_from_roots(roots);
        if let Ok(mut guard) = self.source_watcher.lock() {
            if let Some(ref watcher) = *guard {
                watcher.update_targets(targets);
            } else {
                *guard = SourceWatcher::start_targets(targets, std::sync::Arc::clone(&self.watcher_wake));
            }
        }
    }

    fn scan(
        &self,
        roots: &Value,
        salt: &str,
        force: bool,
        store_seq: Option<i64>,
        dirty_agents: Option<&std::collections::HashSet<String>>,
    ) -> Result<(String, Option<(Scan, ScanDeltaInfo)>), String> {
        let mut audit = policy::Audit::new();
        let walk: Vec<SurveyEntry> = if let Some(agents) = dirty_agents.filter(|a| !a.is_empty()) {
            let prev_walk = self
                .last_walk
                .lock()
                .ok()
                .and_then(|g| g.as_ref().filter(|(r, _)| r == roots).map(|(_, w)| w.clone()));
            if let Some(mut cached_walk) = prev_walk {
                let updated = survey_agents(roots, &mut audit, Some(agents));
                for fresh in updated {
                    if let Some(slot) = cached_walk.iter_mut().find(|e| e.agent == fresh.agent) {
                        *slot = fresh;
                    } else {
                        cached_walk.push(fresh);
                    }
                }
                if let Ok(mut g) = self.last_walk.lock() {
                    *g = Some((roots.clone(), cached_walk.clone()));
                }
                cached_walk
            } else {
                let full = survey(roots, &mut audit);
                if let Ok(mut g) = self.last_walk.lock() {
                    *g = Some((roots.clone(), full.clone()));
                }
                if let Ok(mut st) = self.collection_status.lock() {
                    st.last_full_survey_ms = now_ms();
                }
                full
            }
        } else {
            let full = survey(roots, &mut audit);
            if let Ok(mut g) = self.last_walk.lock() {
                *g = Some((roots.clone(), full.clone()));
            }
            if let Ok(mut st) = self.collection_status.lock() {
                st.last_full_survey_ms = now_ms();
            }
            full
        };

        let stamp = source_stamp(roots, salt, &mut audit, Some(&walk));
        let unchanged = self
            .collection_status
            .lock()
            .map_err(|_| "READER_STORAGE_FAILED")?
            .stamp
            .as_ref()
            == Some(&stamp);
        if !force && unchanged {
            return Ok((stamp, None));
        }
        let mut guard = self.scan_cache.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        if guard.is_none() {
            *guard = Some(if self.probe {
                ScanCache::new(salt, false)
            } else {
                ScanCache::load_from_dir(&self.usage_dir, salt)
            });
        }
        let (scan, delta) = scan_sources_incremental_for_agents(
            roots,
            salt,
            &mut audit,
            guard.as_mut(),
            Some(&walk),
            store_seq,
            if force { None } else { dirty_agents },
        );
        Ok((stamp, Some((scan, delta))))
    }

    #[cfg(test)]
    fn commit_scan(&self, store: &mut Store, stamp: String, scan: Option<&Scan>) -> Result<(), String> {
        let pending = self.commit_scan_with_delta(store, stamp, scan, None)?;
        self.flush_scan_cache_outside_store(pending);
        Ok(())
    }

    fn commit_scan_with_delta(
        &self,
        store: &mut Store,
        stamp: String,
        scan: Option<&Scan>,
        delta: Option<&ScanDeltaInfo>,
    ) -> Result<Option<Option<i64>>, String> {
        let custom = custom_sources::collect(store, &self.custom_protected);
        // An unavailable custom grant must not discard a valid built-in scan.
        let ingested = store.ingest_collection_with_delta(scan, delta, &Value::Null, custom.as_ref().ok());
        let outcome = ingested.map_err(|error| (error, "ingest"))
            .and_then(|_| custom.as_ref().map(|_| ()).map_err(|error| (error.clone(), "custom-source")));
        let has_custom = store.state["customSources"]
            .as_object()
            .is_some_and(|m| !m.is_empty());
        let new_seq = store.state["sequence"].as_i64().unwrap_or(0);
        let mut persist_scan_cache: Option<Option<i64>> = None;
        {
            let mut status = self.collection_status.lock().map_err(|_| "READER_STORAGE_FAILED")?;
            status.has_custom_sources = has_custom;
            if outcome.is_ok() {
                status.checked_at = Some(iso_from_ms(now_ms()));
                if let Some(scan) = scan {
                    let scan_error = scan.values().any(|source| {
                        source.errors.iter().any(|code| is_source_read_error(code))
                    });
                    status.scan_had_error = scan_error;
                    status.stamp = (!scan_error).then_some(stamp);
                    if !self.probe {
                        persist_scan_cache = Some((!scan_error).then_some(new_seq));
                    }
                }
                let has_error = status.scan_had_error
                    || custom.as_ref().ok().is_some_and(custom_has_read_error);
                status.partial_error = has_error;
                status.retry = if has_error { (status.retry + 1).min(3) } else { 0 };
                status.tray_input = (!has_custom)
                    .then(|| store.state["salt"].as_str().map(|salt| (salt.to_owned(), store.source_roots())))
                    .flatten();
            } else {
                status.retry = (status.retry + 1).min(3);
            }
            status.failure = outcome.err().map(|(error, stage)| {
                collection_diagnostic::failure(&json!({"message": error}), stage, "COLLECTION_FAILED")
            });
        }
        Ok(persist_scan_cache)
    }

    fn collect_data(&self, require_enabled: bool, interval: Option<u64>) -> Result<bool, String> {
        self.collect_data_with_hint(require_enabled, interval, None)
            .map(|outcome| matches!(outcome, CollectOutcome::Updated))
    }

    fn collect_data_with_hint(
        &self,
        require_enabled: bool,
        interval: Option<u64>,
        dirty_agents: Option<&std::collections::HashSet<String>>,
    ) -> Result<CollectOutcome, String> {
        let collection_guard = match interval {
            Some(_) => match self.collection.try_lock() {
                Ok(guard) => guard,
                Err(_) => return Ok(CollectOutcome::Busy),
            },
            None => self.collection.lock().map_err(|_| "READER_STORAGE_FAILED")?,
        };
        let _lease = CollectionLease::from_guard(self, collection_guard);
        if self.shutdown_pending.load(Ordering::Acquire) {
            return Ok(CollectOutcome::Unchanged);
        }
        let eligible = |store: &Store| {
            (!require_enabled || store.settings["enabled"] != false)
                && interval.is_none_or(|interval| store.refresh_interval_ms() == interval)
        };
        let allow_tray = self.collect_in_tray && interval.is_some();
        let in_tray = !self.active.load(Ordering::Acquire);
        let (known, had_error, mut has_custom) = {
            let status = self
                .collection_status
                .lock()
                .map_err(|_| "READER_STORAGE_FAILED")?;
            let tray_in = if in_tray && allow_tray {
                status.tray_input.clone()
            } else {
                None
            };
            (
                tray_in,
                status.scan_had_error || status.partial_error,
                status.has_custom_sources,
            )
        };
        let (input, store_seq) = match known {
            Some(input) => {
                let seq = self
                    .scan_cache
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|c| c.committed_sequence()));
                (Some(input), seq)
            }
            None => {
                let fetched = self.collection_store(allow_tray, |store| {
                    let salt = store.state["salt"].as_str().ok_or("READER_STORAGE_FAILED")?;
                    let seq = store.state["sequence"].as_i64().unwrap_or(0);
                    let custom_present = store.state["customSources"]
                        .as_object()
                        .is_some_and(|m| !m.is_empty());
                    Ok(eligible(store).then(|| ((salt.to_owned(), store.source_roots()), seq, custom_present)))
                })?.flatten();
                match fetched {
                    Some((pair, seq, custom_present)) => {
                        has_custom = custom_present;
                        if let Ok(mut st) = self.collection_status.lock() {
                            st.has_custom_sources = custom_present;
                        }
                        (Some(pair), Some(seq))
                    }
                    None => (None, None),
                }
            }
        };
        let Some((salt, roots)) = input else { return Ok(CollectOutcome::Unchanged) };
        self.ensure_watcher_for_roots(&roots);
        // Respect source_stamp on both periodic and normal manual refreshes; only force
        // a full re-parse when the previous scan had a read/partial error.
        let force_rescan = had_error;
        let (stamp, scan_bundle) = self.scan(&roots, &salt, force_rescan, store_seq, dirty_agents)?;
        if self.shutdown_pending.load(Ordering::Acquire) {
            return Ok(CollectOutcome::Unchanged);
        }
        if scan_bundle.is_none() && !has_custom {
            let mut status = self.collection_status.lock().map_err(|_| "READER_STORAGE_FAILED")?;
            status.checked_at = Some(iso_from_ms(now_ms()));
            if in_tray && !self.active.load(Ordering::Acquire) && status.tray_input.is_some() {
                return Ok(CollectOutcome::Updated);
            }
            // Zero-lock idle short-circuit for main window: nothing changed on disk, so skip
            // acquiring Store mutex, skip recomputing mini_cache, and skip empty usage:update emit.
            return Ok(CollectOutcome::Unchanged);
        }
        let (scan_ref, delta_ref) = match scan_bundle.as_ref() {
            Some((s, d)) => (Some(s), Some(d)),
            None => (None, None),
        };
        let mut pending_cache_flush: Option<Option<i64>> = None;
        let result = self.collection_store(allow_tray, |store| {
            if !eligible(store) || store.state["salt"] != salt || store.source_roots() != roots {
                return Ok(false);
            }
            pending_cache_flush = self.commit_scan_with_delta(store, stamp, scan_ref, delta_ref)?;
            // Collection for this pass is complete; write `collecting: false` into MiniCache so
            // the mini window / "最近 24 小时" widget never gets poisoned with a sticky collecting badge.
            self.populate_mini_cache_from_store_with_collecting(store, false);
            Ok(true)
        }).map(|updated| {
            if updated.unwrap_or(false) {
                CollectOutcome::Updated
            } else {
                CollectOutcome::Unchanged
            }
        });
        // Flush `scan-cache-v2.db` AFTER releasing `self.store` mutex so UI IPC calls never stall on disk I/O.
        self.flush_scan_cache_outside_store(pending_cache_flush);
        if !self.active.load(Ordering::Acquire) {
            // Tray mode: immediately drop revived ScanCache/walk/static metadata caches and return pages to OS.
            if let Ok(mut scan) = self.scan_cache.lock() {
                scan.take();
            }
            if let Ok(mut walk) = self.last_walk.lock() {
                walk.take();
            }
            clear_ephemeral_caches();
            crate::mini_cache::reclaim_process_memory();
        } else if matches!(result, Ok(CollectOutcome::Updated)) {
            crate::mini_cache::reclaim_idle_allocator_pages();
        }
        result
    }

    fn collection_store<T>(
        &self,
        allow_tray: bool,
        operation: impl FnOnce(&mut Store) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        if self.active.load(Ordering::Acquire) {
            return self.with_store(operation).map(Some);
        }
        if !allow_tray {
            return Ok(None);
        }
        let mut owner = self.store.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        if self.shutdown_pending.load(Ordering::Acquire) {
            return Ok(None);
        }
        if self.active.load(Ordering::Acquire) {
            drop(owner);
            return self.with_store(operation).map(Some);
        }
        if let Some(store) = owner.as_mut() {
            return operation(store).map(Some);
        }
        let mut store = Store::new(self.directory_name()?, &self.roots)?;
        operation(&mut store).map(Some)
    }

    fn can_run_collection(&self) -> bool {
        self.active.load(Ordering::Acquire) && !self.shutdown_pending.load(Ordering::Acquire)
    }

    fn collection_delay(&self, interval: u64) -> u64 {
        let retry = self
            .collection_status
            .lock()
            .map(|status| status.retry)
            .unwrap_or(0);
        if retry == 0 {
            interval
        } else {
            let backoff = [30_000u64, 60_000, 120_000][(retry as usize - 1).min(2)];
            interval.max(backoff)
        }
    }

    fn invalidate_collection_scope(&self) {
        if let Ok(mut status) = self.collection_status.lock() {
            status.tray_input = None;
            status.last_full_survey_ms = 0;
        }
        if let Ok(mut walk) = self.last_walk.lock() {
            *walk = None;
        }
        self.collection_wake.notify_one();
    }

    fn scheduled_interval(&self) -> Result<Option<u64>, String> {
        if self.shutdown_pending.load(Ordering::Acquire) {
            return Ok(None);
        }
        let owner = self.store.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        match owner.as_ref() {
            Some(store) => Ok((store.settings["enabled"] != false)
                .then(|| store.refresh_interval_ms()).filter(|interval| *interval != 0)),
            None if self.collect_in_tray => Store::collection_interval_in_directory(&self.usage_dir),
            None => Ok(None),
        }
    }

    fn collect_scheduled(&self, interval: u64) -> Result<bool, String> {
        self.collect_data(true, Some(interval))
    }

    fn collect_scheduled_batch(&self, interval: u64, batch: &WatchBatch) -> Result<CollectOutcome, String> {
        let hint = (!batch.needs_full_survey && !batch.dirty_agents.is_empty())
            .then_some(&batch.dirty_agents);
        self.collect_data_with_hint(true, Some(interval), hint)
    }

    fn should_skip_idle_timer_walk(&self) -> bool {
        const CALIBRATION_INTERVAL_MS: i64 = 300_000;
        let healthy = self
            .source_watcher
            .lock()
            .ok()
            .is_some_and(|g| g.as_ref().is_some_and(SourceWatcher::is_healthy));
        if !healthy {
            return false;
        }
        let Ok(st) = self.collection_status.lock() else {
            return false;
        };
        st.stamp.is_some()
            && !st.scan_had_error
            && !st.partial_error
            && !st.has_custom_sources
            && now_ms().saturating_sub(st.last_full_survey_ms) < CALIBRATION_INTERVAL_MS
    }

    fn usage_state(&self, store: &mut Store) -> Result<Value, String> {
        self.usage_state_for(store, None)
    }

    fn usage_state_for(&self, store: &mut Store, known_revision: Option<u64>) -> Result<Value, String> {
        let (snapshot, fingerprint) = store.snapshot_with_fingerprint_arc()?;
        let revision = {
            let mut version = self
                .snapshot_version
                .lock()
                .map_err(|_| "READER_STORAGE_FAILED")?;
            if version.fingerprint.as_ref() != Some(&fingerprint) {
                version.revision = version.revision.saturating_add(1).max(1);
                version.fingerprint = Some(fingerprint);
            } else if version.revision == 0 {
                version.revision = 1;
            }
            version.last_selected = Some((version.revision, std::sync::Arc::clone(&snapshot)));
            version.revision
        };
        let status = self
            .collection_status
            .lock()
            .map_err(|_| "READER_STORAGE_FAILED")?;
        let error = status
            .failure
            .as_ref()
            .map(|failure| failure.error)
            .or_else(|| status.partial_error.then_some("部分来源读取失败，保留历史数据"));
        let checked_at = status
            .checked_at
            .clone()
            .or_else(|| snapshot["collectedAt"].as_str().map(str::to_owned));
        let unchanged = known_revision == Some(revision);
        Ok(json!({
            "snapshotRevision": revision,
            "checkedAt": checked_at,
            "snapshot": if unchanged { Value::Null } else { (*snapshot).clone() },
            "enabled": store.settings["enabled"] != false,
            "refreshIntervalMs": store.refresh_interval_ms(),
            "subscriptions": store.subscriptions(),
            "collecting": self.is_collecting(),
            "error": error,
            "diagnostic": status.failure.as_ref().map(|failure| &failure.diagnostic),
            "audit": null
        }))
    }

    /// Packed/delta Tauri IPC snapshot transport: sends `null` when unchanged,
    /// `LocalUsageDeltaV1` when incremental from `known_revision`, or `LocalUsageColumnsV1`
    /// on first hydration/revision mismatch. Decoded transparently by `usage-data.js`.
    fn usage_state_packed_for(&self, store: &mut Store, known_revision: Option<u64>) -> Result<Value, String> {
        let (snapshot, fingerprint) = store.snapshot_with_fingerprint_arc()?;
        let (revision, previous_base) = {
            let mut version = self
                .snapshot_version
                .lock()
                .map_err(|_| "READER_STORAGE_FAILED")?;
            let prev = version.last_selected.clone();
            if version.fingerprint.as_ref() != Some(&fingerprint) {
                version.revision = version.revision.saturating_add(1).max(1);
                version.fingerprint = Some(fingerprint);
            } else if version.revision == 0 {
                version.revision = 1;
            }
            version.last_selected = Some((version.revision, std::sync::Arc::clone(&snapshot)));
            (version.revision, prev)
        };
        let status = self
            .collection_status
            .lock()
            .map_err(|_| "READER_STORAGE_FAILED")?;
        let error = status
            .failure
            .as_ref()
            .map(|failure| failure.error)
            .or_else(|| status.partial_error.then_some("部分来源读取失败，保留历史数据"));
        let checked_at = status
            .checked_at
            .clone()
            .or_else(|| snapshot["collectedAt"].as_str().map(str::to_owned));
        let unchanged = known_revision == Some(revision);
        let packed = if unchanged {
            Value::Null
        } else {
            let delta = match (known_revision, previous_base) {
                (Some(known), Some((prev_rev, prev_snap))) if known == prev_rev => {
                    let catalog = store.catalog();
                    usage_engine::snapshot_delta::snapshot_delta(
                        Some(prev_snap.as_ref()),
                        snapshot.as_ref(),
                        prev_rev as i64,
                        Some(&catalog),
                    )
                    .ok()
                    .flatten()
                }
                _ => None,
            };
            let encoded = delta.unwrap_or_else(|| usage_engine::snapshot_codec::pack(&snapshot));
            if self.probe {
                struct ByteCounter(u64);
                impl std::io::Write for ByteCounter {
                    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                        self.0 += buf.len() as u64;
                        Ok(buf.len())
                    }
                    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
                }
                let mut counter = ByteCounter(0);
                if serde_json::to_writer(&mut counter, &encoded).is_ok() {
                    if let Ok(mut stats) = self.statistics.lock() {
                        stats.requests.packed_snapshot_bytes = counter.0;
                    }
                }
            }
            encoded
        };
        let collection_seq = self.collection_seq.load(Ordering::Acquire);
        Ok(json!({
            "snapshotRevision": revision,
            "checkedAt": checked_at,
            "snapshotPacked": packed,
            "enabled": store.settings["enabled"] != false,
            "refreshIntervalMs": store.refresh_interval_ms(),
            "subscriptions": store.subscriptions(),
            "collecting": self.is_collecting(),
            "collectionSeq": collection_seq,
            "error": error,
            "diagnostic": status.failure.as_ref().map(|failure| &failure.diagnostic),
            "audit": null
        }))
    }

    fn project_connections_for(
        &self,
        store: &Store,
        quota: &Value,
        project: fn(quota_engine::connection_state::Inputs<'_>) -> Value,
    ) -> Result<Value, String> {
        let collection = json!({
            "enabled": store.settings["enabled"] != false,
            "checkedAt": self.collection_status.lock().map_err(|_| "READER_STORAGE_FAILED")?.checked_at
                .as_deref()
                .or_else(|| store.state["updatedAt"].as_str()),
        });
        let discovered = self
            .discovered_sources
            .lock()
            .map(|cached| cached.clone())
            .unwrap_or(Value::Null);
        Ok(project(quota_engine::connection_state::Inputs {
            catalog: &store.catalog(),
            collection: &collection,
            statuses: &store.state["statuses"],
            disabled: &store.settings["sources"]["disabled"],
            custom: &store.state["customSources"],
            discovered: &discovered,
            quota,
            now: usage_engine::time::now_ms(),
        }))
    }
}

async fn blocking<T: Send + 'static>(
    app: AppHandle,
    read: impl FnOnce(&Reader) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || read(&app.state::<Reader>()))
        .await
        .map_err(|_| "READER_TASK_FAILED".to_owned())?
}

#[cfg(windows)]
fn import_legacy_usage(
    app: &AppHandle,
    source: &Path,
) -> Result<usage_engine::store::LegacyUsageImportReport, String> {
    let reader = app.state::<Reader>();
    let _collection = reader.collection.lock().map_err(|_| "READER_STORAGE_FAILED")?;
    let mut owner = reader.store.lock().map_err(|_| "READER_STORAGE_FAILED")?;
    *owner = None;
    let report = usage_engine::store::import_legacy_usage_dir(&reader.usage_dir, source)?;
    if let Ok(mut labels) = reader.labels.lock() {
        *labels = SessionLabels::open(&reader.usage_dir);
    }
    if let Ok(mut status) = reader.collection_status.lock() {
        status.stamp = None;
        status.tray_input = None;
    }
    if let Ok(mut cache) = reader.scan_cache.lock() {
        *cache = None;
    }
    if let Ok(mut walk) = reader.last_walk.lock() {
        *walk = None;
    }
    let _ = fs::remove_file(reader.usage_dir.join("scan-cache-v1.zst"));
    usage_engine::scan_cache_db::ScanCacheDb::remove_db_files(
        &reader.usage_dir.join(usage_engine::scan_cache_db::SCAN_CACHE_DB_FILE),
    );
    if let Ok(mut version) = reader.snapshot_version.lock() {
        version.fingerprint = None;
        version.last_selected = None;
    }
    drop(owner);
    drop(_collection);
    schedule_collection(app);
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(report)
}

#[cfg(windows)]
pub(crate) async fn github_sync_body(
    app: AppHandle,
    device: String,
    at: String,
) -> Result<(String, usize), String> {
    blocking(app, move |reader| {
        reader.with_store(|store| {
            let snapshot = local_snapshot::select_snapshot(&store.snapshot()?, Some(&store.catalog()))?;
            let payload = usage_engine::github_sync_payload::payload(&snapshot, &device, &at)?;
            let days = payload.days.iter().map(|row| row.date)
                .collect::<std::collections::HashSet<_>>().len();
            let value = serde_json::to_value(payload).map_err(|_| "GITHUB_SYNC_SNAPSHOT_INVALID")?;
            Ok((usage_engine::js_json::stringify(&value), days))
        })
    }).await
}

fn emit_collection_state(app: &AppHandle) {
    if app.get_webview_window(MAIN).is_some() {
        let payload = app.state::<Reader>().collection_state_payload();
        let _ = app.emit_to(MAIN, "usage:collectionState", payload);
    }
}

fn start_collection_timer(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let reader = app.state::<Reader>();
        let mut last_watcher_collect: Option<std::time::Instant> = None;
        loop {
            let interval = blocking(app.clone(), Reader::scheduled_interval).await;
            let wake = reader.collection_wake.notified();
            let watcher_wake = reader.watcher_wake.notified();
            let Ok(Some(interval)) = interval else {
                wake.await;
                continue;
            };
            let delay = reader.collection_delay(interval);
            let triggered_by_watcher = tokio::select! {
                biased;
                _ = wake => continue,
                _ = watcher_wake => true,
                _ = tokio::time::sleep(Duration::from_millis(delay)) => false,
            };
            if triggered_by_watcher {
                // Enforce minimum cooldown between watcher-driven scans (8s active / 45s tray)
                // so high-frequency active agent log writes coalesce cleanly without pegging CPU.
                let min_cooldown = if reader.active.load(Ordering::Acquire) {
                    Duration::from_secs(8)
                } else {
                    Duration::from_secs(45)
                };
                if let Some(prev) = last_watcher_collect {
                    let elapsed = prev.elapsed();
                    if elapsed < min_cooldown {
                        tokio::time::sleep(min_cooldown - elapsed).await;
                    }
                }
                // Prevent error loops from bypassing backoff via continuous watcher events.
                let retry = reader
                    .collection_status
                    .lock()
                    .map(|s| s.retry)
                    .unwrap_or(0);
                if retry > 0 {
                    let watcher_backoff_ms = [3_000u64, 8_000, 20_000][(retry as usize - 1).min(2)];
                    tokio::time::sleep(Duration::from_millis(watcher_backoff_ms)).await;
                }
                last_watcher_collect = Some(std::time::Instant::now());
            }
            let collected = if triggered_by_watcher {
                let batch = reader
                    .source_watcher
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(SourceWatcher::drain_dirty));
                match batch {
                    Some(b) => {
                        let retry_batch = b.clone();
                        // Arm the notification BEFORE attempting acquisition so a concurrent
                        // `CollectionLease::drop` cannot cause a lost wakeup on `Busy`.
                        let done_wait = reader.collection_done.notified();
                        tokio::pin!(done_wait);
                        done_wait.as_mut().enable();
                        match blocking(app.clone(), move |r| r.collect_scheduled_batch(interval, &b)).await {
                            Ok(CollectOutcome::Updated) => Ok(true),
                            Ok(CollectOutcome::Unchanged) => Ok(false),
                            Ok(CollectOutcome::Busy) => {
                                let _ = tokio::time::timeout(
                                    Duration::from_millis(1500),
                                    done_wait,
                                )
                                .await;
                                if let Ok(guard) = reader.source_watcher.lock() {
                                    if let Some(ref watcher) = *guard {
                                        watcher.requeue_dirty(retry_batch);
                                    }
                                }
                                Ok(false)
                            }
                            Err(err) => Err(err),
                        }
                    }
                    None => Ok(false),
                }
            } else if reader.should_skip_idle_timer_walk() {
                if let Ok(mut st) = reader.collection_status.lock() {
                    st.checked_at = Some(iso_from_ms(now_ms()));
                }
                Ok(false)
            } else {
                blocking(app.clone(), move |r| r.collect_scheduled(interval)).await
            };
            if matches!(collected, Ok(true)) {
                if app.get_webview_window(MAIN).is_some() {
                    let _ = app.emit_to(MAIN, "usage:update", ());
                }
                #[cfg(windows)]
                if app.get_webview_window(crate::app_bus::TRAY_CARD_WINDOW).is_some() {
                    let _ = app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                }
            } else {
                // Always broadcast lightweight completion state on Unchanged/Err so the UI never
                // stays stuck showing "正在采集…" if `usage_get` raced with this background pass.
                emit_collection_state(&app);
            }
        }
    });
}

fn schedule_collection(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Yield briefly so the main window's initial `usage_get` serves the cached snapshot
        // in <20ms without contending on `self.store` during cold startup.
        tokio::time::sleep(Duration::from_millis(120)).await;
        match blocking(app.clone(), |reader| reader.collect_data(true, None)).await {
            Ok(true) => {
                let _ = app.emit_to(MAIN, "usage:update", ());
                emit_collection_state(&app);
                #[cfg(windows)]
                if app.get_webview_window(crate::app_bus::TRAY_CARD_WINDOW).is_some() {
                    let _ = app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                }
            }
            _ => {
                emit_collection_state(&app);
            }
        }
    });
}

#[tauri::command]
fn usage_performance_state(window: WebviewWindow) -> Result<PerformanceState, String> {
    let app = main_window_app(&window)?;
    let reader = app.state::<Reader>();
    reader.statistics.lock()
        .map(|metrics| metrics.requests)
        .map_err(|_| "READER_STORAGE_FAILED".to_owned())
}

#[tauri::command]
async fn usage_statistics_diagnostics(window: WebviewWindow) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    blocking(app, |reader| {
        // An observation must never open a ledger or collect a source.
        let owner = reader.store.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        let statistics = reader.statistics.lock().map_err(|_| "READER_STORAGE_FAILED")?;
        Ok(json!({
            "requests": statistics.requests,
            "lifecycle": statistics.lifecycle,
            "owner": owner.as_ref().map(|store| json!({
                "storage": store.diagnostics(),
                "collectionStages": null,
                "projection": null,
                "reader": null,
                "memory": null
            }))
        }))
    }).await
}

#[tauri::command]
async fn usage_set_refresh_interval(window: WebviewWindow, value: Value) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let state = blocking(app.clone(), move |reader| {
        reader.with_store(|store| {
            if let Err(error) = store.set_refresh_interval_ms(&value) {
                if error == "REFRESH_INTERVAL_INVALID" {
                    if let Ok(mut statistics) = reader.statistics.lock() {
                        statistics.lifecycle.rejected += 1;
                    }
                }
                return Err(error);
            }
            reader.collection_wake.notify_one();
            reader.usage_state_packed_for(store, None)
        })
    }).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(state)
}

#[tauri::command]
async fn usage_get(app: AppHandle, revision: Option<u64>) -> Result<Value, String> {
    app.state::<Reader>().count_probe_read(0);
    blocking(app, move |reader| {
        reader.with_store(|store| reader.usage_state_packed_for(store, revision))
    })
    .await
}

#[tauri::command]
async fn usage_refresh(app: AppHandle, revision: Option<u64>) -> Result<Value, String> {
    app.state::<Reader>().count_probe_read(1);
    let state = blocking(app.clone(), move |reader| reader.collect_with_revision_packed(revision)).await?;
    app.emit_to(MAIN, "usage:update", ())
        .map_err(|_| "READER_EVENT_FAILED")?;
    Ok(state)
}

#[tauri::command]
async fn usage_sessions(app: AppHandle, selection: Option<Value>) -> Result<tauri::ipc::Response, String> {
    app.state::<Reader>().count_probe_read(2);
    let bytes = blocking(app, move |reader| {
        reader.with_store(|store| store.session_list_packed(&selection.unwrap_or_else(|| json!({}))))
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes.session_bytes))
}

#[tauri::command]
async fn usage_session_summary(
    app: AppHandle,
    selection: Option<Value>,
) -> Result<usage_engine::SessionSummary, String> {
    blocking(app, move |reader| {
        reader.with_store(|store| store.session_summary(&selection.unwrap_or_else(|| json!({}))))
    })
    .await
}

#[tauri::command]
async fn usage_sources(app: AppHandle) -> Result<Value, String> {
    blocking(app, |reader| {
        reader.with_store(|store| {
            let app_data = if reader.probe { None } else { env::var("APPDATA").ok() };
            let local_app_data = if reader.probe { None } else { env::var("LOCALAPPDATA").ok() };
            let mut result = store.discover_with_places(usage_engine::agent_traces::Places {
                home: reader.source_home.as_deref().and_then(Path::to_str),
                app_data: app_data.as_deref(),
                local_app_data: local_app_data.as_deref(),
            });
            let custom = custom_sources::describe(store, &reader.custom_protected);
            let mut discovered = Vec::new();
            if let Some(sources) = result["sources"].as_array() {
                for source in sources {
                    discovered.push(json!({
                        "agent": source["agent"],
                        "installed": source["installed"],
                    }));
                }
            }
            for source in &custom {
                discovered.push(json!({
                    "agent": source["agent"],
                    "installed": source["installed"],
                }));
            }
            if let Ok(mut cached) = reader.discovered_sources.lock() {
                *cached = Value::Array(discovered);
            }
            result["custom"] = json!(custom);
            Ok(result)
        })
    })
    .await
}

#[tauri::command]
async fn usage_connections(app: AppHandle) -> Result<Value, String> {
    connections(app, quota_engine::connection_state::project_connections).await
}

#[tauri::command]
async fn usage_connections_v2(app: AppHandle) -> Result<Value, String> {
    connections(
        app,
        quota_engine::resource_connections::project_resource_connections,
    )
    .await
}

async fn connections(
    app: AppHandle,
    project: fn(quota_engine::connection_state::Inputs<'_>) -> Value,
) -> Result<Value, String> {
    #[cfg(windows)]
    let quota = app
        .state::<crate::quota_host::QuotaHost>()
        .quota_state(true)?;
    #[cfg(not(windows))]
    let quota = Value::Null;
    blocking(app, move |reader| {
        reader.with_store(|store| reader.project_connections_for(store, &quota, project))
    })
    .await
}

#[tauri::command]
async fn usage_set_enabled(app: AppHandle, value: bool) -> Result<Value, String> {
    let state = blocking(app.clone(), move |reader| {
        let state = reader.with_store(|store| {
            store.set_enabled(value)?;
            reader.collection_wake.notify_one();
            reader.usage_state_packed_for(store, None)
        })?;
        if value {
            reader.collect_with_preferences(true)
        } else {
            Ok(state)
        }
    })
    .await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(state)
}

#[tauri::command]
async fn usage_choose_source(
    window: WebviewWindow,
    app: AppHandle,
    agent: String,
) -> Result<Value, String> {
    if !usage_engine::agent_catalog::is_builtin(&agent) {
        return Err("SOURCE_REJECTED".to_owned());
    }
    let chosen = desktop_io::choose_source(window, agent == "cursor").await?;
    let saved = chosen.is_some();
    let state = blocking(app.clone(), move |reader| {
        reader.with_store(|store| {
            let Some(chosen) = chosen else {
                let mut state = reader.usage_state_packed_for(store, None)?;
                state["sourceSaved"] = json!(false);
                return Ok(state);
            };
            store.choose_source(&agent, chosen.to_str().ok_or("SOURCE_PATH_REJECTED")?)?;
            reader.invalidate_collection_scope();
            let mut state = reader.usage_state_packed_for(store, None)?;
            state["sourceSaved"] = json!(true);
            state["sourceSelection"] = json!(store.source_selection());
            Ok(state)
        })
    })
    .await?;
    if saved {
        let _ = app.emit_to(MAIN, "usage:update", ());
        schedule_collection(&app);
    }
    Ok(state)
}

#[tauri::command]
async fn usage_change_source(
    app: AppHandle,
    name: String,
    agent: Option<String>,
    value: Option<Value>,
) -> Result<Value, String> {
    let result = blocking(app.clone(), move |reader| reader.with_store(|store| {
        store.apply_source_selection(&name, agent.as_deref(), &value.unwrap_or(Value::Null))?;
        reader.invalidate_collection_scope();
        let selection = store.source_selection();
        let discovery = store.discover_selected_sources(reader.source_home.as_deref().and_then(|path| path.to_str()));
        let state = reader.usage_state_packed_for(store, None)?;
        Ok(json!({"saved":true,"selection":selection,"discovery":discovery,"discoveryError":null,"state":state}))
    })).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    if result["state"]["enabled"] == true {
        schedule_collection(&app);
    }
    Ok(result)
}

#[tauri::command]
async fn usage_reveal_source(window: WebviewWindow, file: String) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        let known = reader.with_store(|store| {
            Ok(custom_sources::is_granted_root(store, &file, &reader.custom_protected) || store.source_selection().iter().any(|entry| {
                entry["paths"]
                    .as_array()
                    .is_some_and(|paths| paths.iter().any(|entry| entry["path"] == file.as_str()))
            }))
        })?;
        if !known {
            return Err("SOURCE_PATH_UNKNOWN".to_owned());
        }
        if !usage_engine::pathx::std_path(&file).exists() {
            return Err("DIRECTORY_MISSING".to_owned());
        }
        tauri_plugin_opener::reveal_item_in_dir(file).map_err(|_| "DIRECTORY_OPEN_FAILED")?;
        Ok(json!({"shown": true}))
    })
    .await
}

fn custom_store<T>(
    reader: &Reader,
    operation: impl FnOnce(&mut CustomSources, &mut Store) -> Result<T, String>,
) -> Result<T, String> {
    reader.with_store(|store| {
        let mut custom = reader.custom.lock().map_err(|_| "CUSTOM_BUSY")?;
        operation(&mut custom, store)
    })
}

#[tauri::command]
async fn usage_custom_draft(window: WebviewWindow, id: Option<String>) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        custom_store(reader, |custom, store| custom.draft(store, id.as_deref(), None))
    }).await
}

#[tauri::command]
async fn usage_custom_choose(window: WebviewWindow, token: String) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    blocking(app, move |reader| {
        custom_store(reader, |custom, _| custom.validate_token(&token))?;
        let folders = window.dialog().file().set_parent(&window)
            .set_title("选择自定义 Agent 用量目录").blocking_pick_folders();
        let Some(folders) = folders else { return Ok(json!({"canceled":true})); };
        let roots = folders.into_iter().map(|folder| {
            let folder = folder.into_path().map_err(|_| "SOURCE_PATH_REJECTED")?;
            policy::local_path(folder.to_str().ok_or("SOURCE_PATH_REJECTED")?)
        }).collect::<Result<Vec<_>, _>>()?;
        custom_store(reader, |custom, store| custom.choose(store, &token, roots, &reader.custom_protected))
    }).await
}

#[tauri::command]
async fn usage_custom_sample(window: WebviewWindow, token: String) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        custom_store(reader, |custom, store| custom.sample(store, &token, &reader.custom_protected))
    }).await
}

#[tauri::command]
async fn usage_custom_preview(window: WebviewWindow, token: String, config: Value) -> Result<custom_sources::CustomPreview, String> {
    blocking(main_window_app(&window)?, move |reader| {
        custom_store(reader, |custom, store| custom.preview(store, &token, &config, &reader.custom_protected))
    }).await
}

#[tauri::command]
async fn usage_custom_apply(window: WebviewWindow, id: String) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let reply = blocking(app.clone(), move |reader| {
        custom_store(reader, |custom, store| {
            let mut result = custom.apply(store, &id, &reader.custom_protected)?;
            reader.invalidate_collection_scope();
            result["state"] = reader.usage_state_packed_for(store, None)?;
            Ok(result)
        })
    }).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(reply)
}

#[tauri::command]
async fn usage_custom_change(window: WebviewWindow, id: String, action: String, value: Option<bool>) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let reply = blocking(app.clone(), move |reader| {
        custom_store(reader, |custom, store| {
            let mut result = custom.change(store, &id, &action, value, &reader.custom_protected)?;
            reader.invalidate_collection_scope();
            result["state"] = reader.usage_state_packed_for(store, None)?;
            Ok(result)
        })
    }).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(reply)
}

fn import_custom_definition(file: &Path) -> Result<Value, String> {
    const LIMIT: u64 = 1024 * 1024;
    let invalid = || "CUSTOM_CONFIG_INVALID".to_owned();
    policy::local_path(file.to_str().ok_or_else(invalid)?)?;
    let name = file.file_name().and_then(|name| name.to_str()).ok_or_else(invalid)?.to_ascii_lowercase();
    let leading = name.split(['.', '_', '-']).next().unwrap_or_default();
    if matches!(leading, "auth" | "credentials" | "config" | "settings" | "storage" | "token" | "tokens") {
        return Err(invalid());
    }
    let metadata = fs::symlink_metadata(file).map_err(|_| invalid())?;
    if !metadata.file_type().is_file() || metadata.len() > LIMIT {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(file).map_err(|_| invalid())?.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| invalid())?;
    if bytes.len() > LIMIT as usize {
        return Err(invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

#[tauri::command]
async fn usage_custom_import(window: WebviewWindow) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        let picked = window.dialog().file().set_parent(&window)
            .set_title("导入 JSONL 解析配置").add_filter("解析配置", &["json"]).blocking_pick_file();
        let Some(picked) = picked else { return Ok(json!({"canceled":true})); };
        let file = picked.into_path().map_err(|_| "CUSTOM_CONFIG_INVALID")?;
        let config = import_custom_definition(&file)?;
        custom_store(reader, |custom, store| custom.draft(store, None, Some(&config)))
    }).await
}

#[tauri::command]
async fn usage_custom_export(window: WebviewWindow, id: String) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let config = blocking(app, move |reader| reader.with_store(|store| custom_sources::export(store, &id))).await?;
    let text = serde_json::to_string_pretty(&config).map_err(|_| "CUSTOM_CONFIG_INVALID")?;
    desktop_io::save(window, "导出解析配置", "AgentUsage-parser.json".to_owned(), "JSON", "json", text, None).await
}

#[tauri::command]
async fn usage_data_info(window: WebviewWindow) -> Result<Value, String> {
    let app = require_main_window(&window)?;
    let version = app.package_info().version.to_string();
    blocking(app, move |reader| {
        Ok(json!({
            "version": version,
            "path": reader.directory_name()?,
            "bytes": desktop_io::data_directory_bytes(&reader.usage_dir),
        }))
    })
    .await
}

#[tauri::command]
async fn usage_open_data(window: WebviewWindow) -> Result<(), String> {
    let app = require_main_window(&window)?;
    blocking(app, |reader| {
        fs::create_dir_all(&reader.usage_dir).map_err(|_| "DIRECTORY_OPEN_FAILED".to_owned())?;
        tauri_plugin_opener::open_path(&reader.usage_dir, None::<&str>)
            .map_err(|_| "DIRECTORY_OPEN_FAILED".to_owned())
    })
    .await
}

#[tauri::command]
async fn usage_workbench(app: AppHandle, selection: Option<Value>) -> Result<Value, String> {
    blocking(app, move |reader| {
        reader.with_store(|store| store.workbench(&selection.unwrap_or_else(|| json!({}))))
    })
    .await
}

#[tauri::command]
async fn usage_attention(app: AppHandle) -> Result<Value, String> {
    blocking(app, |reader| reader.with_store(|store| {
        let mut view = store.workbench(&json!({"period": "total", "project": "all"}))?;
        Ok(json!({"sources": [], "issues": view["issues"].take(),
            "omittedIssues": view["omittedIssues"].take(), "budgetOverview": view["budgetOverview"].take()}))
    })).await
}

#[tauri::command]
async fn usage_request_logs(app: AppHandle, query: Option<Value>) -> Result<Value, String> {
    blocking(app, move |reader| {
        reader.with_store(|store| store.request_logs(&query.unwrap_or_else(|| json!({}))))
    })
    .await
}

#[tauri::command]
async fn usage_pricing(app: AppHandle, view: Option<String>) -> Result<Value, String> {
    blocking(app, move |reader| {
        reader.with_store(|store| {
            let mut result = store.pricing(view.as_deref())?;
            if view.as_deref() != Some("coverage") {
                result["sync"] = reader.price_sync.status(store)?;
            }
            Ok(result)
        })
    })
    .await
}

fn main_window_app(window: &WebviewWindow) -> Result<AppHandle, String> {
    require_main_window(window)
}

async fn mutate_usage(
    window: WebviewWindow,
    update: impl FnOnce(&mut Store) -> Result<Value, String> + Send + 'static,
) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let result = blocking(app.clone(), move |reader| reader.with_store(update)).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(result)
}

#[tauri::command]
async fn usage_subscription(window: WebviewWindow, agent: String, fee: Option<Value>) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let state = blocking(app.clone(), move |reader| {
        reader.with_store(|store| {
            store.set_subscription(&agent, fee.as_ref().unwrap_or(&Value::Null))?;
            reader.usage_state_packed_for(store, None)
        })
    }).await?;
    let _ = app.emit_to(MAIN, "usage:update", ());
    Ok(state)
}

#[tauri::command]
async fn usage_price_save(window: WebviewWindow, entry: Value) -> Result<Value, String> {
    mutate_usage(window, move |store| store.set_price(&entry, false)).await
}

#[tauri::command]
async fn usage_price_reset(window: WebviewWindow, entry: Value) -> Result<Value, String> {
    mutate_usage(window, move |store| store.set_price(&entry, true)).await
}

#[tauri::command]
async fn usage_billing_save(window: WebviewWindow, value: Value) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let result = mutate_usage(window, move |store| store.set_billing(&value)).await?;
    app.state::<Reader>().price_sync.reschedule();
    Ok(result)
}

#[tauri::command]
async fn usage_price_probe(window: WebviewWindow, entry: Value) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        reader.with_store(|store| store.probe(&entry))
    })
    .await
}

#[tauri::command]
async fn usage_price_try(window: WebviewWindow, request: Value) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        reader.with_store(|store| store.price_try(&request))
    })
    .await
}

#[tauri::command]
async fn usage_price_plan(window: WebviewWindow, request: Value) -> Result<Value, String> {
    blocking(main_window_app(&window)?, move |reader| {
        reader.with_store(|store| store.price_plan(&request))
    })
    .await
}

#[tauri::command]
async fn usage_reprice(window: WebviewWindow) -> Result<Value, String> {
    mutate_usage(window, move |store| store.reprice()).await
}

#[tauri::command]
async fn usage_workbench_save(window: WebviewWindow, value: Value) -> Result<Value, String> {
    mutate_usage(window, move |store| store.save_workbench(&value)).await
}

#[tauri::command]
fn usage_session_labels(state: State<'_, Reader>) -> Result<Value, String> {
    let mut labels = state.labels.lock().map_err(|_| "READER_STORAGE_FAILED")?;
    labels.ensure_readable().map_err(|error| error.to_string())?;
    Ok(json!(labels.all()))
}

#[tauri::command]
async fn usage_session_label(app: AppHandle, key: String, patch: Value) -> Result<Value, String> {
    blocking(app, move |reader| {
        reader.with_store(|store| {
            if !store.has_session(&key) {
                return Err("SESSION_NOT_FOUND".to_owned());
            }
            let mut labels = reader.labels.lock().map_err(|_| "READER_STORAGE_FAILED")?;
            Ok(json!(labels
                .set(&key, &patch)
                .map_err(|error| error.to_string())?))
        })
    })
    .await
}

async fn read(app: AppHandle, key: String, request: TranscriptRequest) -> Result<Value, String> {
    let target = blocking(app.clone(), move |reader| {
        reader.with_store(|store| {
            store
                .transcript_target(&key)
                .map_err(|error| error.to_string())
        })
    })
    .await?;
    target
        .read(&app.state::<Reader>().tasks, request)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn usage_transcript(
    app: AppHandle,
    key: String,
    proof: Option<Value>,
) -> Result<Value, String> {
    app.state::<Reader>().count_probe_read(3);
    read(app, key, TranscriptRequest::Preview { proof }).await
}

#[tauri::command]
async fn usage_transcript_part(
    app: AppHandle,
    key: String,
    request: PartRequest,
) -> Result<Value, String> {
    app.state::<Reader>().count_probe_read(4);
    read(app, key, TranscriptRequest::Part(request)).await
}

#[tauri::command]
async fn usage_transcript_find(
    app: AppHandle,
    key: String,
    request: FindRequest,
) -> Result<Value, String> {
    read(app, key, TranscriptRequest::Find(request)).await
}

#[tauri::command]
async fn usage_transcript_stamp(app: AppHandle, key: String) -> Result<Value, String> {
    read(app, key, TranscriptRequest::Stamp).await
}

#[tauri::command]
async fn usage_transcript_facts(app: AppHandle, key: String) -> Result<Value, String> {
    app.state::<Reader>().count_probe_read(5);
    read(app, key, TranscriptRequest::Facts).await
}

#[tauri::command]
async fn usage_search_transcripts(app: AppHandle, request: SearchRequest) -> Result<Value, String> {
    let scan = blocking(app.clone(), |reader| {
        reader.with_store(|store| {
            store
                .transcript_search(request)
                .map_err(|error| error.to_string())
        })
    })
    .await?;
    scan.read(&app.state::<Reader>().tasks)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn usage_transcript_file_history(
    app: AppHandle,
    request: FileHistoryRequest,
) -> Result<Value, String> {
    let scan = blocking(app.clone(), |reader| {
        reader.with_store(|store| {
            store
                .transcript_file_history(request)
                .map_err(|error| error.to_string())
        })
    })
    .await?;
    scan.read(&app.state::<Reader>().tasks)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn usage_agent_use(window: WebviewWindow, request: Value) -> Result<Value, String> {
    let app = main_window_app(&window)?;
    let offset = match request.get("offset") {
        Some(value) => value.as_u64().and_then(|offset| usize::try_from(offset).ok()).ok_or("TRANSCRIPT_SEARCH_INVALID")?,
        None => 0,
    };
    let scan = blocking(app.clone(), move |reader| {
        reader.with_store(|store| Ok(store.transcript_agent_use(offset)))
    }).await?;
    scan.read(&app.state::<Reader>().tasks).await.map_err(|error| error.to_string())
}

#[tauri::command]
async fn probe_close(window: WebviewWindow) -> Result<(), String> {
    if !window.state::<Reader>().probe {
        return Err("READER_PROBE_DISABLED".to_owned());
    }
    window
        .close()
        .map_err(|_| "READER_WINDOW_FAILED".to_owned())
}

fn reader_roots(args: impl IntoIterator<Item = String>, fixture: bool) -> Result<Value, String> {
    let mut args = args.into_iter();
    if fixture {
        if args.next().is_some() {
            return Err("READER_ARGUMENT_INVALID".to_owned());
        }
        let home = env::temp_dir().join("home");
        let home = home.to_str().ok_or("READER_HOME_UNAVAILABLE")?;
        return Ok(policy::roots(home, &Default::default()));
    }
    let Some(flag) = args.next() else {
        return Ok(json!({}));
    };
    if flag != "--real-sources" {
        return Err("READER_ARGUMENT_INVALID".to_owned());
    }
    let selection = args.next().ok_or("READER_ARGUMENT_INVALID")?;
    if args.next().is_some() {
        return Err("READER_ARGUMENT_INVALID".to_owned());
    }
    let home = env::var("USERPROFILE").map_err(|_| "READER_HOME_UNAVAILABLE")?;
    let all = policy::roots(&home, &env::vars().collect());
    if selection == "all" {
        return Ok(all);
    }
    let mut roots = json!({});
    for name in selection.split(',') {
        if !matches!(name, "codex" | "claude") {
            return Err("READER_ARGUMENT_INVALID".to_owned());
        }
        roots[name] = all[name].clone();
    }
    Ok(roots)
}

fn browser_arguments(probe: bool) -> String {
    let mut arguments = concat!(
        "--js-flags=--max-old-space-size=128 ",
        "--disable-background-networking ",
        "--disable-component-update ",
        "--disable-sync ",
        "--disable-default-apps ",
        "--disable-extensions ",
        "--disk-cache-size=16777216 ",
        "--renderer-process-limit=2 ",
        "--disable-features=msWebOOUI,msPdfOOUI,Translate,MediaRouter,OptimizationHints,InterestFeedContentSuggestions"
    )
    .to_owned();
    if crate::software_rendering_requested() {
        arguments.push_str(" --disable-gpu --disable-gpu-compositing");
    }
    if probe {
        arguments.push_str(" --remote-debugging-port=0 --remote-debugging-address=127.0.0.1");
    }
    arguments
}

fn open_main(app: &AppHandle) -> tauri::Result<()> {
    let reader = app.state::<Reader>();
    let Ok(_opening) = reader.opening.try_lock() else {
        return Ok(());
    };
    if let Some(window) = app.get_webview_window(MAIN) {
        if window.is_minimized()? {
            window.unminimize()?;
        }
        return window.set_focus();
    }
    reader.active.store(true, Ordering::Release);
    #[cfg(windows)]
    let dark_theme = crate::tray_card::current_dark_theme(app);
    let builder = WebviewWindowBuilder::new(
        app,
        MAIN,
        WebviewUrl::App("design/desktop-reference/index.html".into()),
    )
    .title("Helm")
    .inner_size(1480.0, 960.0)
    .min_inner_size(800.0, 480.0)
    .decorations(false)
    .initialization_script("document.documentElement.classList.add('tauri-reader');")
    .additional_browser_args(&browser_arguments(reader.probe))
    .data_directory(reader.profile_dir.join("WebView2"))
    .on_navigation(|url| {
        let allowed_origin = (url.scheme() == "http" && url.host_str() == Some("tauri.localhost"))
            || (url.scheme() == "tauri" && url.host_str() == Some("localhost"));
        allowed_origin && url.path() == "/design/desktop-reference/index.html"
    })
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .on_menu_event(window_shell::menu_event);
    #[cfg(windows)]
    let builder = builder
        .theme(Some(if dark_theme {
            tauri::Theme::Dark
        } else {
            tauri::Theme::Light
        }))
        .background_color(crate::tray_card::theme_background(dark_theme))
        .visible(false)
        .maximized(app.state::<crate::desktop_shell::DesktopShell>().maximized());
    let _window = builder.build()?;
    #[cfg(windows)]
    {
        crate::app_bus::disable_webview_non_client_region(&_window);
        window_shell::show_main(&_window)?;
    }
    Ok(())
}

fn schedule_open(app: &AppHandle) {
    schedule_open_command(app, None);
}

pub(crate) fn schedule_open_command(app: &AppHandle, command: Option<String>) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(command) = command {
            let reader = app.state::<Reader>();
            if let Ok(mut pending) = reader.pending_command.lock() {
                *pending = Some(command);
            };
        }
        if open_main(&app).is_err() {
            eprintln!("READER_WINDOW_FAILED");
        } else {
            let _ = app.emit_to(MAIN, "window:openCommandPending", ());
        }
    });
}

#[tauri::command]
fn desktop_take_open_command(window: WebviewWindow) -> Result<Option<String>, String> {
    require_main_window(&window)?;
    window
        .state::<Reader>()
        .pending_command
        .lock()
        .map(|mut command| command.take())
        .map_err(|_| "READER_WINDOW_FAILED".to_owned())
}

fn populate_mini_cache(app: &AppHandle, store: &mut Store) {
    let reader = app.state::<Reader>();
    reader.populate_mini_cache_from_store(store);
}

fn ensure_mini_cache_loaded(app: &AppHandle) {
    let reader = app.state::<Reader>();
    if let Ok(mut owner) = reader.store.lock() {
        if let Some(store) = owner.as_mut() {
            populate_mini_cache(app, store);
            return;
        }
    }
    if app
        .try_state::<crate::mini_cache::MiniCache>()
        .and_then(|cache| cache.get())
        .is_some()
    {
        return;
    }
    if let Ok(dir) = reader.directory_name() {
        if let Ok(mut temp_store) = Store::new(dir, &reader.roots) {
            populate_mini_cache(app, &mut temp_store);
            drop(temp_store);
            crate::mini_cache::reclaim_process_memory();
        }
    }
}

fn release_store_inner(app: &AppHandle) {
    let reader = app.state::<Reader>();
    let Ok(mut owner) = reader.store.lock() else {
        return;
    };
    if !reader.active.load(Ordering::Acquire) {
        if let Some(store) = owner.as_mut() {
            populate_mini_cache(app, store);
        }
        owner.take();
        if let Ok(mut statistics) = reader.statistics.lock() {
            statistics.requests.worker_present = false;
        }
        if let Ok(mut slot) = reader.codex_maintenance.lock() {
            slot.take();
        }
        drop(owner);
        #[cfg(windows)]
        reader.config.release_window();
        if let Ok(mut custom) = reader.custom.lock() {
            *custom = CustomSources::default();
        }
        if let Ok(mut scan) = reader.scan_cache.lock() {
            scan.take();
        }
        if let Ok(mut walk) = reader.last_walk.lock() {
            walk.take();
        }
        if let Ok(mut version) = reader.snapshot_version.lock() {
            version.last_selected = None;
        }
        clear_ephemeral_caches();
        reader.projects.trim_caches();
        crate::mini_cache::reclaim_process_memory();
    }
}

fn release_store(app: &AppHandle, open_mini_after: bool) {
    let reader = app.state::<Reader>();
    reader.active.store(false, Ordering::Release);
    reader.collection_wake.notify_one();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        release_store_inner(&app);
        #[cfg(windows)]
        {
            if open_mini_after {
                ensure_mini_cache_loaded(&app);
                let reader = app.state::<Reader>();
                let profile = reader.profile_dir.join("WebView2");
                let args = browser_arguments(reader.probe);
                crate::tray_card::open_at_bottom_right(&app, &profile, &args);
            }
            let _ = app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
        }
        #[cfg(not(windows))]
        let _ = open_mini_after;
    });
}

pub(crate) fn allow_exit_retry(app: &AppHandle) {
    let reader = app.state::<Reader>();
    reader.shutdown_pending.store(false, Ordering::Release);
    reader.collection_wake.notify_one();
}

pub(crate) fn prepare_shutdown(app: &AppHandle, _close_update: bool) -> Result<(), &'static str> {
    let reader = app.state::<Reader>();
    if reader.shutdown_pending.swap(true, Ordering::AcqRel) {
        return Err("READER_EXIT_BUSY");
    }
    if let Ok(mut watcher) = reader.source_watcher.lock() {
        watcher.take();
    }
    reader.collection_wake.notify_one();
    let result = (|| {
        // Respect global lock order (`collection` -> `store` -> `scan_cache`) so any in-flight
        // scan and out-of-store SQLite cache flush drain completely before exit.
        drop(reader.collection.lock().map_err(|_| "READER_STORAGE_FAILED")?);
        drop(reader.store.lock().map_err(|_| "READER_STORAGE_FAILED")?);
        drop(reader.scan_cache.lock().map_err(|_| "READER_STORAGE_FAILED")?);
        #[cfg(windows)]
        if _close_update {
            tauri::async_runtime::block_on(app.state::<crate::update_host::UpdateHost>().close());
        }
        #[cfg(windows)]
        crate::tray_card::close(app);
        #[cfg(windows)]
        if let Some(dock) = app.try_state::<crate::dock_bar::DockBar>() {
            dock.close();
        }
        #[cfg(windows)]
        if tauri::async_runtime::block_on(reader.installers.close()).is_err() {
            return Err("INSTALL_CLEANUP_UNCONFIRMED");
        }
        tauri::async_runtime::block_on(price_sync::close(app));
        #[cfg(windows)]
        tauri::async_runtime::block_on(app.state::<crate::github_host::GithubHost>().close());
        #[cfg(windows)]
        if tauri::async_runtime::block_on(app.state::<crate::quota_host::QuotaHost>().close())
            .is_err()
        {
            return Err("PROVIDER_SHUTDOWN_FAILED");
        }
        #[cfg(windows)]
        if let Some(listener) = app.try_state::<crate::single_instance::Listener>() {
            listener.close();
        }
        #[cfg(windows)]
        app.state::<crate::desktop_shell::DesktopShell>().close();
        Ok(())
    })();
    if result.is_err() {
        allow_exit_retry(app);
    }
    result
}

fn schedule_quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = prepare_shutdown(&app, true) {
            if error != "READER_EXIT_BUSY" {
                eprintln!("{error}");
            }
            return;
        }
        if let Some(window) = app.get_webview_window(MAIN) {
            if window.destroy().is_err() {
                eprintln!("READER_WINDOW_FAILED");
            }
            for _ in 0..50 {
                if app.get_webview_window(MAIN).is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        app.exit(0);
    });
}

#[cfg(all(windows, not(test)))]
fn probe_allocator() -> Option<Value> {
    use std::ffi::c_char;
    unsafe extern "C" {
        fn mi_stats_get_json(size: usize, buffer: *mut c_char) -> *mut c_char;
    }
    let mut buffer = [0u8; 32 * 1024];
    // SAFETY: The linked mimalloc fills the provided writable buffer up to
    // the supplied length. We check its returned buffer and the terminator.
    let ptr = unsafe { mi_stats_get_json(buffer.len(), buffer.as_mut_ptr().cast()) };
    if ptr != buffer.as_mut_ptr().cast() {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0)?;
    let row: Value = serde_json::from_slice(&buffer[..end]).ok()?;
    Some(json!({
        "version":row["mimalloc_version"],
        "reserved":row["reserved"],
        "committed":row["committed"],
        "mallocNormal":row["malloc_normal"],
        "mallocHuge":row["malloc_huge"],
        "mallocRequested":row["malloc_requested"],
        "threads":row["threads"]
    }))
}

#[cfg(all(windows, test))]
fn probe_allocator() -> Option<Value> {
    None
}

fn probe_input(app: AppHandle) -> io::Result<()> {
    std::thread::Builder::new()
        .name("reader-probe".into())
        .spawn(move || {
            for command in io::stdin().lock().lines() {
                match command.as_deref() {
                    Ok("open") => schedule_open(&app),
                    Ok("memory") if app.state::<Reader>().cold_tray_probe => {
                        let reader = app.state::<Reader>();
                        #[cfg(windows)]
                        let allocator = probe_allocator();
                        #[cfg(not(windows))]
                        let allocator: Option<Value> = None;
                        println!("{}", json!({
                            "mainWindow":app.get_webview_window(MAIN).is_some(),
                            "webviewProfileCreated":reader.profile_dir.join("WebView2").exists(),
                            "storeLive":reader.store.try_lock().ok().map(|slot| slot.is_some()),
                            "calls":reader.probe_reads.each_ref().map(|value| value.load(Ordering::Relaxed)),
                            "allocator":allocator
                        }));
                    }
                    #[cfg(windows)]
                    Ok("website-fixture") if app.state::<Reader>().cold_tray_probe => {
                        let app = app.clone();
                        let root = app.state::<Reader>().profile_dir.clone();
                        tauri::async_runtime::spawn(async move {
                            let result = crate::website_login::fixture(app, root).await;
                            println!("{}", match result {
                                Ok(result) => json!({"loginFixture":result}),
                                Err(error) => json!({"loginFixtureError":error.to_string()}),
                            });
                        });
                    }
                    #[cfg(windows)]
                    Ok("tray") => {
                        if let Ok(Some(monitor)) = app.primary_monitor() {
                            let area = monitor.work_area();
                            let anchor = tauri::Rect {
                                position: tauri::PhysicalPosition::new(
                                    area.position.x + area.size.width as i32 - 70,
                                    area.position.y + area.size.height as i32,
                                )
                                .into(),
                                size: tauri::PhysicalSize::new(24, 24).into(),
                            };
                            let reader = app.state::<Reader>();
                            crate::tray_card::toggle(
                                &app,
                                anchor,
                                &reader.profile_dir.join("WebView2"),
                                &browser_arguments(reader.probe),
                            );
                        }
                    }
                    Ok("quit") => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            schedule_quit(&app);
        })?;
    Ok(())
}

fn setup(app: &mut tauri::App, _quota_dir: &Path) -> Result<(), Box<dyn Error>> {
    let mini_cache = app.state::<Reader>().mini_cache.clone();
    app.manage(mini_cache);
    #[cfg(windows)]
    {
        app.manage(crate::app_bus::AppHooks {
            open_main: Box::new(|app, command| schedule_open_command(app, command)),
            quit_app: Box::new(|app| schedule_quit(app)),
            enter_lightweight: Box::new(|app| {
                let reader = app.state::<Reader>();
                if reader.probe {
                    return;
                }
                if let Some(window) = app.get_webview_window(MAIN) {
                    if window.destroy().is_ok() {
                        release_store(app, false);
                    }
                } else {
                    crate::mini_cache::reclaim_process_memory();
                    let _ = app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                }
            }),
            sync_dock: Box::new(|app| {
                if let Some(dock) = app.try_state::<crate::dock_bar::DockBar>() {
                    dock.update(crate::tray_card::build_dock_snapshot(app));
                }
            }),
            refresh_mini: Box::new(|app| {
                Box::pin(async move {
                    // Kick off usage refresh asynchronously so mini-window quota refresh returns
                    // immediately without blocking on disk scans, and emit tray:update once usage finishes.
                    let bg_app = app.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let reader = bg_app.state::<Reader>();
                        if reader.active.load(Ordering::Acquire) {
                            let updated = reader.collect_data(false, None).unwrap_or(false);
                            if updated {
                                let _ = bg_app.emit_to(MAIN, "usage:update", ());
                                #[cfg(windows)]
                                let _ = bg_app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                            } else {
                                emit_collection_state(&bg_app);
                            }
                        } else if let Ok(collection_guard) = reader.collection.try_lock() {
                            let _lease = CollectionLease::from_guard(&reader, collection_guard);
                            let mut pending_cache_flush: Option<Option<i64>> = None;
                            if let Ok(dir) = reader.directory_name() {
                                if let Ok(mut temp_store) = Store::new(dir, &reader.roots) {
                                    let salt = temp_store.state["salt"].as_str().map(str::to_owned);
                                    let roots = temp_store.source_roots();
                                    let seq = temp_store.state["sequence"].as_i64().unwrap_or(0);
                                    if let Some(salt) = salt {
                                        if let Ok((stamp, scan_bundle)) =
                                            reader.scan(&roots, &salt, false, Some(seq), None)
                                        {
                                            if let Some((scan, delta)) = scan_bundle {
                                                if let Ok(pending) = reader.commit_scan_with_delta(
                                                    &mut temp_store,
                                                    stamp,
                                                    Some(&scan),
                                                    Some(&delta),
                                                ) {
                                                    pending_cache_flush = pending;
                                                }
                                            }
                                        }
                                    }
                                    reader.populate_mini_cache_from_store_with_collecting(&mut temp_store, false);
                                    drop(temp_store);
                                    reader.flush_scan_cache_outside_store(pending_cache_flush);
                                    crate::mini_cache::reclaim_process_memory();
                                    #[cfg(windows)]
                                    let _ = bg_app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                                }
                            }
                        }
                    });
                    let _ = crate::quota_host::refresh_from_mini(&app).await;
                    crate::app_bus::emit_quota_events(&app);
                    Ok(())
                })
            }),
            prepare_shutdown: Box::new(|app, close_update| prepare_shutdown(app, close_update)),
            allow_exit_retry: Box::new(|app| allow_exit_retry(app)),
            import_legacy_usage: Box::new(|app, source| import_legacy_usage(app, source)),
            select_legacy: Box::new(|app| crate::quota_host::select_legacy(app)),
            github_sync_body: Box::new(|app, device, at| Box::pin(github_sync_body(app, device, at))),
            read_quota_accounts: Box::new(|app| {
                let host = app.state::<crate::quota_host::QuotaHost>();
                host.quota_state(true)
                    .ok()
                    .and_then(|result| result["accounts"].as_array().cloned())
            }),
            refresh_codex: Box::new(|app, id, automatic| {
                Box::pin(async move {
                    let host = app.state::<crate::quota_host::QuotaHost>();
                    crate::codex_host::refresh(&host, &app, &id, automatic).await
                })
            }),
        });
        let reader = app.state::<Reader>();
        let host = crate::quota_host::QuotaHost::open(_quota_dir, reader.probe)?;
        let shell = crate::desktop_shell::DesktopShell::open(
            _quota_dir, host.accounts.has_accounts()?, app.config().bundle.active && !reader.probe,
        );
        app.manage(host);
        app.manage(shell);
        crate::codex_host::discover(app.handle());
        let github_dir = _quota_dir.parent().ok_or("READER_STORAGE_FAILED")?.join("github");
        app.manage(crate::github_host::GithubHost::open(&github_dir, reader.probe));
        app.manage(crate::update_host::UpdateHost::open(app.handle()));
        crate::update_host::start(app.handle());
        crate::desktop_shell::start(app.handle())?;
        if !reader.probe && reader.fixture_legacy_source.is_none() {
            let wake_app = app.handle().clone();
            app.manage(crate::single_instance::Listener::start(
                crate::single_instance::WAKE_EVENT,
                move || schedule_open(&wake_app),
            ));
        } else {
            app.manage(crate::single_instance::Listener::empty());
        }
        app.manage(crate::tray_card::TrayCard::default());
        let dock = if reader.probe {
            crate::dock_bar::DockBar::disabled()
        } else {
            let click_app = app.handle().clone();
            let open_app = app.handle().clone();
            let hide_app = app.handle().clone();
            let quit_app = app.handle().clone();
            let theme_app = app.handle().clone();
            crate::dock_bar::DockBar::start(crate::dock_bar::DockCallbacks {
                on_click: std::sync::Arc::new(move |x, y, w, h| {
                    let app = click_app.clone();
                    if app
                        .get_webview_window(crate::app_bus::TRAY_CARD_WINDOW)
                        .is_some()
                    {
                        crate::tray_card::close(&app);
                        return;
                    }
                    let gui_app = app.clone();
                    let bg_app = app.clone();
                    let anchor = tauri::Rect {
                        position: tauri::PhysicalPosition::new(x, y).into(),
                        size: tauri::PhysicalSize::new(w.max(1) as u32, h.max(1) as u32).into(),
                    };
                    let _ = app.run_on_main_thread(move || {
                        let reader = gui_app.state::<Reader>();
                        crate::tray_card::toggle(
                            &gui_app,
                            anchor,
                            &reader.profile_dir.join("WebView2"),
                            &browser_arguments(reader.probe),
                        );
                    });
                    tauri::async_runtime::spawn_blocking(move || {
                        ensure_mini_cache_loaded(&bg_app);
                        let _ = bg_app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                    });
                }),
                on_open_main: std::sync::Arc::new(move || {
                    crate::tray_card::close(&open_app);
                    schedule_open(&open_app);
                }),
                on_hide_dock: std::sync::Arc::new(move || {
                    let app = hide_app.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = app.state::<crate::desktop_shell::DesktopShell>().set_dock_pins(Vec::new());
                        crate::app_bus::sync_dock_bar(&app);
                        let _ = app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                    });
                }),
                on_quit: std::sync::Arc::new(move || {
                    schedule_quit(&quit_app);
                }),
                on_theme_change: std::sync::Arc::new(move || {
                    crate::app_bus::sync_dock_bar(&theme_app);
                    crate::tray_card::sync_theme(&theme_app);
                }),
            })
        };
        app.manage(dock);
        crate::app_bus::sync_dock_bar(app.handle());
        crate::quota_host::warm_http(app.handle());
        crate::quota_host::start_timer(app.handle());
        crate::quota_host::start_passive(app.handle());
    }
    let open = MenuItem::with_id(app, "reader-open", "打开 Helm", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "reader-quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let icon = app.default_window_icon().ok_or("READER_ICON_UNAVAILABLE")?;
    #[cfg(windows)]
    let tray = TrayIconBuilder::with_id(crate::desktop_shell::TRAY);
    #[cfg(not(windows))]
    let tray = TrayIconBuilder::new();
    tray.icon(icon.clone())
        .tooltip("Helm")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "reader-open" => {
                #[cfg(windows)]
                crate::tray_card::close(app);
                schedule_open(app);
            }
            "reader-quit" => schedule_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } => {
                #[cfg(windows)]
                {
                    let app = tray.app_handle().clone();
                    if app
                        .get_webview_window(crate::app_bus::TRAY_CARD_WINDOW)
                        .is_some()
                    {
                        crate::tray_card::close(&app);
                        return;
                    }
                    let gui_app = app.clone();
                    let bg_app = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        let reader = gui_app.state::<Reader>();
                        crate::tray_card::toggle(
                            &gui_app,
                            rect,
                            &reader.profile_dir.join("WebView2"),
                            &browser_arguments(reader.probe),
                        );
                    });
                    tauri::async_runtime::spawn_blocking(move || {
                        ensure_mini_cache_loaded(&bg_app);
                        let _ = bg_app.emit_to(crate::app_bus::TRAY_CARD_WINDOW, "tray:update", ());
                    });
                }
                #[cfg(not(windows))]
                {
                    let _ = rect;
                    schedule_open(tray.app_handle());
                }
            }
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                #[cfg(windows)]
                crate::tray_card::close(tray.app_handle());
                schedule_open(tray.app_handle());
            }
            _ => {}
        })
        .build(app)?;
    price_sync::start(app.handle());
    start_collection_timer(app.handle());
    if !app.state::<Reader>().start_in_tray {
        open_main(app.handle())?;
        if app.state::<Reader>().collect_in_tray {
            schedule_collection(app.handle());
        }
    }
    if app.state::<Reader>().probe {
        probe_input(app.handle().clone())?;
    }
    Ok(())
}

fn lock_ledger_directory(directory: &Path) -> Result<File, Box<dyn Error>> {
    fs::create_dir_all(directory)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".ledger.lock"))?;
    lock.try_lock()?;
    Ok(lock)
}

fn is_command_allowed_for_label(label: &str, command: &str) -> bool {
    if label == MAIN {
        return true;
    }
    #[cfg(windows)]
    if label == crate::app_bus::TRAY_CARD_WINDOW {
        // Security (P1-6): Strict least-privilege boundary — tray-card may ONLY invoke `tray_*` commands.
        return command.starts_with("tray_");
    }
    let _ = command;
    false
}

fn local_ipc(
    dispatch: impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool,
) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool {
    move |invoke| {
        let label = invoke.message.webview_ref().label();
        let command = invoke.message.command();
        if !is_local_window_label(label) || !is_command_allowed_for_label(label, command) {
            // Third-party login views and unauthorized mini-card commands are rejected centrally.
            invoke.resolver.reject(IPC_SENDER_REJECTED);
            return true;
        }
        dispatch(invoke)
    }
}

fn should_persist_webview(probe: bool, ledger_restart: bool) -> bool {
    !probe && !ledger_restart
}

fn persistent_webview_dir(app_data: &Path) -> PathBuf {
    app_data.join("webview")
}

pub fn run() -> Result<(), String> {
    let mut args = env::args().skip(1).peekable();
    let probe = args.next_if(|flag| flag == "--probe").is_some();
    let fixture = probe && args.next_if(|flag| flag == "--fixture").is_some();
    let cold_tray_probe = fixture && args.next_if(|flag| flag == "--cold-tray").is_some();
    let ledger_restart = fixture && args.next_if(|flag| flag == "--ledger-restart").is_some();
    let tray_collection_fixture = ledger_restart && args.next_if(|flag| flag == "--tray-collection").is_some();
    #[cfg(windows)]
    let start_in_tray = cold_tray_probe || !probe && args.next_if(|flag| {
        flag == quota_engine::windows_startup::START_IN_TRAY
    }).is_some();
    #[cfg(not(windows))]
    let start_in_tray = cold_tray_probe;
    let roots = reader_roots(args, fixture)?;
    let persist_webview = should_persist_webview(probe, ledger_restart);
    #[cfg(windows)]
    let (mut initial_lock, persistent_profile_dir) = if persist_webview {
        let app_data = env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| "READER_STORAGE_FAILED".to_owned())?;
        let app_root = app_data.join("dev.quotadock.reader");
        let usage_dir = app_root.join("usage");
        match lock_ledger_directory(&usage_dir) {
            Ok(lock) => {
                let webview_dir = persistent_webview_dir(&app_root);
                fs::create_dir_all(&webview_dir).map_err(|_| "READER_STORAGE_FAILED".to_owned())?;
                (Some((usage_dir, lock)), Some(webview_dir))
            }
            Err(_) => {
                for step in 0..10 {
                    if crate::single_instance::signal(crate::single_instance::WAKE_EVENT) {
                        return Ok(());
                    }
                    if step < 9 {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                return Err("READER_STORAGE_FAILED".to_owned());
            }
        }
    } else {
        (None, None)
    };
    #[cfg(not(windows))]
    let persistent_profile_dir: Option<PathBuf> = None;
    let (ephemeral_profile, profile_dir) = match persistent_profile_dir {
        Some(dir) => (None, dir),
        None => {
            let directory = crate::webview_profile::Profile::new(crate::webview_profile::MAIN_PREFIX)
                .map_err(|_| "READER_STORAGE_FAILED")?;
            let path = directory.path().to_owned();
            (Some(directory), path)
        }
    };
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init());
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_notification::init());
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    let app = builder.setup(move |app| {
            let _ = tauri::async_runtime::spawn_blocking(|| {
                crate::webview_profile::sweep();
                let _ = usage_engine::sqlite_memory::sweep_snapshots();
            });
            let roots = if app.config().bundle.active && !probe
                && roots.as_object().is_some_and(serde_json::Map::is_empty)
            {
                env::var("USERPROFILE")
                    .ok()
                    .map(|home| policy::roots(&home, &env::vars().collect()))
                    .unwrap_or(roots)
            } else {
                roots
            };
            let (usage_dir, ledger_lock) = if probe && !ledger_restart {
                (profile_dir.clone(), None)
            } else {
                #[cfg(windows)]
                let prelocked = initial_lock.take();
                #[cfg(not(windows))]
                let prelocked: Option<(PathBuf, File)> = None;
                if let Some((usage_dir, lock)) = prelocked {
                    (usage_dir, Some(lock))
                } else {
                    let app_data = if ledger_restart {
                        env::temp_dir()
                            .join("fixture-app-data")
                            .join(&app.config().identifier)
                    } else {
                        app.path().app_data_dir()?
                    };
                    let usage_dir = app_data.join("usage");
                    let lock = lock_ledger_directory(&usage_dir)?;
                    (usage_dir, Some(lock))
                }
            };
            let quota_dir = if ledger_restart {
                usage_dir.parent().ok_or("READER_STORAGE_FAILED")?.join("quota")
            } else if probe {
                profile_dir.join("quota")
            } else {
                app.path().app_data_dir()?.join("quota")
            };
            let custom_protected = [&usage_dir, &profile_dir, &quota_dir].into_iter()
                .map(|path| path.to_str().map(str::to_owned).ok_or("READER_STORAGE_FAILED"))
                .collect::<Result<Vec<_>, _>>()?;
            let reader = Reader {
                store: Mutex::new(None),
                statistics: Mutex::default(),
                collection_wake: tokio::sync::Notify::new(),
                collection_done: std::sync::Arc::new(tokio::sync::Notify::new()),
                collecting: AtomicBool::new(false),
                collection_seq: std::sync::atomic::AtomicU64::new(0),
                collection: Mutex::new(()),
                opening: Mutex::new(()),
                pending_command: Mutex::new(None),
                active: AtomicBool::new(!start_in_tray),
                shutdown_pending: AtomicBool::new(false),
                labels: Mutex::new(SessionLabels::open(&usage_dir)),
                custom: Mutex::new(CustomSources::default()),
                codex_maintenance: Mutex::new(None),
                #[cfg(windows)]
                config: config_host::ConfigHost::default(),
                #[cfg(windows)]
                inventory: agent_inventory_host::InventoryHost::default(),
                #[cfg(windows)]
                installers: agent_install_host::InstallHost::open(usage_dir.join("agent-tools")),
                #[cfg(windows)]
                agent_setup: agent_setup_host::SetupHost::default(),
                projects: project_host::ProjectHost::default(),
                governance: helm_governance::GovernanceScheduler::default(),
                custom_protected,
                price_sync: price_sync::PriceSync::default(),
                tasks: TranscriptTasks::new(Duration::from_secs(30)),
                mini_cache: crate::mini_cache::MiniCache::default(),
                collection_status: Mutex::default(),
                scan_cache: Mutex::new(None),
                last_walk: Mutex::new(None),
                source_watcher: Mutex::new(None),
                watcher_wake: std::sync::Arc::new(tokio::sync::Notify::new()),
                snapshot_version: Mutex::default(),
                discovered_sources: Mutex::new(Value::Null),
                usage_dir,
                profile_dir,
                _ledger_lock: ledger_lock,
                source_home: if fixture {
                    Some(env::temp_dir().join("home"))
                } else {
                    env::var_os("USERPROFILE").map(PathBuf::from)
                },
                probe,
                fixture_legacy_source: ledger_restart.then(|| env::temp_dir().join("legacy-electron")),
                cold_tray_probe,
                collect_in_tray: !probe || tray_collection_fixture,
                start_in_tray,
                probe_reads: Default::default(),
                roots,
            };
            if probe && !tray_collection_fixture && !start_in_tray
                && reader.roots.as_object().is_some_and(|roots| !roots.is_empty())
            {
                reader.collect_with_preferences(true).map_err(|_| "READER_COLLECTION_FAILED")?;
            }
            app.manage(AppRuntime {
                probe: reader.probe,
                fixture_legacy_source: reader.fixture_legacy_source.clone(),
            });
            app.manage(reader);
            setup(app, &quota_dir)
        })
        .invoke_handler(local_ipc(tauri::generate_handler![
            #[cfg(windows)]
            crate::quota_host::quota_get,
            #[cfg(windows)]
            crate::desktop_shell::shell_get,
            #[cfg(windows)]
            crate::desktop_shell::shell_set,
            #[cfg(windows)]
            crate::desktop_shell::shell_read_history,
            #[cfg(windows)]
            crate::github_host::github_get,
            #[cfg(windows)]
            crate::github_host::github_connect,
            #[cfg(windows)]
            crate::github_host::github_connect_token,
            #[cfg(windows)]
            crate::github_host::github_connect_gh,
            #[cfg(windows)]
            crate::github_host::github_create_repo,
            #[cfg(windows)]
            crate::github_host::github_repo_overview,
            #[cfg(windows)]
            crate::github_host::github_search_repos,
            #[cfg(windows)]
            crate::github_host::github_inspect_remote_repo,
            #[cfg(windows)]
            crate::github_host::github_remote_file,
            #[cfg(windows)]
            crate::github_host::github_cancel,
            #[cfg(windows)]
            crate::github_host::github_disconnect,
            #[cfg(windows)]
            crate::github_host::github_repositories,
            #[cfg(windows)]
            crate::github_host::github_set_sync,
            #[cfg(windows)]
            crate::github_host::github_sync_now,
            #[cfg(windows)]
            crate::github_host::github_copy_code,
            #[cfg(windows)]
            crate::github_host::github_open,
            #[cfg(windows)]
            crate::update_host::update_get,
            #[cfg(windows)]
            crate::update_host::update_check,
            #[cfg(windows)]
            crate::update_host::update_cancel,
            #[cfg(windows)]
            crate::update_host::update_install,
            #[cfg(windows)]
            crate::update_host::update_open,
            #[cfg(windows)]
            crate::codex_host::quota_choose_executable,
            #[cfg(windows)]
            crate::codex_host::quota_login,
            #[cfg(windows)]
            crate::codex_host::quota_cancel,
            #[cfg(windows)]
            crate::codex_host::quota_refresh,
            #[cfg(windows)]
            crate::codex_host::quota_remove,
            #[cfg(windows)]
            crate::quota_host::quota_providers,
            #[cfg(windows)]
            crate::quota_host::quota_provider_connect,
            #[cfg(windows)]
            crate::quota_host::quota_provider_website_login,
            #[cfg(windows)]
            crate::quota_host::quota_provider_client_login,
            #[cfg(windows)]
            crate::quota_host::quota_provider_website_cancel,
            #[cfg(windows)]
            crate::quota_host::quota_provider_guide,
            #[cfg(windows)]
            crate::quota_host::quota_provider_passive_guide,
            #[cfg(windows)]
            crate::quota_host::quota_provider_action,
            #[cfg(windows)]
            crate::quota_host::quota_provider_experimental,
            #[cfg(windows)]
            crate::quota_host::quota_refresh_all,
            #[cfg(windows)]
            crate::quota_host::quota_set_auto_refresh,
            #[cfg(windows)]
            crate::tray_card::tray_rows,
            #[cfg(windows)]
            crate::tray_card::tray_snapshot,
            #[cfg(windows)]
            crate::tray_card::tray_size,
            #[cfg(windows)]
            crate::tray_card::tray_open,
            #[cfg(windows)]
            crate::tray_card::tray_refresh,
            #[cfg(windows)]
            crate::tray_card::tray_set_dock_pins,
            #[cfg(windows)]
            crate::tray_card::tray_set_lightweight,
            #[cfg(windows)]
            crate::tray_card::tray_set_pinned,
            #[cfg(windows)]
            crate::tray_card::tray_set_drawer,
            #[cfg(windows)]
            crate::tray_card::tray_widgets_save,
            #[cfg(windows)]
            crate::tray_card::tray_quit,
            #[cfg(windows)]
            crate::tray_card::tray_dismiss,
            desktop_take_open_command,
            usage_get,
            usage_refresh,
            usage_performance_state,
            usage_statistics_diagnostics,
            usage_set_refresh_interval,
            usage_sessions,
            usage_session_summary,
            usage_sources,
            #[cfg(windows)]
            config_host::usage_config_state,
            #[cfg(windows)]
            config_host::usage_config_choose,
            #[cfg(windows)]
            config_host::usage_config_check,
            #[cfg(windows)]
            config_host::usage_config_forget,
            #[cfg(windows)]
            config_host::usage_config_cancel,
            #[cfg(windows)]
            config_host::usage_config_manage,
            #[cfg(windows)]
            agent_inventory_host::usage_agents,
            #[cfg(windows)]
            agent_install_host::usage_installers,
            #[cfg(windows)]
            agent_install_host::usage_installer_action,
            #[cfg(windows)]
            agent_setup_host::usage_agent_setup,
            #[cfg(windows)]
            agent_setup_host::usage_agent_setup_action,
            #[cfg(windows)]
            agent_setup_host::quota_discover_antigravity,
            #[cfg(windows)]
            agent_setup_host::quota_antigravity_setup,
            #[cfg(windows)]
            agent_setup_host::quota_antigravity_setup_action,
            usage_agent_use,
            codex_maintenance_host::usage_codex_preview,
            codex_maintenance_host::usage_codex_apply,
            usage_custom_draft,
            usage_custom_choose,
            usage_custom_sample,
            usage_custom_preview,
            usage_custom_apply,
            usage_custom_change,
            usage_custom_import,
            usage_custom_export,
            usage_connections,
            usage_connections_v2,
            usage_set_enabled,
            usage_choose_source,
            usage_change_source,
            usage_reveal_source,
            usage_data_info,
            usage_open_data,
            usage_workbench,
            usage_attention,
            usage_request_logs,
            usage_pricing,
            usage_price_save,
            usage_subscription,
            usage_price_reset,
            usage_billing_save,
            price_sync::usage_price_sync,
            price_sync::usage_price_auto,
            usage_price_probe,
            usage_price_try,
            usage_price_plan,
            usage_reprice,
            usage_workbench_save,
            usage_export_statistics,
            usage_export_cost,
            usage_export_projects,
            usage_transcript_copy,
            usage_transcript_export,
            usage_copy_text,
            usage_copy_resume,
            usage_open_link,
            usage_open_folder,
            usage_open_with,
            usage_session_labels,
            usage_session_label,
            usage_transcript,
            usage_transcript_part,
            usage_transcript_find,
            usage_transcript_stamp,
            usage_transcript_facts,
            usage_search_transcripts,
            usage_transcript_file_history,
            probe_close,
            window_shell::desktop_state,
            window_shell::desktop_caption,
            window_shell::desktop_theme,
            window_shell::desktop_menu,
            desktop_toggle_mini,
            project_host::project_list,
            project_host::project_add,
            project_host::project_clone_github,
            project_host::project_remove,
            project_host::project_overview,
            project_host::project_read_doc,
            project_host::project_read_file,
            project_host::project_read_image,
            project_host::project_open_with_apps,
            project_host::project_open_with,
            project_host::project_git_state,
            project_host::project_git_commit,
            project_host::project_git_diff,
            project_host::project_git_fetch,
            project_host::project_worktree_create,
            project_host::project_worktree_create_with_task,
            project_host::project_worktree_remove,
            project_host::project_github_state,
            project_host::project_pr_detail,
            project_host::project_collaboration_state,
            project_host::project_timeline,
            project_host::project_board_snapshot,
            project_host::project_github_create_pr,
            project_host::project_storage_inspect,
            project_host::project_storage_clean,
            project_host::project_storage_finding_resolve,
            project_host::project_storage_rule_delete,
            project_host::project_open_folder,
            project_host::project_open_url,
            governance_host::governance_state,
            governance_host::governance_run,
            governance_host::governance_cancel,
            governance_host::governance_save_contract,
            governance_host::governance_clear_contract,
            governance_host::governance_save_policy,
            governance_host::governance_set_trust,
            governance_host::governance_init_review,
            governance_host::governance_sync_hooks,
            governance_host::governance_save_budget,
            governance_host::governance_reset_breaker,
            governance_host::governance_approve_violation,
            governance_host::governance_revoke_approval,
            governance_host::governance_revert_file,
            governance_host::governance_run_check,
            governance_host::governance_set_tool_ignored,
            governance_host::governance_trace_files,
            governance_host::governance_custom_rule_trust,
            governance_host::governance_custom_rule_delete,
            governance_host::governance_agent_report_resolve,
            agent_mesh_host::mesh_snapshot,
            agent_mesh_host::mesh_connect_mcp,
            agent_mesh_host::mesh_connect_hooks,
            agent_mesh_host::mesh_pick_mcp_config,
            agent_mesh_host::mesh_reset_mcp_config_override,
            agent_mesh_host::mesh_pick_custom_agent_file,
            agent_mesh_host::mesh_upsert_custom_agent,
            agent_mesh_host::mesh_remove_custom_agent,
            agent_mesh_host::mesh_open_review,
            agent_mesh_host::mesh_cancel_review,
            agent_mesh_host::mesh_delete_review,
            agent_mesh_host::mesh_cleanup_directive,
            agent_mesh_host::mesh_clean_orphan_cargo,
            agent_mesh_host::mesh_import_playbook,
            agent_mesh_host::mesh_open_playbooks_dir,
            agent_mesh_host::mesh_scorecard_evaluate,
            agent_mesh_host::mesh_launch_agent_terminal,
            agent_mesh_host::mesh_revision,
            agent_mesh_host::mesh_workspace_list,
            agent_mesh_host::mesh_workspace_upsert,
            agent_mesh_host::mesh_workspace_respond,
            agent_mesh_host::mesh_workspace_delete,
            agent_mesh_host::mesh_style_get,
            agent_mesh_host::mesh_style_set,
            agent_mesh_host::mesh_style_reset,
            agent_mesh_host::mesh_style_apply_proposal,
            agent_mesh_host::mesh_sync_skills,
            agent_mesh_host::mesh_install_cli_shim,
            agent_mesh_host::mesh_view_resolve,
            agent_mesh_host::mesh_view_confirm,
            agent_mesh_host::mesh_view_pin,
            agent_mesh_host::mesh_view_delete,
            agent_mesh_host::mesh_view_import_template,
            agent_mesh_host::mesh_context_health,
            agent_mesh_host::mesh_session_bloat,
            agent_mesh_host::mesh_handoff_build,
            agent_mesh_host::mesh_lesson_add,
            agent_mesh_host::mesh_lesson_delete,
            agent_mesh_host::mesh_visual_gate_get,
            agent_mesh_host::mesh_visual_gate_set,
            agent_mesh_host::mesh_compare_list,
            agent_mesh_host::mesh_compare_upsert,
            agent_mesh_host::mesh_compare_delete,
            agent_mesh_host::mesh_compare_bridge_prepare,
            agent_mesh_host::mesh_visual_annotate,
            agent_mesh_host::mesh_finding_promote_lesson,
            agent_mesh_host::mesh_perf_list,
            agent_mesh_host::mesh_perf_record,
            agent_mesh_host::mesh_perf_probe_http,
            agent_mesh_host::mesh_perf_delete,
            agent_mesh_host::mesh_perf_dispatch_finding,
            agent_mesh_host::mesh_signals_list,
            agent_mesh_host::mesh_signals_ack,
            agent_mesh_host::mesh_report_ui_fault,
        ]))
        .on_window_event(|window, event| {
            if window.label() == MAIN {
                if matches!(event, WindowEvent::Focused(true)) {
                    #[cfg(windows)]
                    crate::tray_card::dismiss_if_unpinned(window.app_handle());
                }
                if matches!(event, WindowEvent::Focused(_) | WindowEvent::Resized(_)) {
                    window_shell::publish_state(window);
                }
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    #[cfg(windows)]
                    if !window.state::<crate::desktop_shell::DesktopShell>().close_to_tray() {
                        schedule_quit(window.app_handle());
                        return;
                    }
                    let app_handle = window.app_handle().clone();
                    #[cfg(windows)]
                    let open_mini = app_handle
                        .state::<crate::desktop_shell::DesktopShell>()
                        .lightweight_mode()
                        && !app_handle.state::<Reader>().probe;
                    #[cfg(not(windows))]
                    let open_mini = false;
                    if window.destroy().is_err() {
                        eprintln!("READER_WINDOW_FAILED");
                    } else {
                        release_store(&app_handle, open_mini);
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .map_err(|_| "READER_START_FAILED")?;
    let exit = app.run_return(|_app, event| {
        if let tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    if exit != 0 {
        return Err("READER_EXIT_FAILED".to_owned());
    }
    if let Some(directory) = ephemeral_profile {
        directory.close().map_err(|_| "READER_STORAGE_CLEANUP_FAILED".to_owned())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use usage_engine::sources::AgentResult;

    #[test]
    fn ledger_writer_lease_releases_on_exit() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let ledger = root.path().join("usage");
        let lease = lock_ledger_directory(&ledger)?;
        assert!(lock_ledger_directory(&ledger).is_err());
        drop(lease);

        let reopened = lock_ledger_directory(&ledger)?;
        drop(reopened);
        Ok(())
    }

    fn test_reader(root: &Path) -> Reader {
        Reader {
            store: Mutex::new(None),
            statistics: Mutex::default(),
            collection_wake: tokio::sync::Notify::new(),
            collection_done: std::sync::Arc::new(tokio::sync::Notify::new()),
            collecting: AtomicBool::new(false),
            collection_seq: std::sync::atomic::AtomicU64::new(0),
            collection: Mutex::new(()),
            opening: Mutex::new(()),
            pending_command: Mutex::new(None),
            active: AtomicBool::new(true),
            shutdown_pending: AtomicBool::new(false),
            labels: Mutex::new(SessionLabels::open(root)),
            custom: Mutex::new(CustomSources::default()),
            codex_maintenance: Mutex::new(None),
            #[cfg(windows)]
            config: config_host::ConfigHost::default(),
            #[cfg(windows)]
            inventory: agent_inventory_host::InventoryHost::default(),
            #[cfg(windows)]
            installers: agent_install_host::InstallHost::open(root.join("agent-tools")),
            #[cfg(windows)]
            agent_setup: agent_setup_host::SetupHost::default(),
            projects: project_host::ProjectHost::default(),
                governance: helm_governance::GovernanceScheduler::default(),
            custom_protected: Vec::new(),
            roots: json!({}),
            price_sync: price_sync::PriceSync::default(),
            usage_dir: root.to_path_buf(),
            profile_dir: root.join("profile"),
            _ledger_lock: None,
            source_home: None,
            collection_status: Mutex::default(),
            scan_cache: Mutex::new(None),
            last_walk: Mutex::new(None),
            source_watcher: Mutex::new(None),
            watcher_wake: std::sync::Arc::new(tokio::sync::Notify::new()),
            snapshot_version: Mutex::default(),
            discovered_sources: Mutex::new(Value::Null),
            probe: false,
            fixture_legacy_source: None,
            cold_tray_probe: false,
            collect_in_tray: false,
            start_in_tray: false,
            probe_reads: Default::default(),
            tasks: TranscriptTasks::new(Duration::from_secs(30)),
            mini_cache: crate::mini_cache::MiniCache::default(),
        }
    }

    fn claude_record(salt: &str) -> Value {
        usage_engine::normalize::normalize(
            "claude",
            &json!({"input_tokens": 10, "output_tokens": 5}),
            &json!({"time": "2026-01-01T00:00:00Z", "model": "claude-sonnet-4", "id": "u1", "session": "s1"}),
            salt,
            "inclusive",
        )
        .expect("synthetic record normalizes")
    }

    fn busy_scan(salt: &str) -> Scan {
        let mut scan = Scan::new();
        scan.insert("codex".into(), AgentResult { detected: true, errors: vec!["SOURCE_BUSY".into()], ..Default::default() });
        scan.insert("claude".into(), AgentResult { detected: true, records: vec![claude_record(salt)], ..Default::default() });
        scan
    }

    #[test]
    fn partial_source_failure_is_observable_and_backs_off() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();
        reader.commit_scan(&mut store, "stamp-1".into(), Some(&busy_scan(&salt)))?;
        let state = reader.usage_state(&mut store)?;
        assert_eq!(state["error"], json!("部分来源读取失败，保留历史数据"), "a built-in read failure must surface");
        assert_eq!(state["diagnostic"], Value::Null);
        assert!(state["checkedAt"].as_str().is_some(), "the attempt time stays visible");
        // The healthy source still lands; the busy one keeps its history.
        assert_eq!(store.record_count(), 1);
        assert_eq!(store.state["statuses"]["claude"]["lastSuccess"].as_str().is_some(), true);
        assert_eq!(store.state["statuses"]["codex"]["lastSuccess"], Value::Null);
        assert!(store.state["statuses"]["codex"]["lastAttempt"].as_str().is_some());
        assert_eq!(reader.collection_delay(15_000), 30_000, "first failure backs off to at least 30s");
        assert_eq!(reader.collection_delay(300_000), 300_000, "backoff never shortens a 5m user interval");

        reader.commit_scan(&mut store, "stamp-1b".into(), Some(&busy_scan(&salt)))?;
        assert_eq!(reader.collection_delay(15_000), 60_000, "second consecutive failure backs off to 60s");

        reader.commit_scan(&mut store, "stamp-1c".into(), Some(&busy_scan(&salt)))?;
        assert_eq!(reader.collection_delay(15_000), 120_000, "third consecutive failure backs off to 120s");

        reader.commit_scan(&mut store, "stamp-1d".into(), Some(&busy_scan(&salt)))?;
        assert_eq!(reader.collection_delay(15_000), 120_000, "backoff caps at 120s");

        // A clean scan clears the notice and the backoff.
        let mut clean = Scan::new();
        clean.insert("claude".into(), AgentResult { detected: true, records: vec![claude_record(&salt)], ..Default::default() });
        reader.commit_scan(&mut store, "stamp-2".into(), Some(&clean))?;
        let state = reader.usage_state(&mut store)?;
        assert_eq!(state["error"], Value::Null);
        assert_eq!(reader.collection_delay(15_000), 15_000);
        Ok(())
    }

    #[test]
    fn data_notices_do_not_fail_the_collection() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let mut scan = Scan::new();
        scan.insert("cursor".into(), AgentResult { detected: true, errors: vec!["USAGE_UNREPORTED".into()], ..Default::default() });
        reader.commit_scan(&mut store, "stamp-1".into(), Some(&scan))?;
        let state = reader.usage_state(&mut store)?;
        assert_eq!(state["error"], Value::Null, "a data notice is not a read failure");
        assert_eq!(reader.collection_delay(15_000), 15_000);
        Ok(())
    }

    #[test]
    fn unchanged_scan_keeps_the_partial_failure_notice() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();
        reader.commit_scan(&mut store, "stamp-1".into(), Some(&busy_scan(&salt)))?;
        // An unchanged tick must not dress the failure up as a full success.
        reader.commit_scan(&mut store, "stamp-1".into(), None)?;
        let state = reader.usage_state(&mut store)?;
        assert_eq!(state["error"], json!("部分来源读取失败，保留历史数据"));
        Ok(())
    }

    #[test]
    fn usage_state_can_read_while_collection_lock_is_held() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let _collecting_guard = reader.collection.lock().map_err(|_| "collection lock")?;
        let state = reader.usage_state(&mut store)?;
        assert_eq!(state["collecting"], json!(true), "usage_state must not deadlock on collection lock");
        Ok(())
    }

    #[test]
    fn tray_scheduled_collection_updates_ledger_without_retaining_store_in_memory() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let codex_dir = root.path().join("codex-source");
        fs::create_dir_all(&codex_dir)?;
        let session_file = codex_dir.join("rollout-2026-11-20T10-00-00-s1.jsonl");
        fs::write(
            &session_file,
            r#"{"timestamp":"2026-11-20T10:00:00Z","type":"session_meta","payload":{"id":"s1","cwd":"C:/synthetic/project"}}
{"timestamp":"2026-11-20T10:00:02Z","type":"turn_context","payload":{"model":"gpt-4.1"}}
{"timestamp":"2026-11-20T10:00:05Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":10,"total_tokens":130},"last_token_usage":{"input_tokens":100,"cached_input_tokens":20,"output_tokens":30,"reasoning_output_tokens":10,"total_tokens":130}}}}
"#,
        )?;

        let usage_dir = root.path().join("usage");
        let roots = json!({
            "codex": [codex_dir.to_str().ok_or("codex_dir")?]
        });
        {
            let mut store = Store::new(usage_dir.to_str().ok_or("usage_dir")?, &roots)?;
            store.set_refresh_interval_ms(&json!(5_000))?;
        }

        let mut reader = test_reader(&usage_dir);
        reader.roots = roots;
        reader.active.store(false, Ordering::Release);
        reader.collect_in_tray = true;

        assert_eq!(reader.scheduled_interval()?, Some(5_000));
        assert!(reader.collect_scheduled(5_000)?, "tray collection tick should run");
        assert!(
            reader.store.lock().map_err(|_| "store lock")?.is_none(),
            "tray collection must not keep Store resident in Reader"
        );

        assert!(usage_dir.join("statistics.db").exists(), "SQLite ledger should be persisted");
        let reopened = Store::new(usage_dir.to_str().ok_or("usage_dir")?, &reader.roots)?;
        assert_eq!(reopened.record_count(), 1);

        // Second unchanged tick in tray skips reopening Store because tray_input and stamp are cached.
        assert!(reader.collect_scheduled(5_000)?);
        assert!(reader.store.lock().map_err(|_| "store lock")?.is_none());
        Ok(())
    }

    #[test]
    fn snapshot_revision_advances_monotonically_on_non_ledger_projection_changes_and_supports_known_revision() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();

        let mut scan = Scan::new();
        let rec = usage_engine::normalize::normalize(
            "codex",
            &json!({"input_tokens": 1_000, "output_tokens": 500, "total_tokens": 1_500}),
            &json!({"time": "2026-11-20T08:00:00Z", "model": "gpt-4.1", "id": "r1", "session": "s1"}),
            &salt,
            "inclusive",
        )
        .ok_or("normalize record")?;
        scan.insert("codex".into(), AgentResult { detected: true, records: vec![rec], ..Default::default() });
        reader.commit_scan(&mut store, "s-1".into(), Some(&scan))?;

        let s1 = reader.usage_state_for(&mut store, None)?;
        let rev1 = s1["snapshotRevision"].as_u64().ok_or("rev1")?;
        let seq1 = s1["snapshot"]["sequence"].as_i64().ok_or("seq1")?;
        assert!(rev1 >= 1);
        assert_eq!(seq1, 1);

        // Unchanged read with known_revision == rev1 returns same revision and snapshot: null (A14).
        let cached = reader.usage_state_for(&mut store, Some(rev1))?;
        assert_eq!(cached["snapshotRevision"], json!(rev1));
        assert_eq!(cached["snapshot"], Value::Null);

        // Save manual price override -> ledger sequence stays 1, but snapshotRevision MUST increment (A01).
        store.set_price(
            &json!({
                "provider": "openai",
                "model": "gpt-4.1",
                "inputUncached": 10.0,
                "output": 40.0,
                "cacheRead": null,
                "cacheWrite": null
            }),
            false,
        )?;
        let s2 = reader.usage_state_for(&mut store, Some(rev1))?;
        let rev2 = s2["snapshotRevision"].as_u64().ok_or("rev2")?;
        assert!(rev2 > rev1, "set_price must increment snapshotRevision even though sequence is unchanged");
        assert_eq!(s2["snapshot"]["sequence"], json!(seq1));
        assert!(s2["snapshot"].is_object(), "changed revision must return full snapshot");

        // Reset manual price override -> snapshotRevision increments again.
        store.set_price(
            &json!({
                "provider": "openai",
                "model": "gpt-4.1"
            }),
            true,
        )?;
        let s3 = reader.usage_state_for(&mut store, Some(rev2))?;
        let rev3 = s3["snapshotRevision"].as_u64().ok_or("rev3")?;
        assert!(rev3 > rev2, "reset_price must increment snapshotRevision");

        // Save billing rule (partialLowerBound) -> snapshotRevision increments again.
        let mut billing = store.billing.clone();
        billing["partialLowerBound"] = json!(true);
        store.set_billing(&billing)?;
        let s4 = reader.usage_state_for(&mut store, Some(rev3))?;
        let rev4 = s4["snapshotRevision"].as_u64().ok_or("rev4")?;
        assert!(rev4 > rev3, "set_billing must increment snapshotRevision");

        // Drop and reopen Store (simulating tray release and window reopen) -> same revision if unchanged, monotonic on next change.
        drop(store);
        let mut reopened = Store::new(reader.directory_name()?, &json!({}))?;
        let s5 = reader.usage_state_for(&mut reopened, Some(rev4))?;
        assert_eq!(s5["snapshotRevision"], json!(rev4));
        assert_eq!(s5["snapshot"], Value::Null);

        Ok(())
    }

    #[test]
    fn packed_and_delta_snapshot_transport_matches_full_snapshot_across_revisions() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();

        let mut scan1 = Scan::new();
        let rec1 = usage_engine::normalize::normalize(
            "codex",
            &json!({"input_tokens": 1_000, "output_tokens": 500, "total_tokens": 1_500}),
            &json!({"time": "2026-11-20T08:00:00Z", "model": "gpt-4.1", "id": "p1", "session": "s1"}),
            &salt,
            "inclusive",
        )
        .ok_or("normalize rec1")?;
        scan1.insert("codex".into(), AgentResult { detected: true, records: vec![rec1], ..Default::default() });
        reader.commit_scan(&mut store, "s-pack-1".into(), Some(&scan1))?;

        // Initial load: columnar LocalUsageColumnsV1
        let p1 = reader.usage_state_packed_for(&mut store, None)?;
        let rev1 = p1["snapshotRevision"].as_u64().ok_or("rev1")?;
        assert_eq!(p1["snapshotPacked"]["codec"], json!("LocalUsageColumnsV1"));
        let decoded1 = usage_engine::snapshot_codec::unpack(&p1["snapshotPacked"], None, None)?;
        let full1 = reader.usage_state_for(&mut store, None)?["snapshot"].clone();
        assert_eq!(decoded1["daily"], full1["daily"]);
        assert_eq!(decoded1["hourly"], full1["hourly"]);

        // Unchanged read: null payload
        let same = reader.usage_state_packed_for(&mut store, Some(rev1))?;
        assert_eq!(same["snapshotRevision"], json!(rev1));
        assert_eq!(same["snapshotPacked"], Value::Null);

        // Incremental scan on next day -> LocalUsageDeltaV1 with baseRevision == rev1
        let mut scan2 = Scan::new();
        let rec2 = usage_engine::normalize::normalize(
            "codex",
            &json!({"input_tokens": 2_000, "output_tokens": 800, "total_tokens": 2_800}),
            &json!({"time": "2026-11-21T09:00:00Z", "model": "gpt-4.1", "id": "p2", "session": "s2"}),
            &salt,
            "inclusive",
        )
        .ok_or("normalize rec2")?;
        scan2.insert("codex".into(), AgentResult { detected: true, records: vec![rec2], ..Default::default() });
        reader.commit_scan(&mut store, "s-pack-2".into(), Some(&scan2))?;

        let p2 = reader.usage_state_packed_for(&mut store, Some(rev1))?;
        let rev2 = p2["snapshotRevision"].as_u64().ok_or("rev2")?;
        assert!(rev2 > rev1);
        assert_eq!(p2["snapshotPacked"]["codec"], json!("LocalUsageDeltaV1"));
        assert_eq!(p2["snapshotPacked"]["baseRevision"], json!(rev1));
        let decoded2 = usage_engine::snapshot_codec::unpack(&p2["snapshotPacked"], Some(&decoded1), Some(rev1 as i64))?;
        let full2 = reader.usage_state_for(&mut store, None)?["snapshot"].clone();
        assert_eq!(decoded2["daily"], full2["daily"]);
        assert_eq!(decoded2["hourly"], full2["hourly"]);
        assert_eq!(decoded2["coverageStart"], full2["coverageStart"]);
        Ok(())
    }

    #[test]
    fn connections_projection_shares_enriched_quota_checked_at_and_cached_discovery() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();

        let mut scan = Scan::new();
        scan.insert("codex".into(), AgentResult { detected: true, records: vec![claude_record(&salt)], ..Default::default() });
        reader.commit_scan(&mut store, "stamp-initial".into(), Some(&scan))?;
        let initial_updated_at = store.state["updatedAt"].as_str().ok_or("updatedAt")?.to_owned();

        // Simulate an unchanged scan tick at a later timestamp so collection_status.checked_at advances past store.state["updatedAt"].
        let later_checked_at = "2026-11-20T12:34:56.789Z";
        reader.collection_status.lock().map_err(|_| "lock")?.checked_at = Some(later_checked_at.to_owned());
        assert_ne!(initial_updated_at, later_checked_at);

        // Cache discovered sources (claude not installed, codex installed).
        *reader.discovered_sources.lock().map_err(|_| "lock")? = json!([
            {"agent": "codex", "installed": true},
            {"agent": "claude", "installed": false}
        ]);

        // Enriched quota state from QuotaHost::quota_state(true) has executableAvailable: true.
        let enriched_quota = json!({
            "accounts": [],
            "providerAccounts": [],
            "providerCapabilities": [],
            "executableAvailable": true,
            "recovered": false
        });

        let projected = reader.project_connections_for(
            &store,
            &enriched_quota,
            quota_engine::connection_state::project_connections,
        )?;
        let rows = projected["rows"].as_array().ok_or("rows")?;
        let codex_row = rows.iter().find(|r| r["agent"] == "codex").ok_or("codex row")?;
        assert_eq!(codex_row["quota"]["cliAvailable"], json!(true), "Codex CLI availability must match enriched QuotaHost state");
        assert_eq!(codex_row["usage"]["checkedAt"], json!(later_checked_at), "checkedAt must match collection_status.checked_at");

        let claude_row = rows.iter().find(|r| r["agent"] == "claude").ok_or("claude row")?;
        assert_eq!(claude_row["usage"]["state"], json!("not-detected"), "cached discovered_sources must inform not-detected usage state");
        Ok(())
    }

    #[test]
    fn webview_profile_persists_only_outside_probes() {
        assert!(should_persist_webview(false, false));
        assert!(!should_persist_webview(true, false));
        assert!(!should_persist_webview(false, true));
        assert!(!should_persist_webview(true, true));
        assert_eq!(
            persistent_webview_dir(Path::new("C:/AppData/dev.quotadock.reader")),
            Path::new("C:/AppData/dev.quotadock.reader/webview")
        );
    }

    #[test]
    fn populate_mini_cache_from_real_store_projects_today_and_recent_sessions(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let reader = test_reader(root.path());
        let mut store = Store::new(reader.directory_name()?, &json!({}))?;
        let salt = store.state["salt"].as_str().ok_or("salt")?.to_owned();
        let now_iso = usage_engine::time::iso_from_ms(usage_engine::time::now_ms());
        let record = usage_engine::normalize::normalize(
            "codex",
            &json!({"input_tokens": 1200, "output_tokens": 300, "cached_input_tokens": 600}),
            &json!({"time": now_iso, "model": "gpt-5.4-codex", "id": "mini-r1", "session": "mini-s1", "cwd": "C:/Users/demo/helm"}),
            &salt,
            "inclusive",
        )
        .expect("synthetic codex record normalizes");
        let mut scan = Scan::new();
        scan.insert("codex".into(), AgentResult { detected: true, records: vec![record], ..Default::default() });
        reader.commit_scan(&mut store, "stamp-mini".into(), Some(&scan))?;
        reader.populate_mini_cache_from_store(&mut store);

        let cached = reader.mini_cache.get().expect("mini cache populated");
        assert!(cached["todaySessions"].as_u64().unwrap_or(0) >= 1, "local-calendar todaySessions must be >= 1");
        assert!(cached["allTime"]["sessions"].as_u64().unwrap_or(0) >= 1);
        let recent = cached["recentSessions"].as_array().expect("recentSessions array");
        assert_eq!(recent.len(), 1);
        assert!(!recent[0]["end"].as_str().unwrap_or("").is_empty(), "recent session must carry real end timestamp");
        let days = recent[0]["days"].as_array().expect("recent session must carry projected days");
        assert!(!days.is_empty(), "recent session must carry projected days");
        let day0 = days[0].as_object().expect("day object");
        for field in [
            "inputUncached",
            "output",
            "cacheRead",
            "cacheWrite",
            "pricedTokens",
            "estimatedCostUsd",
            "estimatedCostUpperUsd",
        ] {
            assert!(day0.contains_key(field), "recent session day must include key {field}");
        }
        assert_eq!(day0["inputUncached"], json!(600.0));
        assert_eq!(day0["output"], json!(300.0));
        assert_eq!(day0["cacheRead"], json!(600.0));
        assert_eq!(day0["cacheWrite"], Value::Null);
        Ok(())
    }
}
