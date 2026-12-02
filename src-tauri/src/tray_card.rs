use crate::{
    app_bus::{
        enter_lightweight, refresh_mini, require_tray_window, schedule_open_command,
        schedule_quit_app, sync_dock_bar, IPC_SENDER_REJECTED, MAIN_WINDOW,
        TRAY_CARD_WINDOW as CARD,
    },
    desktop_shell::DesktopShell,
    dock_bar::{DockItem, DockSnapshot},
    mini_cache::{host_process_memory_mb, process_memory_mb, reclaim_process_memory, MiniCache},
    quota_host::QuotaHost,
};
use quota_engine::quota_watch::window_rows;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        Mutex,
    },
};
use tauri::{
    window::Color, AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, Theme,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use usage_engine::time::now_ms;

const PATH: &str = "design/desktop-reference/tray/card.html";
pub const SINGLE_WIDTH: f64 = 368.0;
pub const DUAL_WIDTH: f64 = 672.0;

#[derive(Default)]
pub struct TrayCard {
    anchor: Mutex<Option<Rect>>,
    opening: AtomicBool,
    focused: AtomicBool,
    pinned: AtomicBool,
    closed_at: AtomicI64,
    last_width: Mutex<f64>,
    last_height: Mutex<f64>,
}

pub fn close(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let state = app.state::<TrayCard>();
        state.focused.store(false, Ordering::Release);
        state.pinned.store(false, Ordering::Release);
        state.closed_at.store(now_ms(), Ordering::Release);
        let _ = card.destroy();
        if app.get_webview_window(MAIN_WINDOW).is_none() {
            reclaim_process_memory();
        }
    }
}

/// Syncs theme, DWM rounded-corner chrome border, and renderer state on an already-open mini-window.
pub fn sync_theme(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let dark = current_dark_theme(app);
        let _ = card.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
        apply_native_chrome(&card, dark);
        let _ = app.emit_to(CARD, "tray:update", ());
    }
}

pub(crate) fn resolve_dark_theme(
    main_theme: Option<Theme>,
    persisted_theme: Option<&str>,
    system_dark: bool,
) -> bool {
    match main_theme {
        Some(Theme::Dark) => true,
        Some(Theme::Light) => false,
        _ => match persisted_theme {
            Some("dark") => true,
            Some("light") => false,
            _ => system_dark,
        },
    }
}

pub fn current_dark_theme(app: &AppHandle) -> bool {
    let main_theme = app
        .get_webview_window(MAIN_WINDOW)
        .and_then(|window| window.theme().ok());
    let persisted = app
        .try_state::<DesktopShell>()
        .and_then(|shell| shell.theme());
    resolve_dark_theme(
        main_theme,
        persisted.as_deref(),
        quota_engine::windows_startup::system_uses_dark_theme(),
    )
}

/// Builds the latest native Win32 Dock chip snapshot from QuotaHost + DesktopShell pins.
pub fn build_dock_snapshot(app: &AppHandle) -> DockSnapshot {
    let dark = current_dark_theme(app);
    let pins = app
        .try_state::<DesktopShell>()
        .map(|shell| shell.dock_pins())
        .unwrap_or_default();
    if pins.is_empty() {
        return DockSnapshot {
            items: Vec::new(),
            dark,
        };
    }
    let Some(host) = app.try_state::<QuotaHost>() else {
        return DockSnapshot {
            items: Vec::new(),
            dark,
        };
    };
    let Ok(snapshot) = host.accounts.quota_state(true, now_ms()) else {
        return DockSnapshot {
            items: Vec::new(),
            dark,
        };
    };
    let accounts = snapshot["accounts"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let rows = window_rows(accounts);
    let by_key: HashMap<&str, _> = rows.iter().map(|r| (r.key.as_str(), r)).collect();
    let mut items = Vec::new();
    for key in pins.iter().take(2) {
        if let Some(row) = by_key.get(key.as_str()) {
            items.push(DockItem {
                key: row.key.clone(),
                agent: row.agent.to_owned(),
                agent_name: row.agent_name.clone(),
                window: row.window.to_owned(),
                remaining: row.remaining.round().clamp(0.0, 100.0) as i32,
                fresh: row.fresh,
            });
        }
    }
    DockSnapshot { items, dark }
}

/// Opens the bottom-right mini-window anchored above the Windows taskbar right corner.
pub fn open_at_bottom_right(app: &AppHandle, directory: &Path, arguments: &str) {
    if app.get_webview_window(CARD).is_some() {
        return;
    }
    let anchor = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| {
            let area = monitor.work_area();
            Rect {
                position: PhysicalPosition::new(
                    area.position.x + area.size.width as i32 - 48,
                    area.position.y + area.size.height as i32,
                )
                .into(),
                size: PhysicalSize::new(24, 24).into(),
            }
        });
    if let Some(anchor) = anchor {
        open_internal(app, anchor, directory, arguments, false);
    }
}

