#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_bus;
mod cli;
#[cfg(windows)]
mod codex_host;
#[cfg(windows)]
mod codex_runtime;
mod desktop_io;
#[cfg(windows)]
mod desktop_shell;
#[cfg(windows)]
mod dock_bar;
#[cfg(windows)]
mod github_host;
mod mcp_installer;
mod mcp_server;
mod mini_cache;
mod preview_bridge;
#[cfg(windows)]
mod quota_host;
#[cfg(windows)]
mod quiet_refresh;
mod reader;
mod runtime_hook;
#[cfg(windows)]
mod single_instance;
#[cfg(windows)]
mod tray_card;
#[cfg(windows)]
mod update_host;
mod view_resolver;
#[cfg(windows)]
mod website_login;
mod webview_profile;
mod window_shell;

#[cfg(all(windows, not(test)))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    if let Some(result) = mcp_server::maybe_run_from_args() {
        return result;
    }
    if let Some(result) = runtime_hook::maybe_run_from_args() {
        return result;
    }
    if let Some(result) = cli::maybe_run_from_args() {
        return result;
    }
    #[cfg(windows)]
    if let Some(result) = statusline() {
        return result;
    }
    match reader::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(code) => {
            eprintln!("{code}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Opt-in software rendering fallback (`--software-rendering` CLI flag or `HELM_DISABLE_GPU=1`)
/// for broken VM/RDP/outdated GPU drivers where WebView2 hardware compositing fails.
/// Appended directly inside `reader::browser_arguments()` so WebView2's env var never overrides
/// privacy/memory flags set via `.additional_browser_args(...)`.
pub(crate) fn software_rendering_requested() -> bool {
    std::env::args_os().any(|arg| arg == "--software-rendering")
        || std::env::var("HELM_DISABLE_GPU")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

#[cfg(windows)]
fn statusline() -> Option<std::process::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.as_os_str() != "--statusline" {
        return None;
    }
    let result = (|| {
        let id = args.next()?;
        let id = id.to_str()?;
        if args.next().is_some() {
            return None;
        }
        let appdata = std::path::PathBuf::from(std::env::var_os("APPDATA")?);
        if !appdata.is_absolute() {
            return None;
        }
        let root = appdata.join("dev.quotadock.reader").join("quota");
        quota_engine::provider_passive::receive(&root, id, std::io::stdin().lock()).ok()?;
        Some(std::process::ExitCode::SUCCESS)
    })();
    Some(result.unwrap_or(std::process::ExitCode::FAILURE))
}
