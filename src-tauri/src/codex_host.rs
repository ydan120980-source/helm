use crate::codex_runtime::{desktop_runtime, Runtime, REQUIRED};
use crate::desktop_shell::{notify_quota_changed as changed, notify_quota_delta};
use crate::quiet_refresh::has_healthy_quota;
use crate::quota_host::{guard, QuotaHost};
use quota_engine::account_service::RefreshOutcome;
use quota_engine::{
    codex_rpc::{CodexRpc, Error},
    windows_job::ExecutablePin,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use usage_engine::time::now_ms;

pub(crate) fn discover(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let host = app.state::<QuotaHost>();
        if host.probe
            || !host
                .codex
                .state
                .lock()
                .is_ok_and(|state| !state.closed && state.runtime.is_none())
        {
            return;
        }
        let Some(base) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let Some(runtime) = desktop_runtime(&PathBuf::from(base).join("OpenAI/Codex/bin")) else {
            return;
        };
        let applied = host.codex.state.lock().is_ok_and(|mut state| {
            if state.closed || state.runtime.is_some() {
                return false;
            }
            state.runtime = Some(runtime);
            true
        });
        if applied {
            changed(&app);
        }
    });
}

fn reply(host: &QuotaHost, result: Result<(), String>) -> Result<Value, String> {
    let state = host.quota_state(false)?;
    if let Err(code) = result {
        let error = match code.as_str() {
            REQUIRED => "请先选择官方 Codex CLI 的 codex.exe。",
            "LOGIN_REQUIRED" => "需要在官方窗口重新完成 Codex 登录，历史额度仍保留。",
            "SYSTEM_CREDENTIAL_STORE_REQUIRED" => "系统加密存储不可用，无法安全保存登录信息，已停止连接。",
            "LOGIN_CANCELED" => "已取消本次连接。",
            _ => "Codex 操作未完成，请检查 CLI 后重试。",
        };
        Ok(json!({"ok":false,"state":state,"errorCode":code,"error":error}))
    } else {
        Ok(json!({"ok":true,"state":state}))
    }
}