pub fn toggle(app: &AppHandle, anchor: Rect, directory: &Path, arguments: &str) {
    if app.get_webview_window(CARD).is_some() {
        close(app);
        return;
    }
    open_internal(app, anchor, directory, arguments, true);
}

fn open_internal(
    app: &AppHandle,
    anchor: Rect,
    directory: &Path,
    arguments: &str,
    respect_debounce: bool,
) {
    let state = app.state::<TrayCard>();
    if (respect_debounce && now_ms().saturating_sub(state.closed_at.load(Ordering::Acquire)) < 220)
        || state.opening.swap(true, Ordering::AcqRel)
    {
        return;
    }
    if let Ok(mut saved) = state.anchor.lock() {
        *saved = Some(anchor);
    }
    let dark = current_dark_theme(app);
    let drawer_open = app
        .try_state::<DesktopShell>()
        .is_some_and(|shell| shell.mini_drawer_open());
    let initial_width = if drawer_open { DUAL_WIDTH } else { SINGLE_WIDTH };
    let initial_height = 520.0;
    if let Ok(mut w) = state.last_width.lock() {
        *w = initial_width;
    }
    if let Ok(mut h) = state.last_height.lock() {
        *h = initial_height;
    }

    let theme = if dark { "dark" } else { "light" };
    let tauri_theme = if dark { Theme::Dark } else { Theme::Light };
    // Exact Helm window ground `--bg` colors (tokens.css) so there is zero flash on open.
    let background = if dark {
        Color(0x11, 0x11, 0x12, 0xff)
    } else {
        Color(0xec, 0xec, 0xee, 0xff)
    };
    let result = WebviewWindowBuilder::new(
        app,
        CARD,
        WebviewUrl::App(format!("{PATH}?theme={theme}").into()),
    )
    .title("Helm")
    .inner_size(initial_width, initial_height)
    .theme(Some(tauri_theme))
    .background_color(background)
    .decorations(false)
    .shadow(true)
    .resizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .data_directory(directory.to_path_buf())
    .additional_browser_args(arguments)
    .on_navigation(|url| {
        url.scheme() == "http"
            && url.host_str() == Some("tauri.localhost")
            && url.path() == format!("/{PATH}")
    })
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .build();
    state.opening.store(false, Ordering::Release);
    let Ok(card) = result else { return };

    apply_native_chrome(&card, dark);
    let _ = place(&card, initial_width, initial_height);

    let app_events = app.clone();
    card.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => app_events
            .state::<TrayCard>()
            .focused
            .store(true, Ordering::Release),
        WindowEvent::Focused(false) => {
            let st = app_events.state::<TrayCard>();
            if st.focused.load(Ordering::Acquire) && !st.pinned.load(Ordering::Acquire) {
                close(&app_events);
            }
        }
        _ => {}
    });
    let _ = card.show();
    let _ = card.set_focus();
}

/// Applies native Windows 11 DWM rounded corners, drop shadow, and subtle hairline border,
/// completely eliminating the black opaque corner artifacts of undecorated WebView2 popups.
#[cfg(windows)]
fn apply_native_chrome(card: &WebviewWindow, dark: bool) {
    use std::mem::size_of;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE,
    };
    let Ok(hwnd) = card.hwnd() else { return };
    let corner = DWMWCP_ROUND;
    let dark_flag: u32 = u32::from(dark);
    // COLORREF is 0x00BBGGRR: subtle Helm hairline border matching light/dark --hairline.
    let border_color: u32 = if dark { 0x0034_302f } else { 0x00e0_dcda };
    // SAFETY: `hwnd` is a valid top-level window owned by Tauri; all attribute values have
    // exact Win32 ABI sizes for DwmSetWindowAttribute.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corner).cast(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&dark_flag).cast(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::from_ref(&border_color).cast(),
            size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(windows))]
