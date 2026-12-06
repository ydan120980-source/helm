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
    self, group_project_candidates, project_id_for_key, project_source_label, read_saved_roots,
    worktree_id_for_path, CleanArtifactItemResult, CleanItemStatus, CreatePrRequest,
    GitInspectOptions, GitState, GithubInspectOptions, SharedCacheInfo, StorageProjectInput,
    StorageWorktreeInput, WorktreeCreateRequest,
};
use usage_engine::store_io::atomic;

#[derive(Clone)]
struct RegisteredProject {
    id: String,
    root: PathBuf,
    main_worktree_path: PathBuf,
    worktrees_by_id: HashMap<String, PathBuf>,
    member_dirs: Vec<PathBuf>,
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
}

impl CachedGitSummary {
    fn from_git_state(g: &GitState, fallback_root: &Path, state_stamp: u64) -> Self {
        let mut worktrees_by_id = HashMap::new();
        let mut worktree_paths = Vec::new();
        let mut dirty_count = 0usize;
        let main_worktree_path = g
            .worktrees
            .first()
            .map(|w| PathBuf::from(&w.path))
            .unwrap_or_else(|| fallback_root.to_path_buf());
        for wt in &g.worktrees {
            worktrees_by_id.insert(wt.id.clone(), PathBuf::from(&wt.path));
            worktree_paths.push(wt.path.clone());
            dirty_count += wt.dirty_files.len();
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
    shared_caches: Mutex<Option<(Instant, Vec<SharedCacheInfo>)>>,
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
        .with_store(|store| {
            let list = store.session_list(&json!({"range": "all"}))?;
            Ok(list
                .sessions
                .into_iter()
                .filter_map(|row| row.cwd.map(|cwd| (cwd, row.end)))
                .collect())
        })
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
                #[cfg(windows)]
                use std::os::windows::process::CommandExt;
                let mut cmd = std::process::Command::new("git");
                cmd.args([
                    "clone",
                    "--progress",
                    &format!("https://github.com/{clean_repo}.git"),
                ])
                .arg(&target)
                .env("GIT_TERMINAL_PROMPT", "0")
                .stdin(std::process::Stdio::null());
                #[cfg(windows)]
                cmd.creation_flags(0x0800_0000);
                let out = cmd
                    .output()
                    .map_err(|_| "PROJECT_GIT_FAILED".to_owned())?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let msg = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Git 克隆失败，请检查网络或仓库访问权限。")
                        .trim()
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
            if guard.len() >= 32 {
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
            tauri_plugin_opener::open_path(&target, None::<&str>)
                .map_err(|_| "OPEN_WITH_LAUNCH_FAILED".to_owned())?;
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
    // Allow opening an existing regular non-sensitive file referenced in the session if cwd is missing or sibling repo
    if let Some(ref base) = cwd_path {
        if let Some(parent) = base.parent().and_then(|p| fs::canonicalize(p).ok()) {
            if canon.starts_with(&parent) {
                return Ok(canon);
            }
        }
    }
    Err("PROJECT_PATH_REJECTED".to_owned())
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
        let payload = json!({ "ok": true, "git": git });
        if let Ok(mut guard) = reader.projects.git_state_cache.lock() {
            if guard.len() >= 64 {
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
        let github = project_workspace::inspect_project_github(&entry.root, &opts);
        Ok(json!({ "ok": true, "github": github }))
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
        let storage = project_workspace::inspect_projects_storage_with_caches(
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
            results.push(project_workspace::clean_artifact_target(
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
