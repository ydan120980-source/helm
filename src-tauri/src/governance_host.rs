use super::{main_window_app, project_host, Reader};
use helm_governance::{
    build_contract, clear_contract, collect_worktree_changes, detect_repo_profile, init_review_md,
    load_contract, save_budget_policy, save_contract, save_policy, sync_hooks, BreakerLevel,
    GateTier, GovernanceBudgetPolicy, ProtectedPathsPolicy, TaskContractInput,
};
use serde_json::{json, Value};
use tauri::{Manager, WebviewWindow};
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
    let result = run_task(&window, move |reader| {
        let (pid, wt_id, wt_path) =
            project_host::resolve_project_worktree_dir(reader, &project_id, worktree_id.as_deref())?;
        let chosen_tier = tier.unwrap_or(GateTier::Quick);
        let run = reader
            .governance
            .run_gates(&reader.usage_dir, &pid, &wt_id, &wt_path, chosen_tier)?;
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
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
        let saved = save_policy(&wt_path, policy)?;
        project_host::invalidate_overview_cache(reader, &pid);
        let state = reader
            .governance
            .inspect_state(&reader.usage_dir, &pid, &wt_id, &wt_path);
        Ok(json!({ "ok": true, "policy": saved, "state": state }))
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
        let result = sync_hooks(
            &wt_path,
            overwrite.unwrap_or(false),
            run_install.unwrap_or(true),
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