async fn run_login(host: &QuotaHost, app: &AppHandle, alias: &str) -> Result<(), String> {
    if host.probe {
        return Err("PROVIDER_FIXTURE_BLOCKED".to_owned());
    }
    if alias.encode_utf16().count() > 48 || alias.chars().any(char::is_control) {
        return Err("ALIAS_INVALID".to_owned());
    }
    host.accounts
        .can_add_codex()
        .map_err(|error| error.to_string())?;
    let id = uuid::Uuid::new_v4().to_string();
    let home = host.codex.home(&id)?;
    let alias = alias.trim();
    let (_ticket, pin, canceled) = host.codex.begin(app, Some(&id), Some(alias), true)?;
    let pin = pin.ok_or(REQUIRED)?;
    let local_id = id.clone();
    let read = tauri::async_runtime::spawn_blocking(move || {
        let _ = fs::create_dir_all(home.parent().ok_or(Error::Unavailable)?)
            .map_err(|_| Error::Unavailable)?;
        fs::create_dir(&home).map_err(|_| Error::Unavailable)?;
        let result = (|| {
            let canceled = || *canceled.borrow();
            let mut session = CodexRpc::launch(&pin, &home, &canceled)?;
            session.login(&canceled, |url| {
                tauri_plugin_opener::open_url(url.as_str(), None::<&str>)
                    .map_err(|_| Error::Browser)
            })?;
            let report = session.refresh(&local_id, &canceled);
            if report.is_err() && !canceled() {
                let _ = session.logout(&canceled);
            }
            report
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&home);
        }
        result
    })
    .await
    .map_err(|_| "CODEX_PROCESS_UNAVAILABLE".to_owned())?;
    let (quota, identity) = read.map_err(|error| error.to_string())?;
    host.codex.verify_identity(&id, identity).map_err(|error| error.to_string())?;
    host.accounts
        .publish_codex(&id, Some(alias), quota)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn quota_login(
    window: WebviewWindow,
    host: State<'_, QuotaHost>,
    alias: String,
) -> Result<Value, String> {
    guard(&window)?;
    let result = run_login(&host, window.app_handle(), &alias).await;
    reply(&host, result)
}

#[tauri::command]
pub async fn quota_cancel(
    window: WebviewWindow,
    host: State<'_, QuotaHost>,
) -> Result<Value, String> {
    guard(&window)?;
    let pending = {
        let state = host
            .codex
            .state
            .lock()
            .map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        state
            .exclusive
            .as_ref()
            .filter(|op| op.alias.is_some())
            .map(|op| {
                op.canceled.send_replace(true);
                op.done.subscribe()
            })
    };
    if let Some(mut pending) = pending {
        let _ = pending.wait_for(|done| *done).await;
    }
    reply(&host, Ok(()))
}

pub async fn refresh(
    host: &QuotaHost,
    app: &AppHandle,
    id: &str,
    automatic: bool,
) -> Result<RefreshOutcome, String> {
    use crate::quiet_refresh::Attempt;
    let first = if automatic { Attempt::Scheduled } else { Attempt::Manual };
    if let Some(result) = refresh_once(host, app, id, first).await? {
        return Ok(result);
    }
    if automatic {
        // Detach quiet retry off the batch critical path so one failing account
        // never blocks the whole refresh batch for 8 seconds.
        let retry_app = app.clone();
        let retry_id = id.to_owned();
        tauri::async_runtime::spawn(async move {
            let host = retry_app.state::<QuotaHost>();
            if host.wait_for_quiet_retry().await {
                let _ = refresh_once(&host, &retry_app, &retry_id, Attempt::Retry).await;
            }
        });
        return Ok(RefreshOutcome::Skipped);
    }
    if !host.wait_for_quiet_retry().await {
        return Ok(RefreshOutcome::Skipped);
    }
    Ok(refresh_once(host, app, id, Attempt::Retry).await?.unwrap_or(RefreshOutcome::Failed))
}

async fn refresh_once(
    host: &QuotaHost,
    app: &AppHandle,
    id: &str,
    attempt: crate::quiet_refresh::Attempt,
) -> Result<Option<RefreshOutcome>, String> {
    let automatic = attempt.automatic();
    host.accounts
        .codex_account(id)
        .map_err(|error| error.to_string())?;
    let home = host.codex.home(id)?;
    if !home.is_dir() {
        host.accounts.record_codex_failure(id, "LOGIN_REQUIRED", now_ms())
            .map_err(|error| error.to_string())?;
        changed(app);
        return Err("LOGIN_REQUIRED".to_owned());
    }
    if !host
        .accounts
        .codex_refresh_due_with_options(id, now_ms(), !automatic)
        .map_err(|error| error.to_string())?
    {
        return Ok(Some(RefreshOutcome::Skipped));
    }
    let prior = automatic && has_healthy_quota(
        &host.accounts.quota_state(true, now_ms()).map_err(|error| error.to_string())?, id
    );
    let (mut ticket, pin, mut canceled) = host.codex.begin_refresh(app, id)?;
    let permit = tokio::select! {
        biased;
        _ = canceled.wait_for(|value| *value) => return Ok(Some(RefreshOutcome::Skipped)),
        permit = host.accounts.acquire_codex_refresh(id) => permit.map_err(|error| error.to_string())?,
    };
    let at = now_ms();
    let pin_sha256 = pin.sha256();
    let warm = host.codex.take_warm(id, &pin_sha256);
    let cancel_check = canceled.clone();
    let local_id = id.to_owned();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let canceled = || *cancel_check.borrow() || cancel_check.has_changed().is_err();
        if let Some((mut rpc, uses)) = warm {
            match rpc.refresh_warm(&local_id, &canceled) {
                Ok((quota, identity)) => return Ok((quota, identity, Some((rpc, uses + 1)))),
                Err(err @ (Error::Canceled | Error::AuthRequired)) => return Err(err),
                Err(_) => drop(rpc),
            }
        }
        let mut rpc = CodexRpc::launch(&pin, &home, &canceled)?;
        let (quota, identity) = rpc.refresh(&local_id, &canceled)?;
        Ok((quota, identity, Some((rpc, 1))))
    })
    .await
    .map_err(|_| "CODEX_PROCESS_UNAVAILABLE".to_owned())?;
    drop(permit);
    if *canceled.borrow() {
        return Ok(Some(RefreshOutcome::Skipped));
    }
    match outcome.and_then(|(quota, identity, reusable)| {
        host.codex.verify_identity(id, identity)?;
        Ok((quota, reusable))
    }) {
        Ok((quota, reusable)) => {
            if let Some((rpc, uses)) = reusable {
                host.codex.put_warm(id.to_owned(), pin_sha256, rpc, uses);
            }
            host.accounts
                .publish_codex(id, None, quota)
                .map_err(|error| error.to_string())?;
            host.quiet.forget(id);
            crate::desktop_shell::record_read(app, id, None, automatic);
            if let Ok(Some(delta)) = host.accounts.account_delta_view(id, now_ms()) {
                notify_quota_delta(app, delta);
                ticket.mark_delta_emitted();
            }
            Ok(Some(RefreshOutcome::Published))
        }
        Err(error) => {
            let code = error.to_string();
            if host.quiet.can_hide(id, attempt, prior, &code) {
                host.quiet.hidden(id, attempt, None);
                crate::desktop_shell::record_quiet_read(app, id, &code);
                return Ok(None);
            }
            host.accounts
                .record_codex_failure(id, &code, at)
                .map_err(|error| error.to_string())?;
            host.quiet.forget(id);
            crate::desktop_shell::record_read(app, id, Some(&code), automatic);
            if let Ok(Some(delta)) = host.accounts.account_delta_view(id, now_ms()) {
                notify_quota_delta(app, delta);
                ticket.mark_delta_emitted();
            }
            Err(code)
        }
    }
}

