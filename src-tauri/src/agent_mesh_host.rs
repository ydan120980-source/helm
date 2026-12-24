//! Desktop Tauri IPC host for the redesigned Agent Mesh Board, Playbook Library,
//! Native MCP Server connection management, and secondary lightweight terminal helpers.

use super::{main_window_app, project_host, Reader};
use crate::mcp_installer::{
    helm_executable_str, inspect_agent_mcp_statuses, set_agent_mcp_connection,
    update_claude_project_hooks,
};
use helm_agent_mesh::{
    build_cleanup_mcp_directive, build_review_mcp_directive, delete_session, evaluate_scorecard,
    import_playbook_file, list_playbooks, load_all_sessions, load_recent_activities,
    open_agent_terminal, open_or_advance_round, record_activity, refresh_sessions_staleness,
    user_playbooks_dir, OpenReviewInput, ReviewProfile, ScorecardInput, APPLE_MOTION_RUBRIC_MD,
    DOM_AUDIT_PROBE_JS,
};
use helm_governance::collect_worktree_changes;
use project_workspace::display_path;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{Manager, WebviewWindow};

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
        Err(_) => json!({ "ok": false, "error": "MESH_EXEC_FAILED" }),
    }
}

fn is_safe_orphan_cargo_dir(p: &Path) -> bool {
    if !p.is_dir() {
        return false;
    }
    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !name.starts_with("helm-gov-cargo-") {
        return false;
    }
    // Format created by adapters.rs: `helm-gov-cargo-{tag}-{pid}-{stamp}`.
    // Never touch directories owned by our own running process or modified within the last 10 minutes.
    let self_pid = std::process::id().to_string();
    let parts: Vec<&str> = name.split('-').collect();
    if parts.len() >= 5 && parts[parts.len() - 2] == self_pid {
        return false;
    }
    if let Ok(meta) = fs::metadata(p) {
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.elapsed() {
                if age.as_secs() < 600 {
                    return false;
                }
            }
        }
    }
    true
}

fn quick_orphan_cargo_summary() -> (usize, u64) {
    let temp = std::env::temp_dir();
    let Ok(entries) = fs::read_dir(&temp) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if is_safe_orphan_cargo_dir(&p) {
            count += 1;
            let mut stack = vec![p];
            let mut seen = 0usize;
            while let Some(d) = stack.pop() {
                let Ok(rd) = fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    if seen >= 4000 {
                        break;
                    }
                    let ep = e.path();
                    if let Ok(m) = fs::symlink_metadata(&ep) {
                        if m.file_type().is_symlink() {
                            continue;
                        }
                        if m.is_dir() {
                            stack.push(ep);
                        } else if m.is_file() {
                            bytes = bytes.saturating_add(m.len());
                            seen += 1;
                        }
                    }
                }
            }
        }
    }
    (count, bytes)
}

fn parse_profile(raw: Option<&str>) -> ReviewProfile {
    match raw.unwrap_or("frontend").to_ascii_lowercase().as_str() {
        "fast" => ReviewProfile::Fast,
        "backend" => ReviewProfile::Backend,
        "release" => ReviewProfile::Release,
        "custom" => ReviewProfile::Custom,
        _ => ReviewProfile::Frontend,
    }
}

