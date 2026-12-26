//! Leaf application bus for `src-tauri`: window labels, canonical IPC sender guards,
//! runtime flags, quota event broadcasts, and startup-wired cross-host lifecycle hooks.
//!
//! Having every host module depend downward on `app_bus` instead of importing `reader`
//! or sibling hosts eliminates the 8-module circular dependency across the desktop shell.

#[cfg(windows)]
use quota_engine::account_service::RefreshOutcome;
use serde_json::Value;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use usage_engine::store::LegacyUsageImportReport;

pub const MAIN_WINDOW: &str = "main";
pub const TRAY_CARD_WINDOW: &str = "tray-card";
pub const IPC_SENDER_REJECTED: &str = "IPC_SENDER_REJECTED";

pub fn is_local_window_label(label: &str) -> bool {
    matches!(label, MAIN_WINDOW | TRAY_CARD_WINDOW)
}

/// Canonical IPC sender guard for main-window commands.
pub fn require_main_window(window: &WebviewWindow) -> Result<AppHandle, String> {
    if window.label() != MAIN_WINDOW {
        return Err(IPC_SENDER_REJECTED.to_owned());
    }
    Ok(window.app_handle().clone())
}

/// Canonical IPC sender guard for tray-card commands.
#[cfg(windows)]
pub fn require_tray_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != TRAY_CARD_WINDOW {
        return Err(IPC_SENDER_REJECTED.to_owned());
    }
    Ok(())
}

/// Disables WebView2's native non-client drag-region window management (`ICoreWebView2Settings9`).
/// `wry` enables it unconditionally on Windows, which spawns ~30 `Chrome_WidgetWin_0` child HWNDs
/// and churns `NtUserSetWindowPos` / `NtUserShowWindow` at display refresh rate whenever any CSS
/// spinner animates inside a titlebar that had `app-region: drag`, freezing the UI thread.
/// Helm's Tauri titlebar already handles dragging and double-click maximize via `desktop_caption`.
#[cfg(windows)]
pub(crate) fn disable_webview_non_client_region(window: &WebviewWindow) {
    let _ = window.with_webview(|webview| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings9;
        use windows::core::Interface;
        if let Ok(core) = webview.controller().CoreWebView2() {
            if let Ok(settings) = core.Settings() {
                if let Ok(settings9) = settings.cast::<ICoreWebView2Settings9>() {
                    let _ = settings9.SetIsNonClientRegionSupportEnabled(false);
                }
            }
        }
    });
}

/// Broadcasts quota-state updates to the main window, tray card, and native Dock bar.
#[cfg(windows)]
pub fn emit_quota_events(app: &AppHandle) {
    let _ = app.emit_to(MAIN_WINDOW, "quota:providerUpdate", ());
    let _ = app.emit_to(MAIN_WINDOW, "quota:update", ());
    let _ = app.emit_to(TRAY_CARD_WINDOW, "tray:update", ());
    sync_dock_bar(app);
}

/// Broadcasts a single-account quota delta so the UI updates one card in place without full reload IPCs.
#[cfg(windows)]
pub fn emit_quota_delta(app: &AppHandle, delta: Value) {
    let _ = app.emit_to(MAIN_WINDOW, "quota:providerUpdate", delta);
    let _ = app.emit_to(TRAY_CARD_WINDOW, "tray:update", ());
    sync_dock_bar(app);
}

/// Immutable startup flags shared across host modules without coupling to `reader::Reader`.
pub struct AppRuntime {
    pub probe: bool,
    pub fixture_legacy_source: Option<PathBuf>,
}

#[cfg(windows)]
pub fn is_probe(app: &AppHandle) -> bool {
    app.state::<AppRuntime>().probe
}

#[cfg(windows)]
pub fn fixture_legacy_source(app: &AppHandle) -> Option<PathBuf> {
    app.state::<AppRuntime>().fixture_legacy_source.clone()
}

#[cfg(windows)]
type SyncBodyFuture = Pin<Box<dyn Future<Output = Result<(String, usize), String>> + Send>>;
#[cfg(windows)]
type CodexRefreshFuture = Pin<Box<dyn Future<Output = Result<RefreshOutcome, String>> + Send>>;

