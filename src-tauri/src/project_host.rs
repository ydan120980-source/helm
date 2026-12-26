use super::{main_window_app, Reader};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use project_workspace::{
    self, attribute_commits, collect_worktree_commits_for_attribution, derive_worktree_seat,
    group_project_candidates, project_id_for_key, project_source_label, read_saved_roots,
    summarize_pr_cost, summarize_worktree_costs, worktree_id_for_path, CleanArtifactItemResult,
    CleanItemStatus, CommitAttributionRecord, CreatePrRequest, DerivedWorktreeSeat,
    GitInspectOptions, GitState, GithubInspectOptions, GovernanceRunRecord, NewWorkspaceEvent,
    PrCheckRecord, PrCostSummary, PrFactRecord, PrReviewThreadRecord, SessionAttributionInput,
    SharedCacheInfo, StorageProjectInput, StorageWorktreeInput, WorktreeCreateRequest,
    WorktreeDerivationInput, WorkspaceStateDb, WORKSPACE_STATE_DB_FILE,
};
use usage_engine::{
    store_io::atomic,
    time::{iso_from_ms, now_ms},
};

#[derive(Clone)]
struct RegisteredProject {
    id: String,
    root: PathBuf,
    main_worktree_path: PathBuf,
    worktrees_by_id: HashMap<String, PathBuf>,
    member_dirs: Vec<PathBuf>,
}

#[derive(Clone, Default)]
struct WorktreeGitSummary {
    dirty_count: usize,
    conflict_count: usize,
    ahead: usize,
    behind: usize,
}

#[derive(Clone)]
struct CachedGitSummary {
    state_stamp: u64,
    cached_at: Instant,
    main_worktree_path: PathBuf,
    worktrees_by_id: HashMap<String, PathBuf>,
    worktree_paths: Vec<String>,
    worktree_count: usize,
    dirty_count: usize,
    conflict_count: usize,
    branch: Option<String>,
    ahead: usize,
    behind: usize,
    remote_repo: Option<String>,
    per_worktree: HashMap<String, WorktreeGitSummary>,
}