fn apply_native_chrome(_card: &WebviewWindow, _dark: bool) {}

pub(crate) fn card_position_sized(
    icon_x: f64,
    icon_y: f64,
    icon_w: f64,
    icon_h: f64,
    area_x: f64,
    area_y: f64,
    area_w: f64,
    area_h: f64,
    scale: f64,
    logical_width: f64,
    logical_height: f64,
) -> (PhysicalSize<u32>, PhysicalPosition<i32>) {
    let (width, height) = (logical_width * scale, logical_height * scale);
    let gap = 10.0 * scale;
    // Anchor right edge consistently near the tray/work-area right side so expanding
    // the left DIY widget drawer grows leftward without shifting the right column.
    let preferred_right = (icon_x + icon_w).max(area_x + width + gap);
    let right_edge = preferred_right.min(area_x + area_w - gap);
    let x = (right_edge - width)
        .max(area_x + gap)
        .min((area_x + area_w - width - gap).max(area_x + gap));
    let above = icon_y - height - gap;
    let y = (if above >= area_y {
        above
    } else {
        icon_y + icon_h + gap
    })
    .max(area_y + gap)
    .min((area_y + area_h - height - gap).max(area_y + gap));
    (
        PhysicalSize::new(width.round() as u32, height.round() as u32),
        PhysicalPosition::new(x.round() as i32, y.round() as i32),
    )
}

#[allow(dead_code)]
pub(crate) fn card_position(
    icon_x: f64,
    icon_y: f64,
    icon_w: f64,
    icon_h: f64,
    area_x: f64,
    area_y: f64,
    area_w: f64,
    area_h: f64,
    scale: f64,
    logical_height: f64,
) -> (PhysicalSize<u32>, PhysicalPosition<i32>) {
    card_position_sized(
        icon_x,
        icon_y,
        icon_w,
        icon_h,
        area_x,
        area_y,
        area_w,
        area_h,
        scale,
        SINGLE_WIDTH,
        logical_height,
    )
}

fn place(card: &WebviewWindow, logical_width: f64, logical_height: f64) -> tauri::Result<()> {
    let state = card.state::<TrayCard>();
    let anchor = state.anchor.lock().ok().and_then(|anchor| *anchor);
    let Some(anchor) = anchor else { return Ok(()) };
    let initial = anchor.position.to_physical::<f64>(card.scale_factor()?);
    let Some(monitor) = card
        .monitor_from_point(initial.x, initial.y)?
        .or(card.primary_monitor()?)
    else {
        return Ok(());
    };
    let scale = monitor.scale_factor();
    let icon = anchor.position.to_physical::<f64>(scale);
    let size = anchor.size.to_physical::<f64>(scale);
    let area = monitor.work_area();
    let max_h = ((f64::from(area.size.height) / scale) - 24.0).clamp(240.0, 740.0);
    let clamped_h = logical_height.clamp(220.0, max_h);
    let clamped_w = logical_width.clamp(320.0, 720.0);
    let (phys_size, phys_pos) = card_position_sized(
        icon.x,
        icon.y,
        size.width,
        size.height,
        f64::from(area.position.x),
        f64::from(area.position.y),
        f64::from(area.size.width),
        f64::from(area.size.height),
        scale,
        clamped_w,
        clamped_h,
    );
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
        };
        if let Ok(hwnd) = card.hwnd() {
            // Single atomic move+resize eliminates the 1-frame right-edge jump when toggling the drawer.
            let ok = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    phys_pos.x,
                    phys_pos.y,
                    phys_size.width as i32,
                    phys_size.height as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .is_ok();
            if ok {
                return Ok(());
            }
        }
    }
    card.set_size(phys_size)?;
    card.set_position(phys_pos)
}

fn guard(card: &WebviewWindow) -> Result<(), String> {
    require_tray_window(card)
}