#[tauri::command]
pub(super) async fn mesh_snapshot(
    window: WebviewWindow,
    project_id: Option<String>,
    focus_project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = focus_project_id
            .as_deref()
            .or(project_id.as_deref())
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);

        let mut sessions = load_all_sessions(&reader.usage_dir);
        if let Some(ref pid) = project_id {
            sessions.retain(|s| s.project_id == *pid);
        }
        // Refresh staleness for up to 12 most recent active/signed sessions.
        let mut fps: HashMap<(String, String), (Option<String>, String)> = HashMap::new();
        for s in sessions.iter().take(12) {
            let key = (s.project_id.clone(), s.worktree_id.clone());
            if !fps.contains_key(&key) {
                let p = Path::new(&s.worktree_path);
                if p.is_dir() {
                    let changes = collect_worktree_changes(p, None);
                    fps.insert(key, (changes.head_sha, changes.dirty_fingerprint));
                }
            }
        }
        refresh_sessions_staleness(&mut sessions, &fps);

        let agents = inspect_agent_mcp_statuses(project_root.as_deref());
        let playbooks = list_playbooks(&reader.usage_dir, project_root.as_deref());
        let activities = load_recent_activities(&reader.usage_dir);
        let (orphan_count, orphan_bytes) = quick_orphan_cargo_summary();
        let playbooks_dir = display_path(&user_playbooks_dir(&reader.usage_dir));

        Ok(json!({
            "ok": true,
            "mcpBinary": helm_executable_str(),
            "agents": agents,
            "sessions": sessions,
            "activities": activities.into_iter().take(30).collect::<Vec<_>>(),
            "playbooks": playbooks,
            "playbooksDir": playbooks_dir,
            "orphanCargo": {
                "count": orphan_count,
                "bytes": orphan_bytes
            },
            "visualRubric": {
                "markdown": APPLE_MOTION_RUBRIC_MD,
                "domProbeJs": DOM_AUDIT_PROBE_JS
            }
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_connect_mcp(
    window: WebviewWindow,
    agent: String,
    project_id: Option<String>,
    connect: bool,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        let path = set_agent_mcp_connection(
            &reader.usage_dir,
            &agent,
            project_root.as_deref(),
            connect,
        )?;
        record_activity(
            &reader.usage_dir,
            "desktop",
            &agent,
            if connect { "mcp_connect" } else { "mcp_disconnect" },
            &format!(
                "{} {} 的 Helm MCP 连接",
                if connect { "已接入" } else { "已断开" },
                agent
            ),
            project_id.as_deref(),
            None,
            Some(if connect { "ok" } else { "neutral" }),
        );
        let agents = inspect_agent_mcp_statuses(project_root.as_deref());
        Ok(json!({ "ok": true, "configPath": path, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_connect_hooks(
    window: WebviewWindow,
    agent: String,
    project_id: String,
    connect: bool,
) -> Value {
    run_task(&window, move |reader| {
        if agent != "claude" {
            return Err("HOOK_AGENT_UNSUPPORTED".to_owned());
        }
        let (_pid, _wt, project_root) =
            project_host::resolve_project_worktree_dir(reader, &project_id, None)?;
        let active = update_claude_project_hooks(&reader.usage_dir, &project_root, connect)?;
        record_activity(
            &reader.usage_dir,
            "desktop",
            &agent,
            if active { "hook_connect" } else { "hook_disconnect" },
            &format!(
                "{}项目级实时越界护栏 Hook（PreToolUse / Stop）",
                if active { "已开启" } else { "已关闭" }
            ),
            Some(&project_id),
            None,
            Some(if active { "ok" } else { "neutral" }),
        );
        let agents = inspect_agent_mcp_statuses(Some(&project_root));
        Ok(json!({ "ok": true, "connected": active, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_open_review(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    profile: Option<String>,
    playbook_id: Option<String>,
    title: Option<String>,
    goal: Option<String>,
    session_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let changes = collect_worktree_changes(&wt_path, None);
        let project_name = wt_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&pid)
            .to_owned();
        let session = open_or_advance_round(
            &reader.usage_dir,
            OpenReviewInput {
                project_id: &pid,
                project_name: &project_name,
                worktree_id: &wt_id,
                worktree_path: &display_path(&wt_path),
                branch: changes.branch.as_deref(),
                profile: parse_profile(profile.as_deref()),
                playbook_id: playbook_id.as_deref(),
                title: title.as_deref(),
                goal: goal.as_deref(),
                session_id: session_id.as_deref(),
                subject_sha: changes.head_sha.as_deref(),
                dirty_fingerprint: &changes.dirty_fingerprint,
                actor: "desktop",
            },
        )?;
        let directive = build_review_mcp_directive(&session);
        Ok(json!({ "ok": true, "session": session, "directive": directive }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_delete_review(
    window: WebviewWindow,
    project_id: String,
    session_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_session(&reader.usage_dir, &project_id, &session_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_cleanup_directive(
    window: WebviewWindow,
    project_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, _wt, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, None)?;
        let name = wt_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&pid)
            .to_owned();
        let directive = build_cleanup_mcp_directive(&pid, &name);
        Ok(json!({ "ok": true, "directive": directive }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_clean_orphan_cargo(window: WebviewWindow) -> Value {
    run_task(&window, move |reader| {
        let temp = std::env::temp_dir();
        let Ok(entries) = fs::read_dir(&temp) else {
            return Ok(json!({ "ok": true, "deleted": 0, "freedBytes": 0 }));
        };
        let mut deleted = 0usize;
        let mut freed = 0u64;
        for entry in entries.flatten() {
            let p = entry.path();
            if is_safe_orphan_cargo_dir(&p) {
                let mut sz = 0u64;
                let mut stack = vec![p.clone()];
                while let Some(d) = stack.pop() {
                    if let Ok(rd) = fs::read_dir(&d) {
                        for e in rd.flatten() {
                            let ep = e.path();
                            if let Ok(m) = fs::symlink_metadata(&ep) {
                                if m.file_type().is_symlink() {
                                    continue;
                                }
                                if m.is_dir() {
                                    stack.push(ep);
                                } else if m.is_file() {
                                    sz = sz.saturating_add(m.len());
                                }
                            }
                        }
                    }
                }
                if fs::remove_dir_all(&p).is_ok() {
                    deleted += 1;
                    freed = freed.saturating_add(sz);
                }
            }
        }
        if deleted > 0 {
            record_activity(
                &reader.usage_dir,
                "desktop",
                "helm",
                "clean_orphan_cargo",
                &format!(
                    "已清理 {} 份历史治理编译缓存，释放 {:.1} MiB",
                    deleted,
                    freed as f64 / (1024.0 * 1024.0)
                ),
                None,
                None,
                Some("ok"),
            );
        }
        Ok(json!({ "ok": true, "deleted": deleted, "freedBytes": freed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_import_playbook(
    window: WebviewWindow,
    source_path: String,
) -> Value {
    run_task(&window, move |reader| {
        let entry = import_playbook_file(&reader.usage_dir, Path::new(&source_path))?;
        record_activity(
            &reader.usage_dir,
            "desktop",
            "helm",
            "playbook_import",
            &format!("已导入自定义剧本「{}」（{}）", entry.title, entry.mcp_uri),
            None,
            None,
            Some("ok"),
        );
        let playbooks = list_playbooks(&reader.usage_dir, None);
        Ok(json!({ "ok": true, "playbook": entry, "playbooks": playbooks }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_open_playbooks_dir(window: WebviewWindow) -> Value {
    run_task(&window, move |reader| {
        let dir = user_playbooks_dir(&reader.usage_dir);
        fs::create_dir_all(&dir).map_err(|_| "PLAYBOOK_DIR_FAILED".to_owned())?;
        tauri_plugin_opener::open_path(&dir, None::<&str>)
            .map_err(|_| "DIRECTORY_OPEN_FAILED".to_owned())?;
        Ok(json!({ "ok": true, "path": display_path(&dir) }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_scorecard_evaluate(
    window: WebviewWindow,
    input: ScorecardInput,
) -> Value {
    run_task(&window, move |_reader| {
        let eval = evaluate_scorecard(&input);
        Ok(json!({ "ok": true, "evaluation": eval }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_launch_agent_terminal(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    agent: String,
    resume_session_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, _wt, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let msg = open_agent_terminal(&wt_path, &agent, resume_session_id.as_deref())?;
        record_activity(
            &reader.usage_dir,
            "dispatch",
            &agent,
            "terminal_launch",
            &msg,
            Some(&pid),
            None,
            Some("neutral"),
        );
        Ok(json!({ "ok": true, "message": msg }))
    })
    .await
}
