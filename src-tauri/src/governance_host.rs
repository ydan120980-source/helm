use super::{main_window_app, project_host, Reader, MAIN};
use helm_governance::{
    approve_violation, build_contract, clear_contract, collect_worktree_changes,
    compute_file_fingerprint, delete_custom_check_rule, detect_repo_profile, init_review_md,
    is_workspace_trusted, load_contract, reset_circuit_breaker, resolve_agent_check_report,
    revert_tracked_file, revoke_approval, save_budget_policy, save_contract,
    save_policy_effective, set_custom_check_rule_trust, set_tool_ignored, set_workspace_trusted,
    sync_hooks, BreakerLevel, GateTier, GovernanceBudgetPolicy, GovernanceProgressEvent,
    ProtectedPathsPolicy, TaskContractInput, ViolationReason,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use tauri::{Emitter, Manager, WebviewWindow};
use tauri_plugin_notification::NotificationExt;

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
        Err(_) => json!({ "ok": false, "error": "GOVERNANCE_EXEC_FAILED" }),
    }
}

#[tauri::command]
pub(super) async fn governance_state(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_run(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    tier: Option<GateTier>,
) -> Value {
    let app_for_notice = main_window_app(&window).ok();
    let app_for_events = app_for_notice.clone();
    let result = run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let chosen_tier = tier.unwrap_or(GateTier::Quick);
        struct DoneEmitter {
            app: Option<tauri::AppHandle>,
            pid: String,
            wt_id: String,
            tier: GateTier,
        }
        impl Drop for DoneEmitter {
            fn drop(&mut self) {
                if let Some(ref app) = self.app {
                    let _ = app.emit_to(
                        MAIN,
                        "governance:done",
                        json!({
                            "projectId": self.pid,
                            "worktreeId": self.wt_id,
                            "tier": self.tier,
                        }),
                    );
                }
            }
        }
        let _done_guard = DoneEmitter {
            app: app_for_events.clone(),
            pid: pid.clone(),
            wt_id: wt_id.clone(),
            tier: chosen_tier,
        };
        let (run, doctor) = reader.governance.run_gates_with_progress(
            &reader.usage_dir,
            &pid,
            &wt_id,
            &wt_path,
            chosen_tier,
            &|ev: GovernanceProgressEvent| {
                if let Some(ref app) = app_for_events {
                    let _ = app.emit_to(MAIN, "governance:progress", &ev);
                }
            },
        )?;
        project_host::record_governance_event(reader, &run);
        let state = reader.governance.inspect_state_with_doctor(
            &reader.usage_dir,
            &pid,
            &wt_id,
            &wt_path,
            doctor,
        );
        let tripped_body = (state.circuit_breaker.level == BreakerLevel::Tripped)
            .then(|| state.circuit_breaker.message.clone());
        Ok(json!({ "ok": true, "run": run, "state": state, "trippedNotice": tripped_body }))
    })
    .await;

    if let (Some(app), Some(body)) = (
        app_for_notice,
        result.get("trippedNotice").and_then(Value::as_str),
    ) {
        let _ = app
            .notification()
            .builder()
            .title("Helm 治理重试熔断提醒")
            .body(body)
            .show();
    }
    result
}