#[tauri::command]
pub async fn quota_refresh(
    window: WebviewWindow,
    host: State<'_, QuotaHost>,
    id: String,
) -> Result<Value, String> {
    guard(&window)?;
    let result = refresh(&host, window.app_handle(), &id, false)
        .await
        .map(|_| ());
    reply(&host, result)
}

async fn remove(host: &QuotaHost, window: &WebviewWindow, id: &str) -> Result<(), String> {
    let alias = host
        .accounts
        .codex_account(id)
        .map_err(|error| error.to_string())?;
    let home = host.codex.home(id)?;
    let has_home = home.is_dir();
    let (_ticket, pin, canceled) =
        host.codex
            .begin(window.app_handle(), Some(id), None, has_home)?;
    let confirm = {
        let window = window.clone();
        tauri::async_runtime::spawn_blocking(move || {
            window
                .dialog()
                .message(format!("移除 {alias} 的独立连接及本应用的额度缓存？"))
                .buttons(MessageDialogButtons::OkCancel)
                .blocking_show()
        })
        .await
        .map_err(|_| "CODEX_PROCESS_UNAVAILABLE".to_owned())?
    };
    if !confirm || *canceled.borrow() {
        return Ok(());
    }
    host.codex.evict_warm(id);
    if let Some(pin) = pin {
        tauri::async_runtime::spawn_blocking(move || {
            let canceled = || *canceled.borrow();
            CodexRpc::launch(&pin, &home, &canceled)?.logout(&canceled)?;
            fs::remove_dir_all(&home).map_err(|_| Error::Unavailable)
        })
        .await
        .map_err(|_| "CODEX_PROCESS_UNAVAILABLE".to_owned())?
        .map_err(|error| error.to_string())?;
    }
    host.accounts
        .remove(id)
        .map_err(|error| error.to_string())?;
    if let Ok(mut state) = host.codex.state.lock() {
        state.identities.remove(id);
    }
    crate::desktop_shell::forget(window.app_handle(), id);
    Ok(())
}

#[tauri::command]
pub async fn quota_remove(
    window: WebviewWindow,
    host: State<'_, QuotaHost>,
    id: String,
) -> Result<Value, String> {
    guard(&window)?;
    let result = remove(&host, &window, &id).await;
    reply(&host, result)
}

async fn choose(host: &QuotaHost, window: &WebviewWindow) -> Result<(), String> {
    if host.probe {
        return Err("PROVIDER_FIXTURE_BLOCKED".to_owned());
    }
    let (_ticket, _, canceled) = host.codex.begin(window.app_handle(), None, None, false)?;
    let window = window.clone();
    let selected = tauri::async_runtime::spawn_blocking(move || {
        let selected = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("选择官方 Codex CLI 的 codex.exe")
            .add_filter("Codex", &["exe"])
            .blocking_pick_file();
        let Some(executable) = selected.and_then(|file| file.into_path().ok()) else {
            return Ok(None);
        };
        if !executable
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("codex.exe"))
        {
            return Err(REQUIRED);
        }
        let pin = ExecutablePin::new(&executable).map_err(|_| REQUIRED)?;
        Ok(Some(Runtime {
            executable,
            sha256: pin.sha256(),
        }))
    })
    .await
    .map_err(|_| REQUIRED)??;
    if let Some(runtime) = selected.filter(|_| !*canceled.borrow()) {
        let data = serde_json::to_value(&runtime).map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        usage_engine::store_io::atomic(&host.codex.root.join("codex-runtime.json"), &data, false)
            .map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        host.codex.clear_warm();
        host.codex
            .state
            .lock()
            .map_err(|_| "PROVIDER_STORAGE_FAILED")?
            .runtime = Some(runtime);
    }
    Ok(())
}

#[tauri::command]
pub async fn quota_choose_executable(
    window: WebviewWindow,
    host: State<'_, QuotaHost>,
) -> Result<Value, String> {
    guard(&window)?;
    let result = choose(&host, &window).await;
    reply(&host, result)
}