fn collect_quota_rows(window: &WebviewWindow) -> Result<Vec<Value>, String> {
    let snapshot = window
        .state::<QuotaHost>()
        .accounts
        .quota_state(true, now_ms())
        .map_err(|error| error.to_string())?;
    let accounts = snapshot["accounts"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let rows = window_rows(accounts);
    let mut duplicates: HashMap<&str, HashSet<&str>> = HashMap::new();
    for row in &rows {
        duplicates.entry(row.agent).or_default().insert(row.account);
    }
    let result: Vec<_> = rows
        .iter()
        .map(|row| {
            json!({
                "key": row.key,
                "account": row.account,
                "agent": row.agent,
                "agentName": row.agent_name,
                "alias": if duplicates.get(row.agent).is_some_and(|ids| ids.len() > 1) { row.alias } else { None },
                "window": row.window,
                "remaining": row.remaining,
                "resetsAt": row.resets_at,
                "fresh": row.fresh,
                "fetchedAt": row.fetched_at,
            })
        })
        .collect();
    Ok(result)
}

#[tauri::command]
pub fn tray_rows(window: WebviewWindow) -> Result<Value, String> {
    guard(&window)?;
    let all_rows = collect_quota_rows(&window)?;
    let shown: Vec<Value> = all_rows
        .iter()
        .take(6)
        .map(|row| {
            json!({
                "agent": row["agent"],
                "agentName": row["agentName"],
                "alias": row["alias"],
                "window": row["window"],
                "remaining": row["remaining"],
                "resetsAt": row["resetsAt"],
                "fresh": row["fresh"],
            })
        })
        .collect();
    Ok(json!({"rows": shown, "more": all_rows.len().saturating_sub(6)}))
}

#[tauri::command]
pub fn tray_snapshot(window: WebviewWindow) -> Result<Value, String> {
    guard(&window)?;
    let app = window.app_handle();
    let rows = collect_quota_rows(&window)?;
    let shell = app.try_state::<DesktopShell>();
    let lightweight = shell.as_ref().map_or(true, |s| s.lightweight_mode());
    let dock_pins = shell
        .as_ref()
        .map_or_else(Vec::new, |s| s.dock_pins());
    let drawer_open = shell
        .as_ref()
        .is_some_and(|s| s.mini_drawer_open());
    let widgets = shell
        .as_ref()
        .and_then(|s| s.mini_widgets());
    let usage = app
        .try_state::<MiniCache>()
        .and_then(|cache| cache.get());
    let pinned = app
        .state::<TrayCard>()
        .pinned
        .load(Ordering::Acquire);
    let dark = current_dark_theme(app);

    Ok(json!({
        "rows": rows,
        "usage": usage,
        "lightweightMode": lightweight,
        "pinned": pinned,
        "dockPins": dock_pins,
        "drawerOpen": drawer_open,
        "widgets": widgets,
        "memoryMb": process_memory_mb(),
        "hostMemoryMb": host_process_memory_mb(),
        "theme": if dark { "dark" } else { "light" },
        "mainOpen": app.get_webview_window(MAIN_WINDOW).is_some(),
    }))
}

#[tauri::command]
pub async fn tray_size(
    window: WebviewWindow,
    height: f64,
    width: Option<f64>,
) -> Result<bool, String> {
    guard(&window)?;
    let state = window.state::<TrayCard>();
    let target_w = width
        .filter(|v| v.is_finite())
        .map(|v| v.ceil().clamp(320.0, 720.0))
        .unwrap_or_else(|| {
            state
                .last_width
                .lock()
                .map(|w| if *w >= 320.0 { *w } else { SINGLE_WIDTH })
                .unwrap_or(SINGLE_WIDTH)
        });
    let target_h = if height.is_finite() {
        height.ceil().clamp(220.0, 740.0)
    } else {
        state
            .last_height
            .lock()
            .map(|h| if *h >= 220.0 { *h } else { 520.0 })
            .unwrap_or(520.0)
    };
    if let Ok(mut w) = state.last_width.lock() {
        *w = target_w;
    }
    if let Ok(mut h) = state.last_height.lock() {
        *h = target_h;
    }
    place(&window, target_w, target_h).map_err(|_| "TRAY_WINDOW_FAILED")?;
    Ok(true)
}

#[tauri::command]
pub async fn tray_open(window: WebviewWindow, command: Option<String>) -> Result<bool, String> {
    guard(&window)?;
    if command.as_deref().is_some_and(|command| {
        !matches!(
            command,
            "show-quota"
                | "show-connect"
                | "show-usage"
                | "show-cost"
                | "show-sessions"
                | "show-overview"
                | "show-settings"
        )
    }) {
        return Err(IPC_SENDER_REJECTED.to_owned());
    }
    let app = window.app_handle();
    close(app);
    schedule_open_command(app, command);
    Ok(true)
}

#[tauri::command]
pub async fn tray_refresh(window: WebviewWindow) -> Result<Value, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    refresh_mini(app.clone()).await?;
    sync_dock_bar(&app);
    tray_snapshot(window)
}