#[tauri::command]
pub(super) async fn governance_cancel(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, _wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let canceled = reader.governance.cancel_worktree(&pid, &wt_id);
        Ok(json!({ "ok": true, "canceled": canceled }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_save_contract(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    input: TaskContractInput,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let existing = load_contract(&reader.usage_dir, &pid, &wt_id);
        let changes = collect_worktree_changes(&wt_path, None);
        let contract = build_contract(input, existing.as_ref(), changes.head_sha)?;
        save_contract(&reader.usage_dir, &pid, &wt_id, &contract)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "contract": contract, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_clear_contract(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        clear_contract(&reader.usage_dir, &pid, &wt_id)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_save_policy(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    policy: ProtectedPathsPolicy,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let saved = save_policy_effective(&reader.usage_dir, &pid, &wt_path, policy)?;
        project_host::invalidate_overview_cache(reader, &pid);
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "policy": saved, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_set_trust(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    trusted: bool,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let now_trusted = set_workspace_trusted(&reader.usage_dir, &pid, &wt_path, trusted)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "trusted": now_trusted, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_init_review(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    overwrite: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let profile = detect_repo_profile(&wt_path);
        let result = init_review_md(&wt_path, &profile.stacks, overwrite.unwrap_or(false))?;
        if result.created {
            project_host::invalidate_overview_cache(reader, &pid);
        }
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "result": result, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_sync_hooks(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    overwrite: Option<bool>,
    run_install: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let do_install = run_install.unwrap_or(true);
        if do_install && !is_workspace_trusted(&reader.usage_dir, &pid, &wt_path) {
            return Err("GOVERNANCE_WORKSPACE_UNTRUSTED".to_owned());
        }
        let result = sync_hooks(
            &reader.usage_dir,
            &pid,
            &wt_path,
            overwrite.unwrap_or(false),
            do_install,
        )?;
        if result.wrote_config {
            project_host::invalidate_overview_cache(reader, &pid);
        }
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "result": result, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_reset_breaker(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let budget = reset_circuit_breaker(&reader.usage_dir, &pid)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "budget": budget, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_save_budget(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    budget: GovernanceBudgetPolicy,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let saved = save_budget_policy(&reader.usage_dir, &pid, budget)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "budget": saved, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_approve_violation(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    path: String,
    reason: ViolationReason,
    note: Option<String>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let changes = collect_worktree_changes(&wt_path, None);
        let approval = approve_violation(
            &reader.usage_dir,
            &pid,
            &wt_id,
            &wt_path,
            &path,
            reason,
            note.as_deref(),
            changes.head_sha.clone(),
        )?;
        project_host::record_governance_action_event(
            reader,
            &pid,
            &wt_id,
            changes.branch.as_deref(),
            "gate_approve",
            "good",
            &format!("已人工批准放行：{}", approval.path),
            &format!(
                "内容哈希 {} · {}",
                &approval.content_sha256[..approval.content_sha256.len().min(8)],
                approval.note
            ),
            &format!("gov:approve:{}", approval.id),
        );
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "approval": approval, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_revoke_approval(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    approval_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let removed = revoke_approval(&reader.usage_dir, &pid, &wt_id, &wt_path, &approval_id)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        if removed {
            project_host::record_governance_action_event(
                reader,
                &pid,
                &wt_id,
                state.branch.as_deref(),
                "gate_revoke",
                "warn",
                "已撤销单文件人工放行",
                &format!("批准编号 {approval_id} 已撤销并恢复严格拦截"),
                &format!("gov:revoke:{approval_id}"),
            );
        }
        Ok(json!({ "ok": true, "removed": removed, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_revert_file(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    path: String,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let result = revert_tracked_file(&wt_path, &path)?;
        project_host::invalidate_overview_cache(reader, &pid);
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        project_host::record_governance_action_event(
            reader,
            &pid,
            &wt_id,
            state.branch.as_deref(),
            "gate_revert",
            "neutral",
            &format!("已还原文件到 HEAD：{}", result.path),
            &result.message,
            &format!("gov:revert:{}:{}", result.path, state.dirty_fingerprint),
        );
        Ok(json!({ "ok": true, "result": result, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_run_check(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    check_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let run = reader
            .governance
            .run_single_check(&reader.usage_dir, &pid, &wt_id, &wt_path, &check_id)?;
        project_host::record_governance_event(reader, &run);
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "run": run, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_set_tool_ignored(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    tool_id: String,
    ignored: bool,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let ignored_tools = set_tool_ignored(&reader.usage_dir, &pid, &tool_id, ignored)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "ignoredTools": ignored_tools, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_trace_files(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    paths: Vec<String>,
) -> Value {
    let app = match main_window_app(&window) {
        Ok(app) => app,
        Err(_) => return json!({ "ok": false, "error": "IPC_SENDER_REJECTED" }),
    };

    let clean_paths: Vec<String> = paths
        .into_iter()
        .map(|p| p.trim().replace('\\', "/"))
        .filter(|p| !p.is_empty())
        .take(30)
        .collect();
    if clean_paths.is_empty() {
        return json!({ "ok": true, "files": {}, "scanned": 0, "total": 0 });
    }

    let app_clone = app.clone();
    let prep = tauri::async_runtime::spawn_blocking(move || {
        let reader = app_clone.state::<Reader>();
        let (_pid, _wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(&reader, &project_id, worktree_id.as_deref())?;
        let wt_display = project_workspace::display_path(&wt_path);
        let mut meta_by_path: HashMap<String, Value> = HashMap::new();
        for rel in &clean_paths {
            let fp = compute_file_fingerprint(&wt_path, rel).ok();
            meta_by_path.insert(
                rel.clone(),
                json!({
                    "path": rel,
                    "modifiedAt": fp.as_ref().and_then(|f| f.modified_at.clone()),
                    "exists": fp.as_ref().is_some_and(|f| f.exists),
                    "contentSha256": fp.as_ref().map(|f| f.content_sha256.clone()),
                }),
            );
        }
        let scan = reader.with_store(|store| {
            Ok::<_, String>(store.transcript_file_provenance(&wt_display, clean_paths.clone()))
        })?;
        Ok::<_, String>((scan, meta_by_path))
    })
    .await;

    let (scan, mut meta_by_path) = match prep {
        Ok(Ok(pair)) => pair,
        Ok(Err(code)) => return json!({ "ok": false, "error": code }),
        Err(_) => return json!({ "ok": false, "error": "GOVERNANCE_TRACE_FAILED" }),
    };

    let trace_res = scan.read(&app.state::<Reader>().tasks).await;
    let mut hits_by_path: HashMap<String, Vec<Value>> = HashMap::new();
    let mut scanned = 0u64;
    let mut total = 0u64;
    if let Ok(val) = trace_res {
        scanned = val.get("scanned").and_then(Value::as_u64).unwrap_or(0);
        total = val.get("total").and_then(Value::as_u64).unwrap_or(0);
        if let Some(arr) = val.get("hits").and_then(Value::as_array) {
            for item in arr {
                if let Some(p) = item.get("path").and_then(Value::as_str) {
                    hits_by_path.entry(p.to_owned()).or_default().push(item.clone());
                }
            }
        }
    }

    let mut files_map = serde_json::Map::new();
    for (rel, mut meta) in meta_by_path.drain() {
        let mut hits = hits_by_path.remove(&rel).unwrap_or_default();
        // Keep newest edit first (by step timestamp or sessionEnd).
        hits.sort_by(|a, b| {
            let ta = a
                .get("at")
                .and_then(Value::as_str)
                .or_else(|| a.get("sessionEnd").and_then(Value::as_str))
                .unwrap_or("");
            let tb = b
                .get("at")
                .and_then(Value::as_str)
                .or_else(|| b.get("sessionEnd").and_then(Value::as_str))
                .unwrap_or("");
            tb.cmp(ta)
        });
        hits.truncate(6);
        if let Some(obj) = meta.as_object_mut() {
            obj.insert("hits".to_owned(), Value::Array(hits));
        }
        files_map.insert(rel, meta);
    }

    json!({
        "ok": true,
        "files": Value::Object(files_map),
        "scanned": scanned,
        "total": total,
    })
}

#[tauri::command]
pub(super) async fn governance_custom_rule_trust(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    rule_id: String,
    trusted: bool,
    enabled: Option<bool>,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let rule = set_custom_check_rule_trust(
            &reader.usage_dir,
            &pid,
            &wt_path,
            &rule_id,
            trusted,
            enabled,
        )?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "rule": rule, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_custom_rule_delete(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    rule_id: String,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let removed = delete_custom_check_rule(&reader.usage_dir, &pid, &rule_id)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "removed": removed, "state": state }))
    })
    .await
}

#[tauri::command]
pub(super) async fn governance_agent_report_resolve(
    window: WebviewWindow,
    project_id: String,
    worktree_id: Option<String>,
    report_id: String,
    resolved: bool,
) -> Value {
    run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let report = resolve_agent_check_report(&reader.usage_dir, &pid, &report_id, resolved)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "report": report, "state": state }))
    })
    .await
}
