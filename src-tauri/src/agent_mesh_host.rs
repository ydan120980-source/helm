//! Desktop Tauri IPC host for the redesigned Agent Mesh Board, Playbook Library,
//! Native MCP Server connection management, and secondary lightweight terminal helpers.

use super::{main_window_app, project_host, Reader};
use crate::mcp_installer::{
    cli_shim_status, delete_custom_agent, helm_executable_str, inspect_agent_mcp_statuses,
    inspect_skill_sync_targets, inspect_skill_sync_targets_for_agents, install_local_cli_shim,
    reset_agent_path_override, save_agent_path_override, save_custom_agent,
    set_agent_mcp_connection, sync_skills_to_target, update_agent_project_hooks,
};
use crate::preview_bridge::{prepare_compare_bridge, probe_loopback_http_perf};
use crate::view_resolver::{build_project_handoff_bundle, resolve_custom_view};
use helm_agent_mesh::{
    ack_health_signal, add_lesson, build_cleanup_mcp_directive, build_perf_evidence_cards,
    build_review_mcp_directive, builtin_skills, cancel_session, confirm_custom_view,
    delete_compare_session, delete_custom_view, delete_lesson, delete_perf_autopsy,
    delete_session, delete_workspace_item, discover_project_view_templates,
    dispatch_perf_evidence_to_agent, evaluate_scorecard, get_custom_view, import_playbook_file,
    import_project_view_template, list_health_signals, list_playbooks, load_all_sessions,
    load_all_workspace_items, load_compare_sessions, load_custom_views, load_lessons,
    load_perf_autopsies, load_recent_activities, load_style_config, load_workspace_items,
    mesh_data_revision_stamp, open_agent_terminal, open_or_advance_round,
    promote_finding_to_lesson, query_workspace_items, record_activity, record_health_signal,
    record_perf_autopsy, refresh_sessions_staleness, reset_style_profile, resolve_style_proposal,
    respond_workspace_decision, set_custom_view_pin, set_style_profile, submit_visual_annotation,
    toggle_workspace_step, update_workspace_item_status, upsert_compare_session,
    upsert_workspace_item, user_playbooks_dir, AddLessonInput, CompareLayoutMode,
    CompareViewportPreset, ConfigFormat, ConsensusPayload, DecisionPayload, FindingPayload,
    HandoffSections, HealthSignalInput, LessonCategory, LessonScope, OpenReviewInput, PerfDomain,
    PerfPhase, PerfProvenance, PlanPayload, RecordPerfAutopsyInput, ReviewProfile, ScorecardInput,
    SignalCategory, SignalSeverity, StyleProfile, SurfaceBlock, SurfacePageId, SurfaceSlot,
    TodoPayload, UpsertCompareSessionInput, UpsertWorkspaceInput, VisualAnnotationInput,
    WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority, WorkspaceQueryFilter,
    APPLE_MOTION_RUBRIC_MD, CUSTOM_SURFACE_SCHEMA_MD, DOM_AUDIT_PROBE_JS,
};
use helm_governance::{
    collect_worktree_changes, load_visual_gate_policy, run_builtin_ui_visual_audit_with_policy,
    save_visual_gate_policy, VisualGateMode, VisualGatePolicy, VISUAL_REDLINE_RULES,
};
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
        let skill_targets =
            inspect_skill_sync_targets_for_agents(&reader.usage_dir, project_root.as_deref(), &agents);
        let skills_meta: Vec<Value> = builtin_skills()
            .into_iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "title": s.title,
                    "summary": s.summary,
                    "mcpUri": s.mcp_uri,
                    "sha256": s.sha256
                })
            })
            .collect();
        let cli_shim = cli_shim_status();
        let playbooks = list_playbooks(&reader.usage_dir, project_root.as_deref());
        let activities = load_recent_activities(&reader.usage_dir);
        let (orphan_count, orphan_bytes) = quick_orphan_cargo_summary();
        let playbooks_dir = display_path(&user_playbooks_dir(&reader.usage_dir));
        let workspace_items = match project_id.as_deref() {
            Some(pid) => load_workspace_items(&reader.usage_dir, pid),
            None => load_all_workspace_items(&reader.usage_dir),
        };
        let active_pid = focus_project_id.as_deref().or(project_id.as_deref());
        let raw_views = load_custom_views(&reader.usage_dir, project_id.as_deref());
        let custom_views: Vec<_> = raw_views
            .iter()
            .map(|v| {
                let v_root = v
                    .project_id
                    .as_deref()
                    .and_then(|pid| {
                        project_host::resolve_project_worktree_dir(reader, pid, None).ok()
                    })
                    .map(|(_, _, p)| p)
                    .or_else(|| project_root.clone());
                resolve_custom_view(&reader.usage_dir, v, active_pid, v_root.as_deref())
            })
            .collect();
        let project_view_templates = match (active_pid, project_root.as_deref()) {
            (Some(pid), Some(root)) => discover_project_view_templates(root, pid, &raw_views),
            _ => Vec::new(),
        };
        let lessons = load_lessons(&reader.usage_dir, project_id.as_deref(), None);
        let compare_sessions = load_compare_sessions(&reader.usage_dir, project_id.as_deref());
        let perf_runs = load_perf_autopsies(&reader.usage_dir, project_id.as_deref());
        let perf_evidence_cards = build_perf_evidence_cards(&perf_runs);
        let visual_gate_policy = active_pid
            .map(|pid| load_visual_gate_policy(&reader.usage_dir, pid))
            .unwrap_or_default();
        let context_health = usage_engine::context_health::inspect_context_health(
            &reader.usage_dir,
            &usage_engine::context_health::ContextHealthFilter {
                cwd_prefix: project_id
                    .as_deref()
                    .and_then(|_| project_root.as_deref().map(display_path)),
                hours: Some(24),
                limit: Some(25),
                ..Default::default()
            },
        );
        let style_config = load_style_config(&reader.usage_dir);
        let revision = mesh_data_revision_stamp(&reader.usage_dir);

        Ok(json!({
            "ok": true,
            "mcpBinary": helm_executable_str(),
            "agents": agents,
            "builtinSkills": skills_meta,
            "skillTargets": skill_targets,
            "cliShim": cli_shim,
            "sessions": sessions,
            "activities": activities.into_iter().take(30).collect::<Vec<_>>(),
            "playbooks": playbooks,
            "playbooksDir": playbooks_dir,
            "workspaceItems": workspace_items,
            "customViews": custom_views,
            "projectViewTemplates": project_view_templates,
            "lessons": lessons,
            "compareSessions": compare_sessions,
            "perfRuns": perf_runs,
            "perfEvidenceCards": perf_evidence_cards,
            "visualGatePolicy": visual_gate_policy,
            "visualGateRules": VISUAL_REDLINE_RULES,
            "contextHealth": context_health,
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

#[tauri::command]
pub(super) async fn mesh_sync_skills(
    window: WebviewWindow,
    target_id: String,
    project_id: Option<String>,
    force_overwrite: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let project_root: Option<PathBuf> = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        let report = sync_skills_to_target(
            &reader.usage_dir,
            project_root.as_deref(),
            &target_id,
            force_overwrite.unwrap_or(false),
        )?;
        let targets = inspect_skill_sync_targets(&reader.usage_dir, project_root.as_deref());
        record_activity(
            &reader.usage_dir,
            "ui",
            "helm",
            "skills_sync",
            &format!(
                "已同步官方技能包至 {}（写入 {}，跳过本地修改 {}）",
                report.target_id,
                report.written.len(),
                report.skipped_modified.len()
            ),
            project_id.as_deref(),
            None,
            Some("ok"),
        );
        Ok(json!({
            "ok": true,
            "report": report,
            "skillTargets": targets
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_install_cli_shim(window: WebviewWindow) -> Value {
    run_task(&window, move |_reader| {
        let shim = install_local_cli_shim()?;
        Ok(json!({
            "ok": true,
            "cliShim": shim
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_view_resolve(
    window: WebviewWindow,
    view_id: String,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let view = get_custom_view(&reader.usage_dir, &view_id)
            .ok_or_else(|| format!("VIEW_NOT_FOUND:{view_id}"))?;
        let eff_pid = view.project_id.as_deref().or(project_id.as_deref());
        let root = eff_pid
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| p);
        let resolved = resolve_custom_view(&reader.usage_dir, &view, eff_pid, root.as_deref());
        Ok(json!({ "ok": true, "resolved": resolved }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_view_confirm(
    window: WebviewWindow,
    view_id: String,
    pin: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let view = confirm_custom_view(&reader.usage_dir, &view_id, pin)?;
        Ok(json!({ "ok": true, "view": view }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_view_pin(
    window: WebviewWindow,
    view_id: String,
    pinned: bool,
) -> Value {
    run_task(&window, move |reader| {
        let view = set_custom_view_pin(&reader.usage_dir, &view_id, pinned)?;
        Ok(json!({ "ok": true, "view": view }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_view_delete(window: WebviewWindow, view_id: String) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_custom_view(&reader.usage_dir, &view_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_view_import_template(
    window: WebviewWindow,
    project_id: String,
    template_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let (_, _, root) = project_host::resolve_project_worktree_dir(reader, &project_id, None)?;
        let view = import_project_view_template(&reader.usage_dir, &root, &project_id, &template_id)?;
        let resolved = resolve_custom_view(&reader.usage_dir, &view, Some(&project_id), Some(&root));
        Ok(json!({ "ok": true, "resolved": resolved }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_context_health(
    window: WebviewWindow,
    project_id: Option<String>,
    agent: Option<String>,
    hours: Option<u64>,
) -> Value {
    run_task(&window, move |reader| {
        let cwd_prefix = project_id
            .as_deref()
            .and_then(|pid| project_host::resolve_project_worktree_dir(reader, pid, None).ok())
            .map(|(_, _, p)| display_path(&p));
        let summary = usage_engine::context_health::inspect_context_health(
            &reader.usage_dir,
            &usage_engine::context_health::ContextHealthFilter {
                cwd_prefix,
                agent,
                hours,
                limit: Some(40),
                ..Default::default()
            },
        );
        Ok(json!({ "ok": true, "summary": summary }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_session_bloat(window: WebviewWindow, session_key: String) -> Value {
    run_task(&window, move |reader| {
        let report =
            usage_engine::context_health::inspect_session_bloat(&reader.usage_dir, &session_key, None)?;
        Ok(json!({ "ok": true, "report": report }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_handoff_build(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    session_key: Option<String>,
    target_agent: Option<String>,
    sections: Option<HandoffSections>,
    write_file: Option<bool>,
    markdown_override: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (name, wt_id, wt_dir) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let bundle = build_project_handoff_bundle(
            &reader.usage_dir,
            &project_id,
            &name,
            &wt_id,
            &wt_dir,
            session_key.as_deref(),
            target_agent.as_deref(),
            sections,
            write_file.unwrap_or(false),
            markdown_override.as_deref(),
        )?;
        record_activity(
            &reader.usage_dir,
            "ui",
            "helm",
            "handoff_build",
            &format!("已生成交接包（{}，约 {} 字）", name, bundle.char_count),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "bundle": bundle }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_lesson_add(
    window: WebviewWindow,
    project_id: Option<String>,
    scope: Option<String>,
    category: String,
    trigger_paths: Option<Vec<String>>,
    symptom: String,
    rule: String,
    source_agent: Option<String>,
    source_session: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let parsed_scope = scope.as_deref().map(LessonScope::parse_loose);
        let entry = add_lesson(
            &reader.usage_dir,
            AddLessonInput {
                scope: parsed_scope,
                project_id: if parsed_scope == Some(LessonScope::Global) {
                    None
                } else {
                    project_id
                },
                category: Some(LessonCategory::parse_loose(&category)),
                trigger_paths: trigger_paths.unwrap_or_default(),
                symptom,
                rule,
                source_agent: source_agent.or_else(|| Some("user".to_owned())),
                source_session,
                ..Default::default()
            },
        )?;
        Ok(json!({ "ok": true, "lesson": entry }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_lesson_delete(window: WebviewWindow, lesson_id: String) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_lesson(&reader.usage_dir, &lesson_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

// =========================================================================
// Phase 2: Visual Redline Hard Gate & Experience Compare Studio IPC
// =========================================================================

#[tauri::command]
pub(super) async fn mesh_visual_gate_get(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    scan: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let policy = load_visual_gate_policy(&reader.usage_dir, &project_id);
        let scan_res = if scan.unwrap_or(true) {
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())
                .ok()
                .map(|(_, _, dir)| {
                    let changes = collect_worktree_changes(&dir, None);
                    run_builtin_ui_visual_audit_with_policy(&dir, &changes, &policy)
                })
        } else {
            None
        };
        Ok(json!({
            "ok": true,
            "policy": policy,
            "rules": VISUAL_REDLINE_RULES,
            "scan": scan_res
        }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_visual_gate_set(
    window: WebviewWindow,
    project_id: String,
    mode: Option<String>,
    stop_hook_enabled: Option<bool>,
    auto_record_lesson: Option<bool>,
    disabled_rules: Option<Vec<String>>,
    ignore_paths: Option<Vec<String>>,
) -> Value {
    run_task(&window, move |reader| {
        let mut policy = load_visual_gate_policy(&reader.usage_dir, &project_id);
        if let Some(m) = mode.as_deref().and_then(|s| VisualGateMode::parse_loose(Some(s))) {
            policy.mode = m;
        }
        if let Some(v) = stop_hook_enabled {
            policy.stop_hook_enabled = v;
        }
        if let Some(v) = auto_record_lesson {
            policy.auto_record_lesson = v;
        }
        if let Some(r) = disabled_rules {
            policy.disabled_rules = r;
        }
        if let Some(p) = ignore_paths {
            policy.ignore_paths = p;
        }
        let saved: VisualGatePolicy = save_visual_gate_policy(&reader.usage_dir, &project_id, policy)?;
        record_activity(
            &reader.usage_dir,
            "ui",
            "helm",
            "visual_gate_set",
            &format!("切换视觉红线门禁模式：{}", saved.mode.as_str()),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "policy": saved }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_compare_list(window: WebviewWindow, project_id: Option<String>) -> Value {
    run_task(&window, move |reader| {
        let sessions = load_compare_sessions(&reader.usage_dir, project_id.as_deref());
        Ok(json!({ "ok": true, "sessions": sessions }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_compare_upsert(
    window: WebviewWindow,
    id: Option<String>,
    project_id: String,
    title: Option<String>,
    before_label: Option<String>,
    after_label: Option<String>,
    before_url: Option<String>,
    after_url: Option<String>,
    viewport_preset: Option<String>,
    layout_mode: Option<String>,
    playback_rate: Option<f64>,
    sync_scroll: Option<bool>,
    sync_click: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let vp = viewport_preset.as_deref().and_then(|s| match s {
            "desktop1440" | "desktop_1440" => Some(CompareViewportPreset::Desktop1440),
            "laptop1280" | "laptop_1280" => Some(CompareViewportPreset::Laptop1280),
            "mobile390" | "mobile_390" => Some(CompareViewportPreset::Mobile390),
            "fluid" => Some(CompareViewportPreset::Fluid),
            _ => None,
        });
        let lm = layout_mode.as_deref().and_then(|s| match s {
            "split" => Some(CompareLayoutMode::Split),
            "curtain" => Some(CompareLayoutMode::Curtain),
            "single" => Some(CompareLayoutMode::Single),
            _ => None,
        });
        let session = upsert_compare_session(
            &reader.usage_dir,
            UpsertCompareSessionInput {
                id,
                project_id,
                title,
                before_label,
                after_label,
                before_url,
                after_url,
                viewport_preset: vp,
                layout_mode: lm,
                playback_rate,
                sync_scroll,
                sync_click,
                source_agent: Some("user".to_owned()),
            },
        )?;
        Ok(json!({ "ok": true, "session": session }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_compare_delete(window: WebviewWindow, session_id: String) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_compare_session(&reader.usage_dir, &session_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_compare_bridge_prepare(
    window: WebviewWindow,
    before_url: Option<String>,
    after_url: Option<String>,
) -> Value {
    run_task(&window, move |_reader| {
        let prepared = prepare_compare_bridge(before_url.as_deref(), after_url.as_deref())?;
        Ok(json!({ "ok": true, "bridge": prepared }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_visual_annotate(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    session_id: Option<String>,
    side: Option<String>,
    title: Option<String>,
    note: String,
    expected: Option<String>,
    category: Option<String>,
    selector: Option<String>,
    component_stack: Option<Vec<String>>,
    viewport: Option<String>,
    before_after_ref: Option<String>,
    animation_timestamp_ms: Option<u64>,
    playback_rate: Option<f64>,
    computed_summary: Option<String>,
    record_lesson: Option<bool>,
    lesson_rule: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let res = submit_visual_annotation(
            &reader.usage_dir,
            VisualAnnotationInput {
                project_id: project_id.clone(),
                worktree_id,
                session_id,
                side,
                title,
                note,
                expected,
                category,
                selector,
                component_stack: component_stack.unwrap_or_default(),
                viewport,
                before_after_ref,
                animation_timestamp_ms,
                playback_rate,
                computed_summary,
                record_lesson: record_lesson.unwrap_or(false),
                lesson_rule,
                source_agent: Some("compare-studio".to_owned()),
            },
        )?;
        record_activity(
            &reader.usage_dir,
            "ui",
            "compare-studio",
            "visual_annotate",
            &format!("提交视觉点选批注：{}", res.finding.title),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "result": res }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_finding_promote_lesson(
    window: WebviewWindow,
    project_id: String,
    item_id: String,
    category: Option<String>,
    rule: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let cat = category.as_deref().map(LessonCategory::parse_loose);
        let (finding, lesson) =
            promote_finding_to_lesson(&reader.usage_dir, &project_id, &item_id, cat, rule.as_deref())?;
        record_activity(
            &reader.usage_dir,
            "ui",
            "helm",
            "finding_promote_lesson",
            &format!("已将视觉/审查驳回记入错题本：{}", lesson.rule),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "finding": finding, "lesson": lesson }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_perf_list(
    window: WebviewWindow,
    project_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let runs = load_perf_autopsies(&reader.usage_dir, project_id.as_deref());
        let evidence_cards = build_perf_evidence_cards(&runs);
        Ok(json!({ "ok": true, "runs": runs, "evidenceCards": evidence_cards }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_perf_record(
    window: WebviewWindow,
    input: Value,
) -> Value {
    run_task(&window, move |reader| {
        let parsed: RecordPerfAutopsyInput = serde_json::from_value(input)
            .map_err(|e| format!("INVALID_PERF_AUTOPSY:{e}"))?;
        let run = record_perf_autopsy(&reader.usage_dir, parsed)?;
        let all_runs = load_perf_autopsies(&reader.usage_dir, Some(&run.project_id));
        let evidence_cards = build_perf_evidence_cards(&all_runs);
        record_activity(
            &reader.usage_dir,
            "ui",
            "perf-autopsy",
            "perf_autopsy_record",
            &format!("记录性能验尸样本：{}", run.title),
            Some(&run.project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "run": run, "evidenceCards": evidence_cards }))
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(super) async fn mesh_perf_probe_http(
    window: WebviewWindow,
    project_id: String,
    url: String,
    runs: Option<u32>,
    phase: Option<String>,
    group_key: Option<String>,
    title: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let parsed_phase = phase
            .as_deref()
            .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                "before" => Some(PerfPhase::Before),
                "after" => Some(PerfPhase::After),
                "baseline" => Some(PerfPhase::Baseline),
                "spot" => Some(PerfPhase::Spot),
                _ => None,
            })
            .unwrap_or(PerfPhase::After);
        let (backend_metrics, hotspots) = probe_loopback_http_perf(&url, runs.unwrap_or(10))?;
        let run = record_perf_autopsy(
            &reader.usage_dir,
            RecordPerfAutopsyInput {
                project_id: project_id.clone(),
                group_key,
                title: title.or_else(|| Some(format!("本地接口实测 · {url}"))),
                domain: Some(PerfDomain::Backend),
                phase: Some(parsed_phase),
                provenance: Some(PerfProvenance::Measured),
                source_agent: Some("helm-probe".to_owned()),
                url_or_command: Some(url.clone()),
                backend: Some(backend_metrics),
                hotspots,
                ..Default::default()
            },
        )?;
        let all_runs = load_perf_autopsies(&reader.usage_dir, Some(&project_id));
        let evidence_cards = build_perf_evidence_cards(&all_runs);
        record_activity(
            &reader.usage_dir,
            "ui",
            "helm-probe",
            "perf_autopsy_probe",
            &format!("完成本地环回接口压测：{}", run.title),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "run": run, "evidenceCards": evidence_cards }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_perf_delete(
    window: WebviewWindow,
    run_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let removed = delete_perf_autopsy(&reader.usage_dir, &run_id)?;
        Ok(json!({ "ok": true, "removed": removed }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_perf_dispatch_finding(
    window: WebviewWindow,
    project_id: String,
    group_key: String,
    record_lesson: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let res = dispatch_perf_evidence_to_agent(
            &reader.usage_dir,
            &project_id,
            &group_key,
            record_lesson.unwrap_or(false),
        )?;
        record_activity(
            &reader.usage_dir,
            "ui",
            "perf-autopsy",
            "perf_dispatch_finding",
            &format!("派发性能验尸整改单：{}", res.finding.title),
            Some(&project_id),
            None,
            Some("ok"),
        );
        Ok(json!({ "ok": true, "result": res }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_signals_list(
    window: WebviewWindow,
    project_id: Option<String>,
    include_resolved: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        crate::mcp_server::refresh_observed_health_signals(&reader.usage_dir);
        let (revision, signals) = list_health_signals(
            &reader.usage_dir,
            include_resolved.unwrap_or(false),
            project_id.as_deref(),
        );
        let unread_count = signals.iter().filter(|s| !s.resolved && !s.acked).count();
        Ok(json!({
            "ok": true,
            "revision": revision,
            "unreadCount": unread_count,
            "signals": signals
        }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_signals_ack(
    window: WebviewWindow,
    signal_id: String,
    acked: Option<bool>,
    resolved: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let updated = ack_health_signal(
            &reader.usage_dir,
            &signal_id,
            acked.or(Some(true)),
            resolved,
        )?;
        Ok(json!({ "ok": true, "signal": updated }))
    })
    .await
}

#[tauri::command]
pub(super) async fn mesh_report_ui_fault(
    window: WebviewWindow,
    dedupe_key: String,
    title: String,
    summary: String,
    severity: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let sev = match severity.as_deref() {
            Some("p0") => SignalSeverity::P0,
            Some("p2") => SignalSeverity::P2,
            _ => SignalSeverity::P1,
        };
        let (signal, revision) = record_health_signal(
            &reader.usage_dir,
            HealthSignalInput {
                dedupe_key: format!("ui_fault:{}", dedupe_key.trim()),
                category: SignalCategory::AppFault,
                severity: sev,
                title,
                summary,
                source: "ui_runtime".to_owned(),
                project_id: None,
                suggested_action: Some("调用 helm_signals_list 查看前端未捕获异常堆栈并提醒用户".to_owned()),
            },
        )?;
        Ok(json!({ "ok": true, "signal": signal, "revision": revision }))
    })
    .await
}