#[tauri::command]
pub async fn tray_set_dock_pins(
    window: WebviewWindow,
    pins: Vec<String>,
) -> Result<Vec<String>, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        let saved = app.state::<DesktopShell>().set_dock_pins(pins)?;
        sync_dock_bar(&app);
        Ok::<Vec<String>, String>(saved)
    })
    .await
    .map_err(|_| "SHELL_STORAGE_FAILED".to_owned())??;
    Ok(saved)
}

#[tauri::command]
pub async fn tray_set_lightweight(window: WebviewWindow, enabled: bool) -> Result<bool, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        app.state::<DesktopShell>().set_lightweight_mode(enabled)
    })
    .await
    .map_err(|_| "SHELL_STORAGE_FAILED".to_owned())??;
    if saved {
        enter_lightweight(window.app_handle());
    }
    Ok(saved)
}

#[tauri::command]
pub fn tray_set_pinned(window: WebviewWindow, pinned: bool) -> Result<bool, String> {
    guard(&window)?;
    window
        .state::<TrayCard>()
        .pinned
        .store(pinned, Ordering::Release);
    Ok(pinned)
}

#[tauri::command]
pub async fn tray_set_drawer(window: WebviewWindow, open: bool) -> Result<bool, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<DesktopShell>().set_mini_drawer_open(open)
    })
    .await
    .map_err(|_| "SHELL_STORAGE_FAILED".to_owned())?
}

#[tauri::command]
pub async fn tray_widgets_save(window: WebviewWindow, layout: Value) -> Result<Value, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<DesktopShell>().set_mini_widgets(layout)
    })
    .await
    .map_err(|_| "SHELL_STORAGE_FAILED".to_owned())?
}

#[tauri::command]
pub async fn tray_quit(window: WebviewWindow) -> Result<bool, String> {
    guard(&window)?;
    let app = window.app_handle().clone();
    close(&app);
    schedule_quit_app(&app);
    Ok(true)
}

#[tauri::command]
pub async fn tray_dismiss(window: WebviewWindow) -> Result<bool, String> {
    guard(&window)?;
    close(window.app_handle());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_dark_theme_preserves_persisted_and_system_theme_when_main_window_is_destroyed() {
        assert!(resolve_dark_theme(Some(Theme::Dark), Some("light"), false));
        assert!(!resolve_dark_theme(Some(Theme::Light), Some("dark"), true));
        assert!(resolve_dark_theme(None, Some("dark"), false));
        assert!(!resolve_dark_theme(None, Some("light"), true));
        assert!(resolve_dark_theme(None, None, true));
        assert!(!resolve_dark_theme(None, None, false));
    }

    #[test]
    fn card_position_keeps_right_edge_anchored_when_expanding_dual_drawer() {
        // Bottom-right taskbar at 125% DPI (scale = 1.25), work area 0..1920 x 0..1030
        let (single_size, single_pos) = card_position_sized(
            1850.0, 1040.0, 24.0, 24.0, 0.0, 0.0, 1920.0, 1030.0, 1.25, SINGLE_WIDTH, 500.0,
        );
        let (dual_size, dual_pos) = card_position_sized(
            1850.0, 1040.0, 24.0, 24.0, 0.0, 0.0, 1920.0, 1030.0, 1.25, DUAL_WIDTH, 500.0,
        );
        assert_eq!(single_size.width, (SINGLE_WIDTH * 1.25) as u32);
        assert_eq!(dual_size.width, (DUAL_WIDTH * 1.25) as u32);
        // Right edge stays pinned while expanding leftward
        assert_eq!(
            single_pos.x + single_size.width as i32,
            dual_pos.x + dual_size.width as i32
        );
        assert!(dual_pos.x < single_pos.x);

        // Top taskbar on secondary monitor at (-1920, 0), icon near top edge (y = 10)
        let (_, top_pos) = card_position_sized(
            -1880.0, 10.0, 24.0, 24.0, -1920.0, 40.0, 1920.0, 1040.0, 1.0, SINGLE_WIDTH, 240.0,
        );
        assert_eq!(top_pos.x, -1910);
        assert_eq!(top_pos.y, 50);
    }
}