#[cfg(windows)]
type MiniRefreshFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// Startup-wired cross-host hooks registered once by `reader::setup`.
#[cfg(windows)]
pub struct AppHooks {
    pub open_main: Box<dyn Fn(&AppHandle, Option<String>) + Send + Sync>,
    pub quit_app: Box<dyn Fn(&AppHandle) + Send + Sync>,
    pub enter_lightweight: Box<dyn Fn(&AppHandle) + Send + Sync>,
    pub sync_dock: Box<dyn Fn(&AppHandle) + Send + Sync>,
    pub refresh_mini: Box<dyn Fn(AppHandle) -> MiniRefreshFuture + Send + Sync>,
    pub prepare_shutdown: Box<dyn Fn(&AppHandle, bool) -> Result<(), &'static str> + Send + Sync>,
    pub allow_exit_retry: Box<dyn Fn(&AppHandle) + Send + Sync>,
    pub import_legacy_usage:
        Box<dyn Fn(&AppHandle, &Path) -> Result<LegacyUsageImportReport, String> + Send + Sync>,
    pub select_legacy: Box<dyn Fn(&AppHandle) + Send + Sync>,
    pub github_sync_body: Box<dyn Fn(AppHandle, String, String) -> SyncBodyFuture + Send + Sync>,
    pub read_quota_accounts: Box<dyn Fn(&AppHandle) -> Option<Vec<Value>> + Send + Sync>,
    pub refresh_codex: Box<dyn Fn(AppHandle, String, bool) -> CodexRefreshFuture + Send + Sync>,
}

#[cfg(windows)]
pub fn schedule_open_command(app: &AppHandle, command: Option<String>) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.open_main)(app, command);
    }
}

#[cfg(windows)]
pub fn schedule_quit_app(app: &AppHandle) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.quit_app)(app);
    }
}

#[cfg(windows)]
pub fn enter_lightweight(app: &AppHandle) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.enter_lightweight)(app);
    }
}

#[cfg(windows)]
pub fn sync_dock_bar(app: &AppHandle) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.sync_dock)(app);
    }
}

#[cfg(windows)]
pub async fn refresh_mini(app: AppHandle) -> Result<(), String> {
    let fut = {
        let Some(hooks) = app.try_state::<AppHooks>() else {
            return Err("READER_STORAGE_FAILED".to_owned());
        };
        (hooks.refresh_mini)(app.clone())
    };
    fut.await
}

#[cfg(windows)]
pub fn prepare_shutdown(app: &AppHandle, close_update: bool) -> Result<(), &'static str> {
    let Some(hooks) = app.try_state::<AppHooks>() else {
        return Err("READER_STORAGE_FAILED");
    };
    (hooks.prepare_shutdown)(app, close_update)
}

#[cfg(windows)]
pub fn allow_exit_retry(app: &AppHandle) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.allow_exit_retry)(app);
    }
}

#[cfg(windows)]
pub fn import_legacy_usage(
    app: &AppHandle,
    source: &Path,
) -> Result<LegacyUsageImportReport, String> {
    let Some(hooks) = app.try_state::<AppHooks>() else {
        return Err("READER_STORAGE_FAILED".to_owned());
    };
    (hooks.import_legacy_usage)(app, source)
}

#[cfg(windows)]
pub fn select_legacy(app: &AppHandle) {
    if let Some(hooks) = app.try_state::<AppHooks>() {
        (hooks.select_legacy)(app);
    }
}

#[cfg(windows)]
pub async fn github_sync_body(
    app: AppHandle,
    device: String,
    at: String,
) -> Result<(String, usize), String> {
    let fut = {
        let Some(hooks) = app.try_state::<AppHooks>() else {
            return Err("READER_STORAGE_FAILED".to_owned());
        };
        (hooks.github_sync_body)(app.clone(), device, at)
    };
    fut.await
}

#[cfg(windows)]
pub fn read_quota_accounts(app: &AppHandle) -> Option<Vec<Value>> {
    app.try_state::<AppHooks>()
        .and_then(|hooks| (hooks.read_quota_accounts)(app))
}

#[cfg(windows)]
pub async fn refresh_codex(
    app: AppHandle,
    id: String,
    automatic: bool,
) -> Result<RefreshOutcome, String> {
    let fut = {
        let Some(hooks) = app.try_state::<AppHooks>() else {
            return Err("CODEX_PROCESS_UNAVAILABLE".to_owned());
        };
        (hooks.refresh_codex)(app.clone(), id, automatic)
    };
    fut.await
}