impl CachedGitSummary {
    fn from_git_state(g: &GitState, fallback_root: &Path, state_stamp: u64) -> Self {
        let mut worktrees_by_id = HashMap::new();
        let mut worktree_paths = Vec::new();
        let mut dirty_count = 0usize;
        let mut per_worktree: HashMap<String, WorktreeGitSummary> = HashMap::new();
        let main_worktree_path = g
            .worktrees
            .first()
            .map(|w| PathBuf::from(&w.path))
            .unwrap_or_else(|| fallback_root.to_path_buf());
        for wt in &g.worktrees {
            worktrees_by_id.insert(wt.id.clone(), PathBuf::from(&wt.path));
            worktree_paths.push(wt.path.clone());
            let wt_dirty = wt.dirty_files.len();
            dirty_count += wt_dirty;
            let wt_conflicts = g
                .conflicts
                .iter()
                .filter(|c| c.worktree_ids.iter().any(|id| id == &wt.id))
                .count();
            per_worktree.insert(
                wt.id.clone(),
                WorktreeGitSummary {
                    dirty_count: wt_dirty,
                    conflict_count: wt_conflicts,
                    ahead: wt.ahead,
                    behind: wt.behind,
                },
            );
        }
        let active_wt = g
            .active_worktree_id
            .as_deref()
            .and_then(|aid| g.worktrees.iter().find(|w| w.id == aid))
            .or_else(|| g.worktrees.first());
        let (branch, ahead, behind) = if let Some(awt) = active_wt {
            (awt.branch.clone(), awt.ahead, awt.behind)
        } else {
            (None, 0, 0)
        };
        Self {
            state_stamp,
            cached_at: Instant::now(),
            main_worktree_path,
            worktrees_by_id,
            worktree_paths,
            worktree_count: g.worktrees.len(),
            dirty_count,
            conflict_count: g.conflicts.len(),
            branch,
            ahead,
            behind,
            remote_repo: g.remote_repo.clone(),
            per_worktree,
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct GitStateCacheKey {
    project_id: String,
    worktree_id: Option<String>,
    branch: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
}

#[derive(Default)]
pub(super) struct ProjectHost {
    registry: Mutex<HashMap<String, RegisteredProject>>,
    git_cache: Mutex<HashMap<String, CachedGitSummary>>,
    overview_cache: Mutex<HashMap<String, (u64, Instant, Value)>>,
    git_state_cache: Mutex<HashMap<GitStateCacheKey, (u64, Instant, Value)>>,
    parsed_git_cache: Mutex<HashMap<String, (u64, Instant, std::sync::Arc<project_workspace::GitState>)>>,
    shared_caches: Mutex<Option<(Instant, Vec<SharedCacheInfo>)>>,
    workspace_db: Mutex<Option<WorkspaceStateDb>>,
}

impl ProjectHost {
    /// Release heavy serialized Git/overview payloads when parking or trimming process memory.
    pub(super) fn trim_caches(&self) {
        if let Ok(mut guard) = self.overview_cache.lock() {
            guard.clear();
            guard.shrink_to_fit();
        }
        if let Ok(mut guard) = self.git_state_cache.lock() {
            guard.clear();
            guard.shrink_to_fit();
        }
        if let Ok(mut guard) = self.parsed_git_cache.lock() {
            guard.clear();
            guard.shrink_to_fit();
        }
        if let Ok(mut guard) = self.shared_caches.lock() {
            *guard = None;
        }
    }
}

fn dir_mtime_ms(path: &Path) -> u64 {
    fs::symlink_metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn project_fast_stamp(root: &Path, project_id: &str) -> u64 {
    let root_ms = dir_mtime_ms(root);
    let mut git_stamp = 0u64;
    let mut refs_ms = 0u64;
    if let Some(cd) = project_workspace::git_common_dir(root) {
        if let Some(fast) = project_workspace::fast_git_summary(&cd, root, project_id) {
            git_stamp = fast.state_stamp;
        }
        let cd_path = Path::new(&cd);
        refs_ms = dir_mtime_ms(&cd_path.join("refs").join("heads"));
    }
    git_stamp
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ refs_ms.rotate_left(17)
        ^ root_ms.rotate_left(33)
}

fn invalidate_project_caches(reader: &Reader, project_id: &str) {
    if let Ok(mut guard) = reader.projects.overview_cache.lock() {
        guard.remove(project_id);
    }
    if let Ok(mut guard) = reader.projects.git_state_cache.lock() {
        guard.retain(|k, _| k.project_id != project_id);
    }
    if let Ok(mut guard) = reader.projects.parsed_git_cache.lock() {
        guard.remove(project_id);
    }
    if let Ok(mut guard) = reader.projects.git_cache.lock() {
        guard.remove(project_id);
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileDiffOptions {
    pub worktree_id: Option<String>,
    #[serde(default)]
    pub staged: bool,
    pub commit: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CleanArtifactItemRequest {
    pub project_id: String,
    pub worktree_id: String,
    pub rel_path: String,
}

fn save_manual_roots(file: &Path, list: &[PathBuf]) -> Result<(), String> {
    let values: Vec<String> = list
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    atomic(file, &json!({ "projects": values }), false).map_err(|_| "PROJECT_PATH_REJECTED".to_owned())
}

fn discover_projects(reader: &Reader) -> Result<Vec<Value>, String> {
    let manual_file = reader.usage_dir.join("workspace-projects.json");
    let inventory_file = reader.usage_dir.join("agent-projects.json");
    let manual = read_saved_roots(&manual_file);
    let inventory_roots = read_saved_roots(&inventory_file);

    let session_entries: Vec<(String, String)> = reader
        .with_store(|store| store.db().query_project_session_cwds())
        .unwrap_or_default();

    let sorted_groups = group_project_candidates(manual, inventory_roots, session_entries);

    let cached_snapshot: HashMap<String, CachedGitSummary> = reader
        .projects
        .git_cache
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    let mut next_registry = HashMap::new();
    let mut next_cache_updates: Vec<(String, CachedGitSummary)> = Vec::new();
    let mut rows = Vec::new();
    let mut sort_keys: Vec<(usize, usize, bool, String, String, Value)> = Vec::new();
    // Only run synchronous git subprocess inspection during list discovery for tiny
    // synthetic/single-repo workspaces (<= 3 groups). On real multi-project machines,
    // pure-filesystem fast_git_summary returns the full list in <50ms, and opening a
    // project immediately populates full Git/conflict state via projects_inspect_git.
    let eager_git_list = sorted_groups.len() <= 3;

    for group in sorted_groups {
        let mut root = group.dirs[0].dir.clone();
        let id = project_id_for_key(&group.key);
        let fast = group
            .common_dir
            .as_deref()
            .and_then(|cd| project_workspace::fast_git_summary(cd, &root, &id));
        if let Some(ref f) = fast {
            if f.root.is_dir() {
                root = f.root.clone();
            }
        }

        let state_stamp = fast.as_ref().map_or(0, |f| f.state_stamp);
        let fresh_cached = cached_snapshot.get(&id).filter(|c| {
            c.state_stamp == state_stamp && c.cached_at.elapsed() < Duration::from_secs(30)
        });

        let should_full_inspect = eager_git_list
            && group.common_dir.is_some()
            && fresh_cached.is_none();

        let summary: Option<CachedGitSummary> = if let Some(c) = fresh_cached {
            Some(c.clone())
        } else if should_full_inspect {
            let first = project_workspace::inspect_project_git(
                &root,
                &id,
                &GitInspectOptions {
                    limit: Some(1),
                    ..Default::default()
                },
            );
            let final_git = if first.is_git && !first.worktrees.is_empty() {
                let main_p = PathBuf::from(&first.worktrees[0].path);
                if main_p.is_dir() {
                    let changed = project_workspace::normalize_path(&main_p)
                        != project_workspace::normalize_path(&root);
                    root = main_p;
                    if changed {
                        project_workspace::inspect_project_git(
                            &root,
                            &id,
                            &GitInspectOptions {
                                limit: Some(1),
                                ..Default::default()
                            },
                        )
                    } else {
                        first
                    }
                } else {
                    first
                }
            } else {
                first
            };
            if final_git.is_git {
                let built = CachedGitSummary::from_git_state(&final_git, &root, state_stamp);
                next_cache_updates.push((id.clone(), built.clone()));
                Some(built)
            } else {
                None
            }
        } else {
            None
        };

        let mut worktrees_by_id = HashMap::new();
        let mut worktree_paths: Vec<String> = Vec::new();
        let mut dirty_count = 0usize;
        let mut conflict_count = 0usize;
        let mut wt_count = 0usize;
        let mut branch: Option<String> = None;
        let mut ahead = 0usize;
        let mut behind = 0usize;
        let mut remote_repo: Option<String> = None;
        let mut is_git = false;
        let mut main_worktree_path = root.clone();

        if let Some(s) = summary {
            is_git = true;
            wt_count = s.worktree_count;
            dirty_count = s.dirty_count;
            conflict_count = s.conflict_count;
            branch = s.branch;
            ahead = s.ahead;
            behind = s.behind;
            remote_repo = s.remote_repo;
            main_worktree_path = s.main_worktree_path;
            worktrees_by_id = s.worktrees_by_id;
            worktree_paths = s.worktree_paths;
        } else if let Some(f) = fast {
            is_git = true;
            wt_count = f.worktree_count;
            branch = f.branch;
            remote_repo = f.remote_repo;
            main_worktree_path = f.root;
            worktrees_by_id = f.worktrees_by_id;
            worktree_paths = f.worktree_paths;
        }

        for d in &group.dirs {
            let norm = project_workspace::normalize_path(&d.dir);
            if !worktree_paths
                .iter()
                .any(|p| project_workspace::normalize_raw_path(p) == norm)
            {
                worktree_paths.push(d.dir.to_string_lossy().to_string());
            }
        }

        let member_dirs: Vec<PathBuf> = group.dirs.into_iter().map(|d| d.dir).collect();
        next_registry.insert(
            id.clone(),
            RegisteredProject {
                id: id.clone(),
                root: root.clone(),
                main_worktree_path,
                worktrees_by_id,
                member_dirs,
            },
        );

        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_owned();
        let source = project_source_label(group.manual, group.session);
        let row = json!({
            "id": id,
            "name": name,
            "root": root.to_string_lossy(),
            "commonDir": group.common_dir,
            "source": source,
            "isGit": is_git,
            "branch": branch,
            "worktreeCount": wt_count,
            "dirtyCount": dirty_count,
            "conflictCount": conflict_count,
            "ahead": ahead,
            "behind": behind,
            "remoteRepo": remote_repo,
            "worktreePaths": worktree_paths,
            "aliasPaths": group.alias_paths,
            "latestSessionAt": group.latest_session_at,
        });
        sort_keys.push((
            conflict_count,
            wt_count,
            group.manual,
            group.latest_session_at.unwrap_or_default(),
            name,
            row,
        ));
    }

    sort_keys.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| a.4.cmp(&b.4))
    });
    for item in sort_keys {
        rows.push(item.5);
    }

    if let Ok(mut cache_guard) = reader.projects.git_cache.lock() {
        for (id, built) in next_cache_updates {
            cache_guard.insert(id, built);
        }
    }
    if let Ok(mut guard) = reader.projects.registry.lock() {
        *guard = next_registry;
    }
    Ok(rows)
}

fn resolve_project(reader: &Reader, project_id: &str) -> Result<RegisteredProject, String> {
    if project_id.is_empty() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    let needs_scan = reader
        .projects
        .registry
        .lock()
        .map_or(true, |guard| !guard.contains_key(project_id));
    if needs_scan {
        let _ = discover_projects(reader);
    }
    let guard = reader
        .projects
        .registry
        .lock()
        .map_err(|_| "PROJECT_NOT_FOUND".to_owned())?;
    let entry = guard
        .get(project_id)
        .cloned()
        .ok_or_else(|| "PROJECT_NOT_FOUND".to_owned())?;
    if !entry.root.is_dir() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    Ok(entry)
}

fn resolve_worktree_path(
    entry: &RegisteredProject,
    worktree_id: Option<&str>,
) -> Result<PathBuf, String> {
    match worktree_id.filter(|s| !s.is_empty()) {
        None => Ok(entry.root.clone()),
        Some(wt_id) => entry
            .worktrees_by_id
            .get(wt_id)
            .cloned()
            .filter(|p| p.is_dir())
            .or_else(|| {
                (worktree_id_for_path(&entry.id, &entry.root) == wt_id && entry.root.is_dir())
                    .then(|| entry.root.clone())
            })
            .ok_or_else(|| "PROJECT_PATH_REJECTED".to_owned()),
    }
}

pub(super) fn resolve_project_worktree_dir(
    reader: &Reader,
    project_id: &str,
    worktree_id: Option<&str>,
) -> Result<(String, String, PathBuf), String> {
    let entry = resolve_project(reader, project_id)?;
    let path = resolve_worktree_path(&entry, worktree_id)?;
    let effective_wt = worktree_id
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| worktree_id_for_path(&entry.id, &path));
    Ok((entry.id, effective_wt, path))
}

pub(super) fn invalidate_overview_cache(reader: &Reader, project_id: &str) {
    invalidate_project_caches(reader, project_id);
}

fn ok_or_err<F>(f: F) -> Value
where
    F: FnOnce() -> Result<Value, String>,
{
    match f() {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.entry("ok").or_insert(json!(true));
            }
            v
        }
        Err(code) => json!({ "ok": false, "error": code }),
    }
}

async fn run_task<F>(window: &WebviewWindow, f: F) -> Value
where
    F: FnOnce(&Reader) -> Result<Value, String> + Send + 'static,
{
    let app = match main_window_app(window) {
        Ok(app) => app,
        Err(_) => return json!({ "ok": false, "error": "IPC_SENDER_REJECTED" }),
    };
    match tauri::async_runtime::spawn_blocking(move || ok_or_err(|| f(&app.state::<Reader>())))
        .await
    {
        Ok(value) => value,
        Err(_) => json!({ "ok": false, "error": "PROJECT_GIT_FAILED" }),
    }
}

#[tauri::command]
pub(super) async fn project_list(window: WebviewWindow) -> Value {
    run_task(&window, |reader| {
        let projects = discover_projects(reader)?;
        Ok(json!({ "ok": true, "projects": projects }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_add(window: WebviewWindow) -> Value {
    let app = match main_window_app(&window) {
        Ok(app) => app,
        Err(_) => return json!({ "ok": false, "error": "IPC_SENDER_REJECTED" }),
    };
    tauri::async_runtime::spawn_blocking(move || {
        ok_or_err(|| {
            if !window.is_visible().unwrap_or(false) {
                return Err("READER_WINDOW_CLOSED".to_owned());
            }
            let picked = window
                .dialog()
                .file()
                .set_parent(&window)
                .set_title("添加本地项目根目录")
                .blocking_pick_folder();
            let reader = app.state::<Reader>();
            let Some(chosen) = picked else {
                let projects = discover_projects(&reader)?;
                return Ok(json!({ "ok": true, "canceled": true, "projects": projects }));
            };
            let dir = chosen
                .into_path()
                .map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
            if !dir.is_dir() {
                return Err("PROJECT_PATH_REJECTED".to_owned());
            }
            let manual_file = reader.usage_dir.join("workspace-projects.json");
            let mut list = read_saved_roots(&manual_file);
            let norm = project_workspace::normalize_path(&dir);
            if !list
                .iter()
                .any(|p| project_workspace::normalize_path(p) == norm)
            {
                list.push(dir.clone());
                save_manual_roots(&manual_file, &list)?;
            }
            let key = project_workspace::git_common_dir(&dir)
                .map(|c| format!("git:{c}"))
                .unwrap_or_else(|| format!("dir:{norm}"));
            let project_id = project_id_for_key(&key);
            let projects = discover_projects(&reader)?;
            Ok(json!({ "ok": true, "projectId": project_id, "projects": projects }))
        })
    })
    .await
    .unwrap_or_else(|_| json!({ "ok": false, "error": "PROJECT_GIT_FAILED" }))
}

#[tauri::command]
pub(super) async fn project_clone_github(
    window: WebviewWindow,
    repository: String,
) -> Value {
    let app = match main_window_app(&window) {
        Ok(app) => app,
        Err(_) => return json!({ "ok": false, "error": "IPC_SENDER_REJECTED" }),
    };
    let clean_repo = repository.trim().to_owned();
    if !quota_engine::github_api::valid_repo_slug(&clean_repo) {
        return json!({ "ok": false, "error": "PROJECT_PATH_REJECTED" });
    }
    let repo_dir_name = clean_repo
        .split('/')
        .nth(1)
        .unwrap_or("repo")
        .to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        ok_or_err(|| {
            if !window.is_visible().unwrap_or(false) {
                return Err("READER_WINDOW_CLOSED".to_owned());
            }
            let picked = window
                .dialog()
                .file()
                .set_parent(&window)
                .set_title(&format!("选择导入 {clean_repo} 的目标父目录"))
                .blocking_pick_folder();
            let reader = app.state::<Reader>();
            let Some(chosen) = picked else {
                let projects = discover_projects(&reader)?;
                return Ok(json!({ "ok": true, "canceled": true, "projects": projects }));
            };
            let parent = chosen
                .into_path()
                .map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
            if !parent.is_dir() {
                return Err("PROJECT_PATH_REJECTED".to_owned());
            }
            let target = parent.join(&repo_dir_name);
            let mut already_cloned = false;
            if target.exists() {
                if target.join(".git").exists() {
                    already_cloned = true;
                } else {
                    let non_empty = fs::read_dir(&target)
                        .ok()
                        .and_then(|mut it| it.next())
                        .is_some();
                    if non_empty {
                        return Err("PROJECT_CLONE_TARGET_EXISTS".to_owned());
                    }
                }
            }
            if !already_cloned {
                let clone_url = format!("https://github.com/{clean_repo}.git");
                let target_str = target.to_string_lossy().to_string();
                let out = project_workspace::run_git_safe_bounded(
                    &["clone", "--progress", "--", &clone_url, &target_str],
                    Some(&parent),
                    120_000,
                    2 * 1024 * 1024,
                );
                if !out.ok {
                    let raw_msg = out
                        .stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Git 克隆失败，请检查网络或仓库访问权限。")
                        .trim();
                    let msg = redact_clone_error(raw_msg)
                        .chars()
                        .take(160)
                        .collect::<String>();
                    return Err(msg);
                }
            }
            let manual_file = reader.usage_dir.join("workspace-projects.json");
            let mut list = read_saved_roots(&manual_file);
            let norm = project_workspace::normalize_path(&target);
            if !list
                .iter()
                .any(|p| project_workspace::normalize_path(p) == norm)
            {
                list.push(target.clone());
                save_manual_roots(&manual_file, &list)?;
            }
            let key = project_workspace::git_common_dir(&target)
                .map(|c| format!("git:{c}"))
                .unwrap_or_else(|| format!("dir:{norm}"));
            let project_id = project_id_for_key(&key);
            let projects = discover_projects(&reader)?;
            Ok(json!({
                "ok": true,
                "projectId": project_id,
                "localPath": target.to_string_lossy(),
                "alreadyExisted": already_cloned,
                "projects": projects,
            }))
        })
    })
    .await
    .unwrap_or_else(|_| json!({ "ok": false, "error": "PROJECT_GIT_FAILED" }))
}

#[tauri::command]
pub(super) async fn project_remove(window: WebviewWindow, project_id: String) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let manual_file = reader.usage_dir.join("workspace-projects.json");
        let mut remove_norms = vec![project_workspace::normalize_path(&entry.root)];
        for d in &entry.member_dirs {
            remove_norms.push(project_workspace::normalize_path(d));
        }
        let filtered: Vec<PathBuf> = read_saved_roots(&manual_file)
            .into_iter()
            .filter(|p| {
                let n = project_workspace::normalize_path(p);
                !remove_norms.contains(&n)
            })
            .collect();
        save_manual_roots(&manual_file, &filtered)?;
        invalidate_project_caches(reader, &project_id);
        let projects = discover_projects(reader)?;
        Ok(json!({ "ok": true, "projects": projects }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_overview(
    window: WebviewWindow,
    project_id: String,
    force: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        const OVERVIEW_TTL: Duration = Duration::from_secs(20);
        let entry = resolve_project(reader, &project_id)?;
        let stamp = project_fast_stamp(&entry.root, &entry.id);
        if !force.unwrap_or(false) {
            if let Ok(guard) = reader.projects.overview_cache.lock() {
                if let Some((cached_stamp, at, val)) = guard.get(&entry.id) {
                    if *cached_stamp == stamp && at.elapsed() < OVERVIEW_TTL {
                        return Ok(val.clone());
                    }
                }
            }
        }
        let overview = project_workspace::inspect_project_overview(&entry.root, &entry.id)?;
        let payload = json!({ "ok": true, "overview": overview });
        if let Ok(mut guard) = reader.projects.overview_cache.lock() {
            if guard.len() >= 6 {
                guard.clear();
            }
            guard.insert(entry.id.clone(), (stamp, Instant::now(), payload.clone()));
        }
        Ok(payload)
    })
    .await
}

#[tauri::command]
pub(super) async fn project_read_doc(
    window: WebviewWindow,
    project_id: String,
    rel_path: String,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let doc = project_workspace::read_project_doc(&entry.root, &rel_path)?;
        Ok(json!({ "ok": true, "doc": doc }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_read_file(
    window: WebviewWindow,
    project_id: String,
    rel_path: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let base = resolve_worktree_path(&entry, worktree_id.as_deref())?;
        let doc = project_workspace::read_project_file(&base, &rel_path)?;
        Ok(json!({ "ok": true, "file": doc }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_read_image(
    window: WebviewWindow,
    project_id: String,
    doc_rel_path: Option<String>,
    img_src: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let base = resolve_worktree_path(&entry, worktree_id.as_deref())?;
        let image = project_workspace::read_project_image(&base, doc_rel_path.as_deref(), &img_src)?;
        Ok(json!({ "ok": true, "image": image }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_open_with_apps(window: WebviewWindow) -> Value {
    if main_window_app(&window).is_err() {
        return json!({ "ok": false, "apps": [] });
    }
    let apps = tauri::async_runtime::spawn_blocking(project_workspace::detect_open_with_apps)
        .await
        .unwrap_or_default();
    json!({ "ok": true, "apps": apps })
}

#[tauri::command]
pub(super) async fn project_open_with(
    window: WebviewWindow,
    project_id: String,
    app_id: String,
    rel_path: Option<String>,
    worktree_id: Option<String>,
    line: Option<u32>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let base = resolve_worktree_path(&entry, worktree_id.as_deref())?;
        let target = match rel_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(rel) => project_workspace::safe_resolve_inside(&base, rel, true)?,
            None => base,
        };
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

pub(super) fn resolve_allowed_session_target(
    reader: &Reader,
    session_cwd: Option<&str>,
    file_path: Option<&str>,
) -> Result<PathBuf, String> {
    let cwd_path = session_cwd
        .map(usage_engine::pathx::std_path)
        .filter(|p| p.is_dir());
    let Some(raw) = file_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return cwd_path.map(Path::to_path_buf).ok_or_else(|| "DIRECTORY_NOT_FOUND".to_owned());
    };
    if raw.contains('\0') {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let p = Path::new(raw);
    if !p.is_absolute()
        && !(raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
    {
        let base = cwd_path.ok_or_else(|| "DIRECTORY_NOT_FOUND".to_owned())?;
        return project_workspace::safe_resolve_inside(&base, raw, true);
    }
    if project_workspace::is_sensitive_path(raw) {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let meta = fs::symlink_metadata(p).map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
    if meta.file_type().is_symlink() {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let canon = fs::canonicalize(p).map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
    let mut allowed_roots: Vec<PathBuf> = Vec::new();
    if let Some(ref base) = cwd_path {
        if let Ok(c) = fs::canonicalize(base) {
            allowed_roots.push(c);
        }
    }
    if let Ok(guard) = reader.projects.registry.lock() {
        for proj in guard.values() {
            if let Ok(c) = fs::canonicalize(&proj.root) {
                allowed_roots.push(c);
            }
            for wt in proj.worktrees_by_id.values() {
                if let Ok(c) = fs::canonicalize(wt) {
                    allowed_roots.push(c);
                }
            }
        }
    }
    if allowed_roots.iter().any(|root| canon.starts_with(root)) {
        return Ok(canon);
    }
    Err("PROJECT_PATH_REJECTED".to_owned())
}

fn redact_clone_error(raw: &str) -> String {
    // Strip embedded URL credentials (`https://user:secret@host`) and GitHub tokens before showing to UI.
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find("://") {
        out.push_str(&rest[..idx + 3]);
        rest = &rest[idx + 3..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>'))
            .unwrap_or(rest.len());
        let segment = &rest[..end];
        if let Some(at) = segment.rfind('@') {
            out.push_str("***@");
            out.push_str(&segment[at + 1..]);
        } else {
            out.push_str(segment);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "github_pat_"] {
        while let Some(pos) = out.find(prefix) {
            let tail = &out[pos + prefix.len()..];
            let token_len = tail
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            out.replace_range(pos..pos + prefix.len() + token_len, "[REDACTED]");
        }
    }
    out
}

#[tauri::command]
pub(super) async fn project_git_state(
    window: WebviewWindow,
    project_id: String,
    options: Option<GitInspectOptions>,
    force: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        const GIT_STATE_TTL: Duration = Duration::from_secs(10);
        let entry = resolve_project(reader, &project_id)?;
        let opts = options.unwrap_or_default();
        let cache_key = GitStateCacheKey {
            project_id: entry.id.clone(),
            worktree_id: opts.worktree_id.clone(),
            branch: opts.branch.clone(),
            query: opts.query.clone(),
            limit: opts.limit,
        };
        let stamp = project_fast_stamp(&entry.root, &entry.id);
        if !force.unwrap_or(false) {
            if let Ok(guard) = reader.projects.git_state_cache.lock() {
                if let Some((cached_stamp, at, val)) = guard.get(&cache_key) {
                    if *cached_stamp == stamp && at.elapsed() < GIT_STATE_TTL {
                        return Ok(val.clone());
                    }
                }
            }
        }
        let git = project_workspace::inspect_project_git(&entry.root, &entry.id, &opts);
        if git.is_git {
            if let Ok(mut guard) = reader.projects.registry.lock() {
                if let Some(reg) = guard.get_mut(&entry.id) {
                    if let Some(first) = git.worktrees.first() {
                        reg.main_worktree_path = PathBuf::from(&first.path);
                    }
                    reg.worktrees_by_id = git
                        .worktrees
                        .iter()
                        .map(|w| (w.id.clone(), PathBuf::from(&w.path)))
                        .collect();
                }
            }
            let summary_stamp = project_workspace::git_common_dir(&entry.root)
                .and_then(|cd| project_workspace::fast_git_summary(&cd, &entry.root, &entry.id))
                .map_or(0, |f| f.state_stamp);
            if let Ok(mut cache_guard) = reader.projects.git_cache.lock() {
                cache_guard.insert(
                    entry.id.clone(),
                    CachedGitSummary::from_git_state(&git, &entry.root, summary_stamp),
                );
            }
        }
        let payload = json!({ "ok": true, "git": &git });
        if opts.worktree_id.is_none() && opts.branch.is_none() && opts.query.is_none() {
            if let Ok(mut guard) = reader.projects.parsed_git_cache.lock() {
                if guard.len() >= 4 {
                    guard.clear();
                }
                guard.insert(entry.id.clone(), (stamp, Instant::now(), std::sync::Arc::new(git)));
            }
        }
        if let Ok(mut guard) = reader.projects.git_state_cache.lock() {
            if guard.len() >= 6 {
                guard.clear();
            }
            guard.insert(cache_key, (stamp, Instant::now(), payload.clone()));
        }
        Ok(payload)
    })
    .await
}

#[tauri::command]
pub(super) async fn project_git_commit(
    window: WebviewWindow,
    project_id: String,
    hash: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let target = resolve_worktree_path(&entry, worktree_id.as_deref())?;
        let detail = project_workspace::inspect_git_commit(&target, &hash)?;
        Ok(json!({ "ok": true, "detail": detail }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_git_diff(
    window: WebviewWindow,
    project_id: String,
    file_path: String,
    options: Option<FileDiffOptions>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let opts = options.unwrap_or_default();
        let target = resolve_worktree_path(&entry, opts.worktree_id.as_deref())?;
        let diff = project_workspace::inspect_git_file_diff_at(
            &target,
            &file_path,
            opts.staged,
            opts.commit.as_deref(),
        )?;
        Ok(json!({ "ok": true, "diff": diff }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_git_fetch(window: WebviewWindow, project_id: String) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let msg = project_workspace::git_fetch(&entry.root)?;
        invalidate_project_caches(reader, &entry.id);
        Ok(json!({ "ok": true, "message": msg }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_worktree_create(
    window: WebviewWindow,
    project_id: String,
    request: WorktreeCreateRequest,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let worktree_path = project_workspace::create_worktree(&entry.root, &request)?;
        invalidate_project_caches(reader, &entry.id);
        let _ = discover_projects(reader);
        Ok(json!({ "ok": true, "worktreePath": worktree_path }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_worktree_create_with_task(
    window: WebviewWindow,
    project_id: String,
    request: WorktreeCreateRequest,
    contract: Option<helm_governance::TaskContractInput>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let created =
            project_workspace::create_worktree_detailed(&entry.root, &entry.id, &request)?;
        let mut saved_contract: Option<helm_governance::TaskContract> = None;
        if let Some(input) = contract {
            if !input.title.trim().is_empty() {
                let mut normalized = input;
                if normalized.goal.trim().is_empty() {
                    normalized.goal = normalized.title.trim().to_owned();
                }
                let changes =
                    helm_governance::collect_worktree_changes(Path::new(&created.path), None);
                let built = helm_governance::build_contract(normalized, None, changes.head_sha)?;
                helm_governance::save_contract(
                    &reader.usage_dir,
                    &entry.id,
                    &created.worktree_id,
                    &built,
                )?;
                saved_contract = Some(built);
            }
        }
        let _ = with_workspace_db(reader, |db| {
            let now = iso_from_ms(now_ms());
            let title = match &saved_contract {
                Some(c) => format!("分配工作树 · {}", c.title),
                None => format!("新建并行工作树 · {}", created.branch),
            };
            let detail = match &saved_contract {
                Some(c) if !c.allowed_paths.is_empty() => {
                    format!("允许路径：{}", c.allowed_paths.join("、"))
                }
                _ => created.path.clone(),
            };
            let _ = db.append_event(&NewWorkspaceEvent {
                project_id: entry.id.clone(),
                worktree_id: created.worktree_id.clone(),
                branch: created.branch.clone(),
                pr_number: None,
                kind: "worktree_created".to_owned(),
                severity: "neutral".to_owned(),
                actor: "Helm".to_owned(),
                title,
                detail,
                ref_sha: String::new(),
                tokens: 0,
                cost_usd: 0.0,
                dedupe_key: format!("wt:created:{}:{}", created.worktree_id, now),
                created_at: now,
            });
            Ok(())
        });
        invalidate_project_caches(reader, &entry.id);
        let _ = discover_projects(reader);
        let summaries = load_project_contract_summaries(reader, &entry.id, &HashMap::new());
        let scope_overlaps = helm_governance::detect_contract_scope_overlaps(&summaries);
        Ok(json!({
            "ok": true,
            "worktreeId": created.worktree_id,
            "worktreePath": created.path,
            "branch": created.branch,
            "contract": saved_contract,
            "scopeOverlaps": scope_overlaps,
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_worktree_remove(
    window: WebviewWindow,
    project_id: String,
    worktree_id: String,
    force: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let wt_path = resolve_worktree_path(&entry, Some(&worktree_id))?;
        project_workspace::remove_worktree(
            &entry.root,
            &wt_path,
            &entry.main_worktree_path,
            force.unwrap_or(false),
        )?;
        invalidate_project_caches(reader, &entry.id);
        let _ = discover_projects(reader);
        Ok(json!({ "ok": true }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_github_state(
    window: WebviewWindow,
    project_id: String,
    options: Option<GithubInspectOptions>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let opts = options.unwrap_or_default();
        let github = with_workspace_db(reader, |db| {
            Ok(project_workspace::inspect_project_github_with_cache(
                &entry.root,
                &entry.id,
                &opts,
                db,
            ))
        })
        .unwrap_or_else(|_| project_workspace::inspect_project_github(&entry.root, &opts));
        Ok(json!({ "ok": true, "github": github }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_pr_detail(
    window: WebviewWindow,
    project_id: String,
    pr_number: u64,
    force: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let (mut detail, attrs) = with_workspace_db(reader, |db| {
            let detail = project_workspace::inspect_pr_detail(
                &entry.root,
                &entry.id,
                pr_number,
                force.unwrap_or(false),
                db,
            )?;
            let attrs = db
                .list_commit_attributions(&entry.id, None, None)
                .unwrap_or_default();
            Ok((detail, attrs))
        })?;
        let head_ref = detail["pr"]["headRef"].as_str().unwrap_or("").to_owned();
        let pr_cost = summarize_pr_cost(pr_number, &head_ref, &attrs);
        let mut matched_worktree_id: Option<String> = None;
        for (wt_id, wt_path) in &entry.worktrees_by_id {
            if project_workspace::fast_worktree_branch(wt_path).as_deref()
                == Some(head_ref.as_str())
            {
                matched_worktree_id = Some(wt_id.clone());
                break;
            }
        }
        let gov_latest = matched_worktree_id.as_deref().and_then(|wt_id| {
            helm_governance::load_ledger(&reader.usage_dir, &entry.id)
                .into_iter()
                .find(|r| r.worktree_id == wt_id)
        });
        if let Some(obj) = detail.as_object_mut() {
            obj.insert("prCost".to_owned(), json!(pr_cost));
            obj.insert("matchedWorktreeId".to_owned(), json!(matched_worktree_id));
            obj.insert("governanceLatest".to_owned(), json!(gov_latest));
            obj.insert("ok".to_owned(), json!(true));
        }
        Ok(detail)
    })
    .await
}

#[tauri::command]
pub(super) async fn project_collaboration_state(
    window: WebviewWindow,
    project_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let payload = build_project_collaboration(reader, &entry)?;
        Ok(payload)
    })
    .await
}

#[tauri::command]
pub(super) async fn project_timeline(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    branch: Option<String>,
    pr_number: Option<u64>,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let wt_filter = worktree_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut br_filter = branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let need_initial_attr = with_workspace_db(reader, |db| {
            if br_filter.is_none() {
                if let Some(pr_num) = pr_number {
                    let prs = db
                        .list_pr_facts(Some(&entry.id), None, None)
                        .unwrap_or_default();
                    if let Some(found) = prs.into_iter().find(|p| p.number == pr_num) {
                        if !found.head_ref.trim().is_empty() {
                            br_filter = Some(found.head_ref);
                        }
                    }
                }
            }
            let existing_any = db
                .list_commit_attributions(&entry.id, None, None)
                .unwrap_or_default();
            Ok(existing_any.is_empty())
        })?;
        // Populate initial attributions outside DB lock if the project hasn't opened its workbench yet
        // (e.g. clicking Timeline directly on a project card in the multi-project Action Board).
        if need_initial_attr {
            let git = project_workspace::inspect_project_git(
                &entry.root,
                &entry.id,
                &GitInspectOptions {
                    limit: Some(30),
                    ..Default::default()
                },
            );
            if git.is_git && !git.worktrees.is_empty() {
                let all_sessions = collect_all_sessions(reader);
                let inputs = collect_worktree_commits_for_attribution(
                    &git.worktrees,
                    git.base_branch.as_deref(),
                    30,
                );
                let computed = attribute_commits(&entry.id, &inputs, &all_sessions);
                let _ = with_workspace_db(reader, |db| db.upsert_commit_attributions(&computed).map(|_| ()));
            }
        }
        let (events, commits, revision) = with_workspace_db(reader, |db| {
            let events = db.list_events(
                &entry.id,
                wt_filter.as_deref(),
                br_filter.as_deref(),
                pr_number,
                80,
            )?;
            // Scope commits consistently: prefer branch scope (covers PRs & worktree branch),
            // fall back to worktree scope when no branch is known, and never leak all-project
            // commits when a PR number was requested without a matching branch.
            let commits = if let Some(ref br) = br_filter {
                db.list_commit_attributions(&entry.id, Some(br.as_str()), None)?
            } else if let Some(ref wt) = wt_filter {
                db.list_commit_attributions(&entry.id, None, Some(wt.as_str()))?
            } else if pr_number.is_some() {
                Vec::new()
            } else {
                db.list_commit_attributions(&entry.id, None, None)?
            };
            let revision = db.latest_event_seq(Some(&entry.id)).unwrap_or(0);
            Ok((events, commits, revision))
        })?;

        let mut total_tokens = 0u64;
        let mut total_cost = 0.0_f64;
        let mut attributed_count = 0usize;
        let mut agent_totals: HashMap<String, f64> = HashMap::new();
        for c in &commits {
            if c.confidence != "unattributed" {
                attributed_count += 1;
                total_tokens = total_tokens.saturating_add(c.tokens);
                total_cost += c.cost_usd;
                if !c.agent.is_empty() {
                    *agent_totals.entry(c.agent.clone()).or_insert(0.0) += c.cost_usd;
                }
            }
        }
        let primary_agent = agent_totals
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(ag, _)| ag);

        Ok(json!({
            "ok": true,
            "projectId": entry.id,
            "events": events,
            "commits": commits,
            "summary": {
                "totalTokens": total_tokens,
                "estimatedCostUsd": (total_cost * 10_000.0).round() / 10_000.0,
                "commitCount": commits.len(),
                "attributedCount": attributed_count,
                "primaryAgent": primary_agent,
                "eventCount": events.len(),
            },
            "revision": revision,
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_board_snapshot(
    window: WebviewWindow,
    scope_project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let need_discover = reader
            .projects
            .registry
            .lock()
            .map_or(true, |guard| guard.is_empty());
        if need_discover {
            let _ = discover_projects(reader);
        }
        let registered: Vec<RegisteredProject> = reader
            .projects
            .registry
            .lock()
            .map(|guard| guard.values().cloned().collect())
            .unwrap_or_default();
        let scope_id = scope_project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let all_sessions = collect_all_sessions(reader);
        let (all_seats, mut project_counts, revision) = with_workspace_db(reader, |db| {
            let mut all_seats: Vec<DerivedWorktreeSeat> = Vec::new();
            let mut project_counts: Vec<Value> = Vec::new();
            for proj in &registered {
                if !proj.root.is_dir() {
                    continue;
                }
                // Cross-project Action Board only tracks Git repositories; arbitrary historical
                // non-Git session folders (e.g. screenshot/temp dirs) stay out of the Kanban board.
                if scope_id.is_none() && project_workspace::git_common_dir(&proj.root).is_none() {
                    continue;
                }
                let seats = build_fast_project_seats(reader, proj, Some(db), &all_sessions);
                let active_count = seats.iter().filter(|s| s.board_lane != "idle").count();
                let proj_name = proj
                    .root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("project")
                    .to_owned();
                project_counts.push(json!({
                    "id": proj.id,
                    "name": proj_name,
                    "seatCount": active_count,
                }));
                if scope_id.is_none() || scope_id == Some(proj.id.as_str()) {
                    all_seats.extend(seats);
                }
            }
            let revision = db.latest_event_seq(scope_id).unwrap_or(0);
            Ok((all_seats, project_counts, revision))
        })
        .unwrap_or_else(|_| {
            let mut all_seats: Vec<DerivedWorktreeSeat> = Vec::new();
            let mut project_counts: Vec<Value> = Vec::new();
            for proj in &registered {
                if !proj.root.is_dir() {
                    continue;
                }
                if scope_id.is_none() && project_workspace::git_common_dir(&proj.root).is_none() {
                    continue;
                }
                let seats = build_fast_project_seats(reader, proj, None, &all_sessions);
                let active_count = seats.iter().filter(|s| s.board_lane != "idle").count();
                let proj_name = proj
                    .root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("project")
                    .to_owned();
                project_counts.push(json!({
                    "id": proj.id,
                    "name": proj_name,
                    "seatCount": active_count,
                }));
                if scope_id.is_none() || scope_id == Some(proj.id.as_str()) {
                    all_seats.extend(seats);
                }
            }
            (all_seats, project_counts, 0)
        });
        project_counts.sort_by(|a, b| {
            b["seatCount"]
                .as_u64()
                .unwrap_or(0)
                .cmp(&a["seatCount"].as_u64().unwrap_or(0))
                .then_with(|| {
                    a["name"]
                        .as_str()
                        .unwrap_or("")
                        .cmp(b["name"].as_str().unwrap_or(""))
                })
        });

        let mut working = Vec::new();
        let mut needs_you = Vec::new();
        let mut in_review = Vec::new();
        let mut ready = Vec::new();
        let mut idle = Vec::new();
        for seat in all_seats {
            match seat.board_lane.as_str() {
                "needs_you" => needs_you.push(seat),
                "in_review" => in_review.push(seat),
                "ready" => ready.push(seat),
                "idle" => {
                    if scope_id.is_some() {
                        // Single-project scope keeps the project's clean main worktree visible
                        // (with calm Idle badge, not a fake active spinner).
                        working.push(seat);
                    } else {
                        idle.push(seat);
                    }
                }
                _ => working.push(seat),
            }
        }

        Ok(json!({
            "ok": true,
            "scopeProjectId": scope_id,
            "lanes": {
                "working": working,
                "needsYou": needs_you,
                "inReview": in_review,
                "ready": ready,
            },
            "idleSeats": idle,
            "counts": {
                "working": working.len(),
                "needsYou": needs_you.len(),
                "inReview": in_review.len(),
                "ready": ready.len(),
                "idle": idle.len(),
                "total": working.len() + needs_you.len() + in_review.len() + ready.len(),
            },
            "projects": project_counts,
            "revision": revision,
            "fetchedAt": iso_from_ms(now_ms()),
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_github_create_pr(
    window: WebviewWindow,
    project_id: String,
    request: CreatePrRequest,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let (url, number) = project_workspace::create_github_pr(&entry.root, &request)?;
        Ok(json!({ "ok": true, "url": url, "number": number }))
    })
    .await
}

fn read_shared_caches_cached(reader: &Reader) -> Vec<SharedCacheInfo> {
    const TTL: Duration = Duration::from_secs(60);
    if let Ok(guard) = reader.projects.shared_caches.lock() {
        if let Some((at, ref cached)) = *guard {
            if at.elapsed() < TTL {
                return cached.clone();
            }
        }
    }
    let fresh = project_workspace::inspect_shared_caches();
    if let Ok(mut guard) = reader.projects.shared_caches.lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn build_storage_project_input(
    reader: &Reader,
    entry: &RegisteredProject,
) -> StorageProjectInput {
    let mut worktrees_map = entry.worktrees_by_id.clone();
    let mut main_path = entry.main_worktree_path.clone();
    let common_dir = project_workspace::git_common_dir(&entry.root);
    let is_git = common_dir.is_some();

    if let Some(ref cd) = common_dir {
        if let Some(fast) = project_workspace::fast_git_summary(cd, &entry.root, &entry.id) {
            if fast.root.is_dir() {
                main_path = fast.root;
            }
            // Replace stale worktree map so removed worktrees are pruned immediately.
            worktrees_map = fast.worktrees_by_id;
        }
    }

    if worktrees_map.is_empty() && entry.root.is_dir() {
        let root_id = worktree_id_for_path(&entry.id, &entry.root);
        worktrees_map.insert(root_id, entry.root.clone());
    }

    if let Ok(mut guard) = reader.projects.registry.lock() {
        if let Some(reg) = guard.get_mut(&entry.id) {
            reg.main_worktree_path = main_path.clone();
            reg.worktrees_by_id = worktrees_map.clone();
        }
    }

    let main_norm = project_workspace::normalize_path(&main_path);
    let mut worktrees: Vec<StorageWorktreeInput> = worktrees_map
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(wt_id, wt_path)| {
            let wt_name = wt_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("worktree")
                .to_owned();
            let is_main = project_workspace::normalize_path(&wt_path) == main_norm;
            let branch = if is_git {
                project_workspace::fast_worktree_branch(&wt_path)
            } else {
                None
            };
            StorageWorktreeInput {
                id: wt_id,
                name: wt_name,
                path: wt_path,
                branch,
                is_main,
            }
        })
        .collect();

    worktrees.sort_by(|a, b| b.is_main.cmp(&a.is_main).then_with(|| a.name.cmp(&b.name)));

    let project_name = main_path
        .file_name()
        .and_then(|s| s.to_str())
        .or_else(|| entry.root.file_name().and_then(|s| s.to_str()))
        .unwrap_or("project")
        .to_owned();

    StorageProjectInput {
        project_id: entry.id.clone(),
        project_name,
        is_git,
        worktrees,
    }
}

#[tauri::command]
pub(super) async fn project_storage_inspect(
    window: WebviewWindow,
    project_id: Option<String>,
    scope: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let effective_scope = match scope.as_deref() {
            Some("all") => "all",
            _ if project_id.as_deref().map_or(true, str::is_empty) => "all",
            _ => "project",
        };

        let inputs: Vec<StorageProjectInput> = if effective_scope == "all" {
            let need_discover = reader
                .projects
                .registry
                .lock()
                .map_or(true, |guard| guard.is_empty());
            if need_discover {
                let _ = discover_projects(reader);
            }
            let registered: Vec<RegisteredProject> = reader
                .projects
                .registry
                .lock()
                .map(|guard| guard.values().cloned().collect())
                .unwrap_or_default();
            registered
                .iter()
                .filter(|entry| entry.root.is_dir())
                .map(|entry| build_storage_project_input(reader, entry))
                .collect()
        } else {
            let pid = project_id.as_deref().unwrap_or("");
            let entry = resolve_project(reader, pid)?;
            vec![build_storage_project_input(reader, &entry)]
        };

        let shared_caches = read_shared_caches_cached(reader);
        let storage = project_workspace::inspect_projects_storage_with_extensions(
            &reader.usage_dir,
            &inputs,
            effective_scope,
            shared_caches,
        );
        Ok(json!({ "ok": true, "storage": storage }))
    })
    .await
}

const MAX_CLEAN_ITEMS_PER_CALL: usize = 200;

#[tauri::command]
pub(super) async fn project_storage_clean(
    window: WebviewWindow,
    items: Vec<CleanArtifactItemRequest>,
) -> Value {
    run_task(&window, move |reader| {
        if items.is_empty() {
            return Err("PROJECT_STORAGE_EMPTY".to_owned());
        }
        if items.len() > MAX_CLEAN_ITEMS_PER_CALL {
            return Err("PROJECT_STORAGE_TOO_MANY_ITEMS".to_owned());
        }
        let mut seen = std::collections::HashSet::new();
        let mut results: Vec<CleanArtifactItemResult> = Vec::new();

        for item in items {
            let dedup_key = format!(
                "{}:{}:{}",
                item.project_id,
                item.worktree_id,
                item.rel_path.replace('\\', "/").to_ascii_lowercase()
            );
            if !seen.insert(dedup_key) {
                continue;
            }
            let entry = match resolve_project(reader, &item.project_id) {
                Ok(e) => e,
                Err(_) => {
                    results.push(CleanArtifactItemResult {
                        project_id: item.project_id,
                        worktree_id: item.worktree_id,
                        rel_path: item.rel_path,
                        status: CleanItemStatus::SkippedUnsafe,
                        freed_bytes: 0,
                        message: Some("项目未登记或目录已移除".to_owned()),
                    });
                    continue;
                }
            };
            let mut resolved_wt = entry
                .worktrees_by_id
                .get(&item.worktree_id)
                .cloned()
                .filter(|p| p.is_dir())
                .or_else(|| {
                    (worktree_id_for_path(&entry.id, &entry.root) == item.worktree_id
                        && entry.root.is_dir())
                    .then(|| entry.root.clone())
                });
            if resolved_wt.is_none() {
                if let Some(cd) = project_workspace::git_common_dir(&entry.root) {
                    if let Some(fast) = project_workspace::fast_git_summary(&cd, &entry.root, &entry.id) {
                        if let Ok(mut guard) = reader.projects.registry.lock() {
                            if let Some(reg) = guard.get_mut(&entry.id) {
                                reg.worktrees_by_id = fast.worktrees_by_id.clone();
                            }
                        }
                        resolved_wt = fast
                            .worktrees_by_id
                            .get(&item.worktree_id)
                            .cloned()
                            .filter(|p| p.is_dir());
                    }
                }
            }
            let wt_path = match resolved_wt {
                Some(p) => p,
                None => {
                    results.push(CleanArtifactItemResult {
                        project_id: item.project_id,
                        worktree_id: item.worktree_id,
                        rel_path: item.rel_path,
                        status: CleanItemStatus::SkippedUnsafe,
                        freed_bytes: 0,
                        message: Some("工作副本未在已登记范围内".to_owned()),
                    });
                    continue;
                }
            };
            let is_git = project_workspace::git_common_dir(&wt_path).is_some();
            results.push(project_workspace::clean_artifact_target_with_extensions(
                &reader.usage_dir,
                &entry.id,
                &item.worktree_id,
                &wt_path,
                &item.rel_path,
                is_git,
            ));
        }

        let summary = project_workspace::summarize_clean_results(results);
        Ok(json!({ "ok": true, "result": summary }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_storage_finding_resolve(
    window: WebviewWindow,
    project_id: String,
    finding_id: String,
    resolved: bool,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let updated = project_workspace::resolve_agent_storage_finding(
            &reader.usage_dir,
            &entry.id,
            &finding_id,
            resolved,
        )?;
        Ok(json!({ "ok": true, "finding": updated }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_storage_rule_delete(
    window: WebviewWindow,
    project_id: String,
    rule_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let entry = resolve_project(reader, &project_id)?;
        let removed = project_workspace::delete_custom_artifact_rule(
            &reader.usage_dir,
            &entry.id,
            &rule_id,
        )?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn project_open_folder(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
) -> Value {
    let target = match main_window_app(&window) {
        Ok(app) => {
            let reader = app.state::<Reader>();
            resolve_project(&reader, &project_id)
                .and_then(|entry| resolve_worktree_path(&entry, worktree_id.as_deref()))
                .ok()
        }
        Err(_) => None,
    };
    match target {
        Some(path) => {
            let ok = tauri_plugin_opener::open_path(path, None::<&str>).is_ok();
            json!({ "ok": ok })
        }
        None => json!({ "ok": false }),
    }
}

#[tauri::command]
pub(super) async fn project_open_url(window: WebviewWindow, url: String) -> Value {
    if main_window_app(&window).is_err() {
        return json!({ "ok": false });
    }
    let Some(safe) = project_workspace::is_safe_openable_url(&url) else {
        return json!({ "ok": false });
    };
    let ok = tauri_plugin_opener::open_url(&safe, None::<&str>).is_ok();
    json!({ "ok": ok })
}

fn open_workspace_db(reader: &Reader) -> Result<WorkspaceStateDb, String> {
    WorkspaceStateDb::open(&reader.usage_dir.join(WORKSPACE_STATE_DB_FILE))
}

/// Reuses a single persistent `WorkspaceStateDb` handle for fast local SQLite reads/writes,
/// avoiding repeated file opens and DDL checks while never holding the lock across network calls.
fn with_workspace_db<T>(
    reader: &Reader,
    f: impl FnOnce(&mut WorkspaceStateDb) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = reader
        .projects
        .workspace_db
        .lock()
        .map_err(|_| "WORKSPACE_DB_LOCK_POISONED".to_owned())?;
    if guard.is_none() {
        *guard = Some(open_workspace_db(reader)?);
    }
    let db = guard.as_mut().ok_or_else(|| "WORKSPACE_DB_UNAVAILABLE".to_owned())?;
    let res = f(db);
    if res.is_err() {
        // Drop handle on error so the next call reopens cleanly.
        *guard = None;
    }
    res
}

pub(super) fn record_governance_event(reader: &Reader, run: &helm_governance::EvidenceLedgerEntry) {
    let _ = with_workspace_db(reader, |db| {
        let status_str = serde_json::to_value(run.overall_status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "not_run".to_owned());
        let tier_str = serde_json::to_value(run.tier)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "quick".to_owned());
        let summary_json = serde_json::to_string(&json!({
            "verdictLabel": run.verdict_label,
            "coverage": run.coverage,
            "violations": run.protected_violations.len(),
        }))
        .unwrap_or_else(|_| "{}".to_owned());

        let _ = db.record_governance_run(&GovernanceRunRecord {
            run_id: run.run_id.clone(),
            project_id: run.project_id.clone(),
            worktree_id: run.worktree_id.clone(),
            branch: run.branch.clone().unwrap_or_default(),
            head_sha: run.head_sha.clone().unwrap_or_default(),
            tier: tier_str,
            overall_status: status_str.clone(),
            passed_count: run.coverage.passed as u64,
            failed_count: (run.coverage.failed + run.coverage.blocked) as u64,
            missing_count: run.coverage.missing as u64,
            duration_ms: run.duration_ms,
            summary_json,
            finished_at: run.finished_at.clone(),
        });

        let severity = match status_str.as_str() {
            "pass" => "good",
            "blocked" | "fail" => "error",
            "partial" => "warn",
            _ => "neutral",
        };
        let short_sha: String = run
            .head_sha
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(7)
            .collect();
        let _ = db.append_event(&NewWorkspaceEvent {
            project_id: run.project_id.clone(),
            worktree_id: run.worktree_id.clone(),
            branch: run.branch.clone().unwrap_or_default(),
            pr_number: None,
            kind: "gate_run".to_owned(),
            severity: severity.to_owned(),
            actor: "质量门禁".to_owned(),
            title: format!("{} · {}", run.tier.label(), run.verdict_label),
            detail: format!(
                "通过 {} · 失败 {} · 缺工具 {}",
                run.coverage.passed,
                run.coverage.failed + run.coverage.blocked,
                run.coverage.missing
            ),
            ref_sha: short_sha,
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: format!("gov:run:{}", run.run_id),
            created_at: run.finished_at.clone(),
        });
        Ok(())
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record_governance_action_event(
    reader: &Reader,
    project_id: &str,
    worktree_id: &str,
    branch: Option<&str>,
    kind: &str,
    severity: &str,
    title: &str,
    detail: &str,
    dedupe_key: &str,
) {
    let _ = with_workspace_db(reader, |db| {
        let _ = db.append_event(&NewWorkspaceEvent {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            branch: branch.unwrap_or("").to_owned(),
            pr_number: None,
            kind: kind.to_owned(),
            severity: severity.to_owned(),
            actor: "人工处置".to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            ref_sha: String::new(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: dedupe_key.to_owned(),
            created_at: iso_from_ms(now_ms()),
        });
        Ok(())
    });
}

fn collect_all_sessions(reader: &Reader) -> Vec<SessionAttributionInput> {
    reader
        .with_store(|store| {
            let rows = store.session_attribution_summaries()?;
            Ok(rows
                .into_iter()
                .map(|row| SessionAttributionInput {
                    session_key: row.session_key,
                    agent: row.agent,
                    model: row.model,
                    cwd: row.cwd,
                    start_ms: row.start_ms,
                    end_ms: row.end_ms,
                    tokens: row.tokens,
                    cost_usd: row.cost_usd,
                })
                .collect())
        })
        .unwrap_or_default()
}

fn match_worktree_sessions(
    worktrees: &[(String, String)],
    sessions: &[SessionAttributionInput],
) -> (HashMap<String, Vec<String>>, HashMap<String, (u64, f64, Option<String>)>) {
    let mut agents_by_wt: HashMap<String, Vec<String>> = HashMap::new();
    let mut totals_by_wt: HashMap<String, (u64, f64, HashMap<String, f64>)> = HashMap::new();
    let norm_wts: Vec<(&str, String)> = worktrees
        .iter()
        .map(|(id, path)| (id.as_str(), project_workspace::normalize_raw_path(path)))
        .collect();

    for sess in sessions {
        let s_norm = project_workspace::normalize_raw_path(&sess.cwd);
        if s_norm.is_empty() {
            continue;
        }
        // Longest prefix match so nested worktrees resolve to the exact worktree directory.
        let mut best: Option<(&str, usize)> = None;
        for (wt_id, wt_norm) in &norm_wts {
            let matched = s_norm == *wt_norm
                || s_norm
                    .strip_prefix(wt_norm.as_str())
                    .is_some_and(|rest| rest.starts_with('/'));
            if matched {
                let len = wt_norm.len();
                if best.is_none_or(|(_, blen)| len > blen) {
                    best = Some((*wt_id, len));
                }
            }
        }
        if let Some((wt_id, _)) = best {
            let list = agents_by_wt.entry(wt_id.to_owned()).or_default();
            if !list.contains(&sess.agent) {
                list.push(sess.agent.clone());
            }
            let entry = totals_by_wt
                .entry(wt_id.to_owned())
                .or_insert_with(|| (0, 0.0, HashMap::new()));
            entry.0 = entry.0.saturating_add(sess.tokens);
            entry.1 += sess.cost_usd;
            *entry.2.entry(sess.agent.clone()).or_insert(0.0) += sess.cost_usd;
        }
    }

    let summary = totals_by_wt
        .into_iter()
        .map(|(wt_id, (tokens, cost, by_ag))| {
            let primary = by_ag
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(ag, _)| ag);
            (wt_id, (tokens, (cost * 10_000.0).round() / 10_000.0, primary))
        })
        .collect();
    (agents_by_wt, summary)
}

fn load_project_contract_summaries(
    reader: &Reader,
    project_id: &str,
    wt_meta: &HashMap<String, (String, Option<String>)>,
) -> Vec<helm_governance::WorktreeContractSummary> {
    helm_governance::load_all_project_contracts(&reader.usage_dir, project_id)
        .into_iter()
        .map(|(wt_id, contract)| {
            let (name, branch) = wt_meta
                .get(&wt_id)
                .cloned()
                .unwrap_or((wt_id.clone(), None));
            helm_governance::WorktreeContractSummary {
                worktree_id: wt_id,
                worktree_name: Some(name),
                branch,
                contract,
            }
        })
        .collect()
}

fn index_cached_prs(
    db: Option<&WorkspaceStateDb>,
    project_id: &str,
    remote_repo: Option<&str>,
) -> (
    HashMap<String, PrFactRecord>,
    HashMap<u64, Vec<PrCheckRecord>>,
    HashMap<u64, Vec<PrReviewThreadRecord>>,
) {
    let mut pr_by_branch: HashMap<String, PrFactRecord> = HashMap::new();
    let mut checks_by_pr: HashMap<u64, Vec<PrCheckRecord>> = HashMap::new();
    let mut threads_by_pr: HashMap<u64, Vec<PrReviewThreadRecord>> = HashMap::new();
    let Some(db) = db else {
        return (pr_by_branch, checks_by_pr, threads_by_pr);
    };
    let prs = db
        .list_pr_facts(Some(project_id), None, None)
        .unwrap_or_default();
    let repo_key = remote_repo
        .map(str::to_owned)
        .or_else(|| prs.first().map(|p| p.repo_full_name.clone()));
    if let Some(ref repo) = repo_key {
        for ck in db.list_pr_checks_for_repo(repo).unwrap_or_default() {
            checks_by_pr.entry(ck.pr_number).or_default().push(ck);
        }
        for th in db.list_pr_review_threads_for_repo(repo).unwrap_or_default() {
            threads_by_pr.entry(th.pr_number).or_default().push(th);
        }
    }
    // Prefer OPEN PR over MERGED/CLOSED for the same head_ref.
    for pr in prs {
        let replace = match pr_by_branch.get(&pr.head_ref) {
            None => true,
            Some(existing) => {
                pr.state.eq_ignore_ascii_case("OPEN")
                    && !existing.state.eq_ignore_ascii_case("OPEN")
            }
        };
        if replace {
            pr_by_branch.insert(pr.head_ref.clone(), pr);
        }
    }
    (pr_by_branch, checks_by_pr, threads_by_pr)
}

fn build_project_collaboration(reader: &Reader, entry: &RegisteredProject) -> Result<Value, String> {
    const COLLAB_GIT_TTL: Duration = Duration::from_secs(5);
    let stamp = project_fast_stamp(&entry.root, &entry.id);
    let cached_git = reader
        .projects
        .parsed_git_cache
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .get(&entry.id)
                .filter(|(s, at, _)| *s == stamp && at.elapsed() < COLLAB_GIT_TTL)
                .map(|(_, _, g)| std::sync::Arc::clone(g))
        });
    let git = match cached_git {
        Some(g) => g,
        None => {
            let fresh = std::sync::Arc::new(project_workspace::inspect_project_git(
                &entry.root,
                &entry.id,
                &GitInspectOptions {
                    limit: Some(60),
                    ..Default::default()
                },
            ));
            if let Ok(mut guard) = reader.projects.parsed_git_cache.lock() {
                if guard.len() >= 4 {
                    guard.clear();
                }
                guard.insert(entry.id.clone(), (stamp, Instant::now(), std::sync::Arc::clone(&fresh)));
            }
            fresh
        }
    };

    let mut wt_meta: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut wt_pairs: Vec<(String, String)> = Vec::new();
    for wt in &git.worktrees {
        wt_meta.insert(wt.id.clone(), (wt.name.clone(), wt.branch.clone()));
        wt_pairs.push((wt.id.clone(), wt.path.clone()));
    }
    if wt_pairs.is_empty() {
        let fallback_id = worktree_id_for_path(&entry.id, &entry.root);
        let fallback_name = entry
            .root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_owned();
        wt_meta.insert(fallback_id.clone(), (fallback_name, None));
        wt_pairs.push((fallback_id, entry.root.to_string_lossy().to_string()));
    }

    let contracts = load_project_contract_summaries(reader, &entry.id, &wt_meta);
    let scope_overlaps = helm_governance::detect_contract_scope_overlaps(&contracts);
    let contract_by_wt: HashMap<&str, &helm_governance::TaskContract> = contracts
        .iter()
        .map(|c| (c.worktree_id.as_str(), &c.contract))
        .collect();

    let all_sessions = collect_all_sessions(reader);
    let (agents_by_wt, session_totals_by_wt) = match_worktree_sessions(&wt_pairs, &all_sessions);

    // Refresh per-worktree git summary cache so the multi-project Action Board stays in sync.
    if git.is_git {
        let summary_stamp = project_fast_stamp(&entry.root, &entry.id);
        if let Ok(mut guard) = reader.projects.git_cache.lock() {
            guard.insert(
                entry.id.clone(),
                CachedGitSummary::from_git_state(&git, &entry.root, summary_stamp),
            );
        }
    }

    // Collect commits per worktree with full %B bodies (feature worktrees first) so
    // Helm-Session trailers and feature-branch ownership attribute accurately.
    let commit_inputs = collect_worktree_commits_for_attribution(
        &git.worktrees,
        git.base_branch.as_deref(),
        40,
    );
    let computed_attrs: Vec<CommitAttributionRecord> =
        attribute_commits(&entry.id, &commit_inputs, &all_sessions);
    let (stored_attrs, (pr_by_branch, checks_by_pr, threads_by_pr), gov_history, revision) =
        with_workspace_db(reader, |db| {
            let _ = db.upsert_commit_attributions(&computed_attrs);
            let stored = db
                .list_commit_attributions(&entry.id, None, None)
                .unwrap_or_else(|_| computed_attrs.clone());
            let prs = index_cached_prs(Some(db), &entry.id, git.remote_repo.as_deref());
            let gov = db
                .list_governance_runs(&entry.id, None, 40)
                .unwrap_or_default();
            let rev = db.latest_event_seq(Some(&entry.id)).unwrap_or(0);
            Ok((stored, prs, gov, rev))
        })?;
    let worktree_costs = summarize_worktree_costs(&stored_attrs, &agents_by_wt);

    let mut pr_costs: HashMap<u64, PrCostSummary> = HashMap::new();
    for pr in pr_by_branch.values() {
        pr_costs.insert(
            pr.number,
            summarize_pr_cost(pr.number, &pr.head_ref, &stored_attrs),
        );
    }

    let ledger = helm_governance::load_ledger(&reader.usage_dir, &entry.id);
    let budget_policy = helm_governance::load_budget_policy(&reader.usage_dir, &entry.id);
    let project_name = entry
        .root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_owned();
    let now = iso_from_ms(now_ms());

    let mut seats = Vec::new();
    for wt in &git.worktrees {
        let file_conflict_count = git
            .conflicts
            .iter()
            .filter(|c| c.worktree_ids.iter().any(|id| id == &wt.id))
            .count();
        let scope_overlap_count = scope_overlaps
            .iter()
            .filter(|w| w.worktree_ids.iter().any(|id| id == &wt.id))
            .count();
        let contract = contract_by_wt.get(wt.id.as_str()).copied();
        let latest_gov = ledger.iter().find(|r| r.worktree_id == wt.id);
        let gov_status = latest_gov.and_then(|r| {
            serde_json::to_value(r.overall_status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
        });
        let gov_failed = latest_gov
            .map(|r| r.coverage.failed + r.coverage.blocked)
            .unwrap_or(0);
        let breaker = helm_governance::evaluate_circuit_breaker(&ledger, &wt.id, &budget_policy);
        let pr = wt
            .branch
            .as_deref()
            .and_then(|b| pr_by_branch.get(b))
            .cloned();
        let pr_checks = pr
            .as_ref()
            .and_then(|p| checks_by_pr.get(&p.number))
            .cloned()
            .unwrap_or_default();
        let pr_threads = pr
            .as_ref()
            .and_then(|p| threads_by_pr.get(&p.number))
            .cloned()
            .unwrap_or_default();
        let wt_cost = worktree_costs.get(&wt.id);
        let sess_tot = session_totals_by_wt.get(&wt.id);
        let total_tokens = wt_cost
            .map(|c| c.total_tokens)
            .filter(|t| *t > 0)
            .or_else(|| sess_tot.map(|s| s.0))
            .unwrap_or(0);
        let estimated_cost_usd = wt_cost
            .map(|c| c.estimated_cost_usd)
            .filter(|c| *c > 0.0)
            .or_else(|| sess_tot.map(|s| s.1))
            .unwrap_or(0.0);
        let primary_agent = wt_cost
            .and_then(|c| c.primary_agent.clone())
            .or_else(|| sess_tot.and_then(|s| s.2.clone()));
        let active_agents = wt_cost
            .map(|c| c.active_agents.clone())
            .or_else(|| agents_by_wt.get(&wt.id).cloned())
            .unwrap_or_default();

        seats.push(derive_worktree_seat(WorktreeDerivationInput {
            project_id: entry.id.clone(),
            project_name: project_name.clone(),
            worktree_id: wt.id.clone(),
            worktree_name: wt.name.clone(),
            worktree_path: wt.path.clone(),
            branch: wt.branch.clone(),
            is_main: wt.is_main,
            dirty_count: wt.dirty_files.len(),
            ahead: wt.ahead,
            behind: wt.behind,
            file_conflict_count,
            scope_overlap_count,
            task_title: contract.map(|c| c.title.clone()),
            allowed_paths: contract.map(|c| c.allowed_paths.clone()).unwrap_or_default(),
            governance_status: gov_status,
            governance_failed_count: gov_failed,
            governance_tripped: breaker.level == helm_governance::BreakerLevel::Tripped,
            pr,
            pr_checks,
            pr_threads,
            primary_agent,
            active_agents,
            total_tokens,
            estimated_cost_usd,
            updated_at: now.clone(),
        }));
    }

    Ok(json!({
        "ok": true,
        "projectId": entry.id,
        "revision": revision,
        "seats": seats,
        "contracts": contracts,
        "scopeOverlaps": scope_overlaps,
        "commitAttributions": stored_attrs,
        "worktreeCosts": worktree_costs,
        "prCosts": pr_costs,
        "governanceHistory": gov_history,
        "fetchedAt": now,
    }))
}

fn build_fast_project_seats(
    reader: &Reader,
    entry: &RegisteredProject,
    db: Option<&WorkspaceStateDb>,
    all_sessions: &[SessionAttributionInput],
) -> Vec<DerivedWorktreeSeat> {
    let storage_input = build_storage_project_input(reader, entry);
    let mut wt_meta: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut wt_pairs: Vec<(String, String)> = Vec::new();
    for wt in &storage_input.worktrees {
        wt_meta.insert(wt.id.clone(), (wt.name.clone(), wt.branch.clone()));
        wt_pairs.push((wt.id.clone(), wt.path.to_string_lossy().to_string()));
    }
    let contracts = load_project_contract_summaries(reader, &entry.id, &wt_meta);
    let scope_overlaps = helm_governance::detect_contract_scope_overlaps(&contracts);
    let contract_by_wt: HashMap<&str, &helm_governance::TaskContract> = contracts
        .iter()
        .map(|c| (c.worktree_id.as_str(), &c.contract))
        .collect();
    let (agents_by_wt, session_totals_by_wt) = match_worktree_sessions(&wt_pairs, all_sessions);
    let stored_attrs = db
        .and_then(|d| d.list_commit_attributions(&entry.id, None, None).ok())
        .unwrap_or_default();
    let worktree_costs = summarize_worktree_costs(&stored_attrs, &agents_by_wt);
    let (pr_by_branch, checks_by_pr, threads_by_pr) = index_cached_prs(db, &entry.id, None);
    let ledger = helm_governance::load_ledger(&reader.usage_dir, &entry.id);
    let budget_policy = helm_governance::load_budget_policy(&reader.usage_dir, &entry.id);
    let cached_summary = reader
        .projects
        .git_cache
        .lock()
        .ok()
        .and_then(|g| g.get(&entry.id).cloned());
    let now = iso_from_ms(now_ms());

    let mut seats = Vec::new();
    for wt in &storage_input.worktrees {
        let scope_overlap_count = scope_overlaps
            .iter()
            .filter(|w| w.worktree_ids.iter().any(|id| id == &wt.id))
            .count();
        let contract = contract_by_wt.get(wt.id.as_str()).copied();
        let latest_gov = ledger.iter().find(|r| r.worktree_id == wt.id);
        let gov_status = latest_gov.and_then(|r| {
            serde_json::to_value(r.overall_status)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
        });
        let gov_failed = latest_gov
            .map(|r| r.coverage.failed + r.coverage.blocked)
            .unwrap_or(0);
        let breaker = helm_governance::evaluate_circuit_breaker(&ledger, &wt.id, &budget_policy);
        let pr = wt
            .branch
            .as_deref()
            .and_then(|b| pr_by_branch.get(b))
            .cloned();
        let pr_checks = pr
            .as_ref()
            .and_then(|p| checks_by_pr.get(&p.number))
            .cloned()
            .unwrap_or_default();
        let pr_threads = pr
            .as_ref()
            .and_then(|p| threads_by_pr.get(&p.number))
            .cloned()
            .unwrap_or_default();
        let wt_cost = worktree_costs.get(&wt.id);
        let sess_tot = session_totals_by_wt.get(&wt.id);
        let total_tokens = wt_cost
            .map(|c| c.total_tokens)
            .filter(|t| *t > 0)
            .or_else(|| sess_tot.map(|s| s.0))
            .unwrap_or(0);
        let estimated_cost_usd = wt_cost
            .map(|c| c.estimated_cost_usd)
            .filter(|c| *c > 0.0)
            .or_else(|| sess_tot.map(|s| s.1))
            .unwrap_or(0.0);
        let primary_agent = wt_cost
            .and_then(|c| c.primary_agent.clone())
            .or_else(|| sess_tot.and_then(|s| s.2.clone()));
        let active_agents = wt_cost
            .map(|c| c.active_agents.clone())
            .or_else(|| agents_by_wt.get(&wt.id).cloned())
            .unwrap_or_default();
        let wt_git = cached_summary
            .as_ref()
            .and_then(|s| s.per_worktree.get(&wt.id));

        seats.push(derive_worktree_seat(WorktreeDerivationInput {
            project_id: entry.id.clone(),
            project_name: storage_input.project_name.clone(),
            worktree_id: wt.id.clone(),
            worktree_name: wt.name.clone(),
            worktree_path: wt.path.to_string_lossy().to_string(),
            branch: wt.branch.clone(),
            is_main: wt.is_main,
            dirty_count: wt_git.map_or(0, |g| g.dirty_count),
            ahead: wt_git.map_or(0, |g| g.ahead),
            behind: wt_git.map_or(0, |g| g.behind),
            file_conflict_count: wt_git.map_or(0, |g| g.conflict_count),
            scope_overlap_count,
            task_title: contract.map(|c| c.title.clone()),
            allowed_paths: contract.map(|c| c.allowed_paths.clone()).unwrap_or_default(),
            governance_status: gov_status,
            governance_failed_count: gov_failed,
            governance_tripped: breaker.level == helm_governance::BreakerLevel::Tripped,
            pr,
            pr_checks,
            pr_threads,
            primary_agent,
            active_agents,
            total_tokens,
            estimated_cost_usd,
            updated_at: now.clone(),
        }));
    }
    seats
}
