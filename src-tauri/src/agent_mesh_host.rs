//! Desktop Tauri IPC host for the redesigned Agent Mesh Board, Playbook Library,
//! Native MCP Server connection management, and secondary lightweight terminal helpers.

use super::{main_window_app, project_host, Reader};
use crate::mcp_installer::{
    delete_custom_agent, helm_executable_str, inspect_agent_mcp_statuses,
    reset_agent_path_override, save_agent_path_override, save_custom_agent,
    set_agent_mcp_connection, update_agent_project_hooks,
};
use helm_agent_mesh::{
    build_cleanup_mcp_directive, build_review_mcp_directive, cancel_session, delete_session,
    delete_workspace_item, evaluate_scorecard, import_playbook_file, list_playbooks,
    load_all_sessions, load_all_workspace_items, load_recent_activities, load_style_config,
    load_workspace_items, mesh_data_revision_stamp, open_agent_terminal, open_or_advance_round,
    query_workspace_items, record_activity, refresh_sessions_staleness, reset_style_profile,
    resolve_style_proposal, respond_workspace_decision, set_style_profile, toggle_workspace_step,
    update_workspace_item_status, upsert_workspace_item, user_playbooks_dir, ConfigFormat,
    ConsensusPayload, DecisionPayload, FindingPayload, OpenReviewInput, PlanPayload, ReviewProfile,
    ScorecardInput, StyleProfile, SurfaceBlock, SurfacePageId, SurfaceSlot, TodoPayload,
    UpsertWorkspaceInput, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
    WorkspaceQueryFilter, APPLE_MOTION_RUBRIC_MD, CUSTOM_SURFACE_SCHEMA_MD, DOM_AUDIT_PROBE_JS,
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

        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
        let playbooks = list_playbooks(&reader.usage_dir, project_root.as_deref());
        let activities = load_recent_activities(&reader.usage_dir);
        let (orphan_count, orphan_bytes) = quick_orphan_cargo_summary();
        let playbooks_dir = display_path(&user_playbooks_dir(&reader.usage_dir));
        let workspace_items = match project_id.as_deref() {
            Some(pid) => load_workspace_items(&reader.usage_dir, pid),
            None => load_all_workspace_items(&reader.usage_dir),
        };
        let style_config = load_style_config(&reader.usage_dir);
        let revision = mesh_data_revision_stamp(&reader.usage_dir);

        Ok(json!({
            "ok": true,
            "mcpBinary": helm_executable_str(),
            "agents": agents,
            "sessions": sessions,
            "activities": activities.into_iter().take(30).collect::<Vec<_>>(),
            "playbooks": playbooks,
            "playbooksDir": playbooks_dir,
            "workspaceItems": workspace_items,
            "styleConfig": style_config,
            "revision": revision.to_string(),
            "customSurfaceSchema": CUSTOM_SURFACE_SCHEMA_MD,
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
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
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
        let (_pid, _wt, project_root) =
            project_host::resolve_project_worktree_dir(reader, &project_id, None)?;
        let active =
            update_agent_project_hooks(&reader.usage_dir, &agent, &project_root, connect)?;
        record_activity(
            &reader.usage_dir,
            "desktop",
            &agent,
            if active { "hook_connect" } else { "hook_disconnect" },
            &format!(
                "{} {} 项目级越界护栏 Hook",
                if active { "已开启" } else { "已关闭" },
                agent
            ),
            Some(&project_id),
            None,
            Some(if active { "ok" } else { "neutral" }),
        );
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, Some(&project_root));
        Ok(json!({ "ok": true, "connected": active, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_pick_mcp_config(
    window: WebviewWindow,
    agent: String,
    project_id: Option<String>,
) -> Value {
    use tauri_plugin_dialog::DialogExt;
    let win = window.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        win.dialog()
            .file()
            .set_parent(&win)
            .set_title("指定该工具的 MCP 配置文件")
            .add_filter("配置文件", &["json", "jsonc", "toml", "yaml", "yml"])
            .blocking_pick_file()
    })
    .await
    .ok()
    .flatten();
    let Some(picked) = picked else {
        return json!({ "ok": false, "canceled": true });
    };
    let Ok(path) = picked.into_path() else {
        return json!({ "ok": false, "error": "MCP_CUSTOM_PATH_INVALID" });
    };
    let path_str = display_path(&path);
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        save_agent_path_override(&reader.usage_dir, &agent, &path_str, None)?;
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
        Ok(json!({ "ok": true, "configPath": path_str, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_reset_mcp_config_override(
    window: WebviewWindow,
    agent: String,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        reset_agent_path_override(&reader.usage_dir, &agent)?;
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
        Ok(json!({ "ok": true, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_pick_custom_agent_file(window: WebviewWindow) -> Value {
    use tauri_plugin_dialog::DialogExt;
    let win = window.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        win.dialog()
            .file()
            .set_parent(&win)
            .set_title("选择目标工具的 MCP 配置文件")
            .add_filter("配置文件", &["json", "jsonc", "toml", "yaml", "yml"])
            .blocking_pick_file()
    })
    .await
    .ok()
    .flatten();
    let Some(picked) = picked else {
        return json!({ "ok": false, "canceled": true });
    };
    let Ok(path) = picked.into_path() else {
        return json!({ "ok": false, "error": "MCP_CUSTOM_PATH_INVALID" });
    };
    json!({ "ok": true, "path": display_path(&path) })
}

#[tauri::command]
pub(super) async fn mesh_upsert_custom_agent(
    window: WebviewWindow,
    label: String,
    config_path: String,
    format: ConfigFormat,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        save_custom_agent(&reader.usage_dir, &label, &config_path, format)?;
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
        Ok(json!({ "ok": true, "agents": agents }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_remove_custom_agent(
    window: WebviewWindow,
    agent: String,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        delete_custom_agent(&reader.usage_dir, &agent)?;
        let agents = inspect_agent_mcp_statuses(&reader.usage_dir, project_root.as_deref());
        Ok(json!({ "ok": true, "agents": agents }))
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
pub(super) async fn mesh_cancel_review(
    window: WebviewWindow,
    project_id: String,
    session_id: String,
    reason: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let session = cancel_session(
            &reader.usage_dir,
            &project_id,
            &session_id,
            "desktop",
            reason.as_deref(),
        )?;
        Ok(json!({ "ok": true, "session": session }))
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
pub(super) async fn mesh_import_playbook(window: WebviewWindow) -> Value {
    use tauri_plugin_dialog::DialogExt;
    let win = window.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        win.dialog()
            .file()
            .set_parent(&win)
            .set_title("导入自定义审查规范（Markdown）")
            .add_filter("Markdown 规范", &["md"])
            .blocking_pick_file()
    })
    .await
    .ok()
    .flatten();
    let Some(picked) = picked else {
        return json!({ "ok": false, "canceled": true });
    };
    let Ok(source_path) = picked.into_path() else {
        return json!({ "ok": false, "error": "PLAYBOOK_SOURCE_INVALID" });
    };
    run_task(&window, move |reader| {
        let entry = import_playbook_file(&reader.usage_dir, &source_path)?;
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

#[tauri::command]
pub(super) async fn mesh_revision(window: WebviewWindow) -> Value {
    run_task(&window, move |reader| {
        let rev = mesh_data_revision_stamp(&reader.usage_dir);
        Ok(json!({ "ok": true, "revision": rev.to_string() }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_workspace_list(
    window: WebviewWindow,
    project_id: Option<String>,
    target_page: Option<String>,
    kind: Option<String>,
    include_closed: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let items = query_workspace_items(
            &reader.usage_dir,
            &WorkspaceQueryFilter {
                project_id,
                target_page: target_page.as_deref().and_then(SurfacePageId::parse_loose),
                kind: kind.as_deref().and_then(WorkspaceItemKind::parse_loose),
                include_closed: include_closed.unwrap_or(true),
                only_pending_human: false,
                updated_since: None,
            },
        );
        Ok(json!({ "ok": true, "items": items }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_workspace_upsert(
    window: WebviewWindow,
    project_id: String,
    payload: Value,
) -> Value {
    run_task(&window, move |reader| {
        let trimmed_pid = project_id.trim();
        if trimmed_pid.is_empty() || trimmed_pid.len() > 128 {
            return Err("PROJECT_ID_INVALID".to_owned());
        }
        let (pid, _wt, wt_path) =
            project_host::resolve_project_worktree_dir(reader, trimmed_pid, None)
                .unwrap_or_else(|_| (trimmed_pid.to_owned(), String::new(), PathBuf::new()));
        let project_name = wt_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_owned);
        let parse_opt = |key: &str| -> Result<Option<Value>, String> {
            match payload.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => Ok(Some(v.clone())),
            }
        };
        let finding = parse_opt("finding")?
            .map(|v| serde_json::from_value::<FindingPayload>(v).map_err(|_| "INVALID_PAYLOAD:finding".to_owned()))
            .transpose()?;
        let plan = parse_opt("plan")?
            .map(|v| serde_json::from_value::<PlanPayload>(v).map_err(|_| "INVALID_PAYLOAD:plan".to_owned()))
            .transpose()?;
        let decision = parse_opt("decision")?
            .map(|v| serde_json::from_value::<DecisionPayload>(v).map_err(|_| "INVALID_PAYLOAD:decision".to_owned()))
            .transpose()?;
        let consensus = parse_opt("consensus")?
            .map(|v| serde_json::from_value::<ConsensusPayload>(v).map_err(|_| "INVALID_PAYLOAD:consensus".to_owned()))
            .transpose()?;
        let todo = parse_opt("todo")?
            .map(|v| serde_json::from_value::<TodoPayload>(v).map_err(|_| "INVALID_PAYLOAD:todo".to_owned()))
            .transpose()?;
        let blocks = parse_opt("blocks")?
            .map(|v| serde_json::from_value::<Vec<SurfaceBlock>>(v).map_err(|_| "INVALID_PAYLOAD:blocks".to_owned()))
            .transpose()?
            .unwrap_or_default();
        let item = upsert_workspace_item(
            &reader.usage_dir,
            UpsertWorkspaceInput {
                id: payload.get("id").and_then(Value::as_str).map(str::to_owned),
                project_id: pid,
                project_name,
                worktree_id: payload
                    .get("worktreeId")
                    .or_else(|| payload.get("worktree_id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                target_page: payload
                    .get("targetPage")
                    .or_else(|| payload.get("target_page"))
                    .and_then(Value::as_str)
                    .and_then(SurfacePageId::parse_loose),
                slot: payload
                    .get("slot")
                    .and_then(Value::as_str)
                    .map(|s| SurfaceSlot::parse_loose(Some(s))),
                kind: payload
                    .get("kind")
                    .and_then(Value::as_str)
                    .and_then(WorkspaceItemKind::parse_loose),
                title: payload
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                summary: payload
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                status: WorkspaceItemStatus::parse_loose(
                    payload.get("status").and_then(Value::as_str),
                ),
                priority: payload
                    .get("priority")
                    .and_then(Value::as_str)
                    .map(|p| WorkspacePriority::parse_loose(Some(p))),
                source_agent: payload
                    .get("sourceAgent")
                    .or_else(|| payload.get("source_agent"))
                    .and_then(Value::as_str)
                    .unwrap_or("user")
                    .to_owned(),
                session_ref: payload
                    .get("sessionRef")
                    .or_else(|| payload.get("session_ref"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                tags: payload
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default(),
                pinned: payload.get("pinned").and_then(Value::as_bool),
                order: payload.get("order").and_then(Value::as_i64).map(|n| n as i32),
                finding,
                plan,
                decision,
                consensus,
                todo,
                blocks,
            },
        )?;
        Ok(json!({ "ok": true, "item": item }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_workspace_respond(
    window: WebviewWindow,
    project_id: String,
    item_id: String,
    action: String,
    status: Option<String>,
    chosen_option_id: Option<String>,
    user_note: Option<String>,
    step_id: Option<String>,
    done: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let item = match action.as_str() {
            "decision" => {
                let st = WorkspaceItemStatus::parse_loose(status.as_deref())
                    .unwrap_or(WorkspaceItemStatus::Approved);
                respond_workspace_decision(
                    &reader.usage_dir,
                    &project_id,
                    &item_id,
                    st,
                    chosen_option_id,
                    user_note,
                )?
            }
            "toggle_step" => {
                let sid = step_id.ok_or_else(|| "STEP_ID_REQUIRED".to_owned())?;
                toggle_workspace_step(
                    &reader.usage_dir,
                    &project_id,
                    &item_id,
                    &sid,
                    done.unwrap_or(true),
                )?
            }
            _ => {
                let st = WorkspaceItemStatus::parse_loose(status.as_deref())
                    .unwrap_or(WorkspaceItemStatus::Resolved);
                update_workspace_item_status(&reader.usage_dir, &project_id, &item_id, st, "user")?
            }
        };
        Ok(json!({ "ok": true, "item": item }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_workspace_delete(
    window: WebviewWindow,
    project_id: String,
    item_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_workspace_item(&reader.usage_dir, &project_id, &item_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_style_get(window: WebviewWindow) -> Value {
    run_task(&window, move |reader| {
        let style = load_style_config(&reader.usage_dir);
        Ok(json!({ "ok": true, "styleConfig": style }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_style_set(
    window: WebviewWindow,
    project_id: Option<String>,
    profile: StyleProfile,
) -> Value {
    run_task(&window, move |reader| {
        let style = set_style_profile(&reader.usage_dir, project_id.as_deref(), profile)?;
        Ok(json!({ "ok": true, "styleConfig": style }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_style_reset(
    window: WebviewWindow,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let style = reset_style_profile(&reader.usage_dir, project_id.as_deref())?;
        Ok(json!({ "ok": true, "styleConfig": style }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_style_apply_proposal(
    window: WebviewWindow,
    proposal_id: String,
    apply: bool,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let style = resolve_style_proposal(
            &reader.usage_dir,
            &proposal_id,
            apply,
            project_id.as_deref(),
        )?;
        Ok(json!({ "ok": true, "styleConfig": style }))
    })
    .await
}
