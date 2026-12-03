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
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{
    window::Color, AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, Theme,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use usage_engine::{agent_catalog::builtin_agents, collate, time::now_ms};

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
    resize_gen: AtomicU64,
    last_width: Mutex<f64>,
    last_height: Mutex<f64>,
}

fn theme_background(dark: bool) -> Color {
    // Exact Helm window ground `--bg` colors (tokens.css) so there is zero flash on open or theme switch.
    if dark {
        Color(0x11, 0x11, 0x12, 0xff)
    } else {
        Color(0xec, 0xec, 0xee, 0xff)
    }
}

pub fn close(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let state = app.state::<TrayCard>();
        state.resize_gen.fetch_add(1, Ordering::AcqRel);
        state.focused.store(false, Ordering::Release);
        state.pinned.store(false, Ordering::Release);
        state.closed_at.store(now_ms(), Ordering::Release);
        let _ = card.destroy();
        if app.get_webview_window(MAIN_WINDOW).is_none() {
            reclaim_process_memory();
        }
    }
}

/// Syncs theme, native WebView background, DWM rounded-corner chrome, and renderer state on an already-open mini-window.
pub fn sync_theme(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let dark = current_dark_theme(app);
        let _ = card.set_theme(Some(if dark { Theme::Dark } else { Theme::Light }));
        let _ = card.set_background_color(Some(theme_background(dark)));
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
    let background = theme_background(dark);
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

    #[cfg(windows)]
    if let Ok(hwnd) = card.hwnd() {
        mini_chrome::install(hwnd, dark);
    }
    apply_native_chrome(&card, dark);
    let _ = place(&card, initial_width, initial_height, true);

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

#[cfg(windows)]
mod mini_chrome {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            CreateSolidBrush, DeleteObject, FillRect, RedrawWindow, HDC, RDW_ALLCHILDREN,
            RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{GetClientRect, WM_ERASEBKGND, WM_NCDESTROY},
        },
    };

    const SUBCLASS_ID: usize = 2;
    static DARK_MODE: AtomicBool = AtomicBool::new(false);

    fn bg_colorref(dark: bool) -> COLORREF {
        // COLORREF is 0x00BBGGRR matching tokens.css --bg (#111112 dark, #ececee light).
        if dark {
            COLORREF(0x0012_1111)
        } else {
            COLORREF(0x00ee_ecec)
        }
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_NCDESTROY {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_ERASEBKGND {
            let hdc = HDC(wparam.0 as *mut _);
            let mut rect = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut rect) }.is_ok() {
                let brush = unsafe { CreateSolidBrush(bg_colorref(DARK_MODE.load(Ordering::Acquire))) };
                if !brush.is_invalid() {
                    let _ = unsafe { FillRect(hdc, &rect, brush) };
                    let _ = unsafe { DeleteObject(brush.into()) };
                    return LRESULT(1);
                }
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    pub(super) fn install(hwnd: HWND, dark: bool) {
        DARK_MODE.store(dark, Ordering::Release);
        let _ = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) };
    }

    pub(super) fn set_dark(hwnd: HWND, dark: bool) {
        DARK_MODE.store(dark, Ordering::Release);
        repaint(hwnd);
    }

    pub(super) fn repaint(hwnd: HWND) {
        let _ = unsafe {
            RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            )
        };
    }
}

/// Applies native Windows 11 DWM rounded corners, drop shadow, and subtle hairline border,
/// completely eliminating the black/white opaque edge artifacts of undecorated WebView2 popups.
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
    // COLORREF is 0x00BBGGRR: whisper-quiet outer DWM window seam blending cleanly into light/dark chrome.
    let border_color: u32 = if dark { 0x0022_2224 } else { 0x00e2_e2e5 };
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
    mini_chrome::set_dark(hwnd, dark);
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

/// Computes Windows non-client invisible frame delta `(left, top, width, height)` so `SetWindowPos`
/// preserves the exact requested WebView2 inner client width without clipping the left edge.
fn non_client_frame(card: &WebviewWindow) -> (i32, i32, u32, u32) {
    let (nc_w, nc_h) = match (card.outer_size(), card.inner_size()) {
        (Ok(outer), Ok(inner)) if inner.width > 0 && inner.height > 0 => (
            outer.width.saturating_sub(inner.width).min(64),
            outer.height.saturating_sub(inner.height).min(64),
        ),
        _ => (0, 0),
    };
    let (nc_left, nc_top) = match (card.outer_position(), card.inner_position()) {
        (Ok(outer), Ok(inner)) => (
            inner.x.saturating_sub(outer.x).clamp(0, nc_w as i32),
            inner.y.saturating_sub(outer.y).clamp(0, nc_h as i32),
        ),
        _ => ((nc_w / 2) as i32, (nc_h / 2) as i32),
    };
    (nc_left, nc_top, nc_w, nc_h)
}

pub(crate) fn outer_rect_for_inner(
    inner_size: PhysicalSize<u32>,
    inner_pos: PhysicalPosition<i32>,
    nc_left: i32,
    nc_top: i32,
    nc_w: u32,
    nc_h: u32,
) -> (PhysicalSize<u32>, PhysicalPosition<i32>) {
    (
        PhysicalSize::new(
            inner_size.width.saturating_add(nc_w),
            inner_size.height.saturating_add(nc_h),
        ),
        PhysicalPosition::new(
            inner_pos.x.saturating_sub(nc_left),
            inner_pos.y.saturating_sub(nc_top),
        ),
    )
}

fn place(
    card: &WebviewWindow,
    logical_width: f64,
    logical_height: f64,
    final_frame: bool,
) -> tauri::Result<()> {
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
    let (inner_size, inner_pos) = card_position_sized(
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
            SetWindowPos, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOZORDER,
        };
        let (nc_left, nc_top, nc_w, nc_h) = non_client_frame(card);
        let (outer_size, outer_pos) =
            outer_rect_for_inner(inner_size, inner_pos, nc_left, nc_top, nc_w, nc_h);
        if let Ok(hwnd) = card.hwnd() {
            // Single atomic move+resize with SWP_NOCOPYBITS prevents Win32 from blitting stale
            // white/black edge strips while expanding or collapsing the dual-column drawer.
            let ok = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    outer_pos.x,
                    outer_pos.y,
                    outer_size.width as i32,
                    outer_size.height as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
                )
            }
            .is_ok();
            if ok {
                if final_frame {
                    mini_chrome::repaint(hwnd);
                }
                return Ok(());
            }
        }
    }
    card.set_size(inner_size)?;
    card.set_position(inner_pos)
}

fn guard(card: &WebviewWindow) -> Result<(), String> {
    require_tray_window(card)
}

fn parse_numeric(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
        .filter(|num| num.is_finite())
}

fn normalized_window_label(label: &str) -> Option<&'static str> {
    match label.trim().to_ascii_lowercase().as_str() {
        "1h" | "hourly" | "one hour" | "hourly limit" | "hourly limit remaining" => Some("每小时"),
        "5h" | "five hour" | "five hour limit" | "five hour limit remaining" => Some("5 小时"),
        "day" | "daily" | "daily limit" | "daily limit remaining" => Some("每天"),
        "week" | "weekly" | "weekly limit" | "weekly limit remaining" => Some("每周"),
        "month" | "monthly" | "monthly limit" | "monthly limit remaining" => Some("每月"),
        _ => None,
    }
}

fn duration_label(value: &Value) -> Option<&'static str> {
    match parse_numeric(value) {
        Some(60.0) => Some("每小时"),
        Some(300.0) => Some("5 小时"),
        Some(1440.0) => Some("每天"),
        Some(10080.0) => Some("每周"),
        Some(43200.0) => Some("每月"),
        _ => None,
    }
}

fn item_window_label<'a>(item: &'a Value, pool: &'a Value) -> &'a str {
    let label = item["label"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cadence = duration_label(&item["durationMins"]);
    if let Some(mapped) = label.and_then(normalized_window_label) {
        return cadence.unwrap_or(mapped);
    }
    label
        .or(cadence)
        .or_else(|| pool["label"].as_str().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("额度")
}

fn item_amounts_and_percent(item: &Value) -> Option<(f64, Option<f64>, Option<f64>, Option<f64>)> {
    let total = parse_numeric(&item["total"]).filter(|v| *v > 0.0);
    let used = parse_numeric(&item["used"]).filter(|v| *v >= 0.0);
    let remaining_amount = parse_numeric(&item["remaining"])
        .filter(|v| *v >= 0.0)
        .or_else(|| {
            if item["remainingMode"].as_str() == Some("total-minus-used") {
                Some((total? - used?).max(0.0))
            } else {
                None
            }
        });
    let computed_used = used.or_else(|| Some((total? - remaining_amount?).max(0.0)));
    let pct = item["remainingPercent"]
        .as_f64()
        .filter(|p| p.is_finite())
        .or_else(|| {
            let left = remaining_amount?;
            let cap = total?;
            Some((left / cap * 100.0).clamp(0.0, 100.0))
        })
        .or_else(|| {
            // Pure spendable balance (e.g. currency wallet without a cap) carries exact remaining_amount.
            if remaining_amount.is_some() && item["unit"].as_str() == Some("currency") {
                Some(100.0)
            } else {
                None
            }
        })?;
    Some(((pct + 0.5).floor(), remaining_amount, total, computed_used))
}

/// Projects account observations into rich mini-window rows:
/// - Keeps percentage quota windows first (urgent lowest remaining first).
/// - Keeps spendable credit/package/currency balances (WorkBuddy/Qoder/DeepSeek) with kind=`credit`/`balance`.
/// - Aggregates identical promo credit packs per account so 10x identical packs display as one clean row.
/// - Disambiguates duplicate accounts cleanly (never emits `WorkBuddy · WorkBuddy`).
pub(crate) fn build_mini_quota_rows(accounts: &[Value]) -> Vec<Value> {
    let catalog = builtin_agents();
    struct RawRow {
        key: String,
        account: String,
        agent: String,
        agent_name: String,
        raw_alias: Option<String>,
        pool_label: Option<String>,
        window: String,
        kind: &'static str,
        unit: Option<String>,
        currency: Option<String>,
        remaining: f64,
        remaining_amount: Option<f64>,
        total_amount: Option<f64>,
        used_amount: Option<f64>,
        pack_count: usize,
        resets_at: Option<String>,
        expires_at: Option<String>,
        fresh: bool,
        fetched_at: Option<String>,
    }

    let mut raw_rows: Vec<RawRow> = Vec::new();
    for account in accounts {
        let quota = &account["quota"];
        let Some(id) = account["id"].as_str() else {
            continue;
        };
        let Some(agent) = account["provider"]
            .as_str()
            .or_else(|| quota["provider"].as_str())
        else {
            continue;
        };
        let agent_name = catalog[agent]["name"].as_str().unwrap_or(agent).to_owned();
        let raw_alias = account["alias"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        for pool in quota["pools"].as_array().into_iter().flatten() {
            let Some(pool_id) = pool["id"].as_str() else {
                continue;
            };
            let pool_label = pool["label"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

            let mut push_item = |item: &Value, from_balance: bool| {
                let Some(item_id) = item["id"].as_str() else {
                    return;
                };
                if matches!(
                    item["state"].as_str(),
                    Some("disabled" | "unlimited" | "unavailable" | "expired" | "not-yet-valid")
                ) {
                    return;
                }
                if item["availability"].as_str() == Some("unavailable") || item_id == "frozen" {
                    return;
                }
                let unit_str = item["unit"].as_str().unwrap_or("");
                if from_balance {
                    if !matches!(unit_str, "credits" | "requests" | "tokens" | "currency") {
                        return;
                    }
                    let has_total = parse_numeric(&item["total"]).is_some_and(|t| t > 0.0);
                    let has_remaining = parse_numeric(&item["remaining"]).is_some_and(|r| r >= 0.0);
                    if !has_total && !(unit_str == "currency" && has_remaining) {
                        return;
                    }
                }
                let Some((remaining, remaining_amount, total_amount, used_amount)) =
                    item_amounts_and_percent(item)
                else {
                    return;
                };
                let kind = if unit_str == "currency" {
                    "balance"
                } else if from_balance || matches!(unit_str, "credits" | "requests" | "tokens") {
                    "credit"
                } else {
                    "percent"
                };
                let window = item_window_label(item, pool).to_owned();
                let clean_pool_label = pool_label.as_ref().and_then(|label| {
                    if label.eq_ignore_ascii_case(&agent_name)
                        || label.eq_ignore_ascii_case(agent)
                        || label == &window
                    {
                        None
                    } else {
                        Some(label.clone())
                    }
                });
                let fresh = if item["freshness"]["state"].is_string() {
                    matches!(item["freshness"]["state"].as_str(), Some("fresh" | "cached"))
                } else {
                    // Bounded credit balances without explicit window freshness inherit pool fetch freshness.
                    from_balance && quota["fetchedAt"].as_str().is_some()
                };
                raw_rows.push(RawRow {
                    key: format!("{id}/{pool_id}/{item_id}"),
                    account: id.to_owned(),
                    agent: agent.to_owned(),
                    agent_name: agent_name.clone(),
                    raw_alias: raw_alias.clone(),
                    pool_label: clean_pool_label,
                    window,
                    kind,
                    unit: item["unit"].as_str().map(str::to_owned),
                    currency: item["currency"].as_str().map(str::to_owned),
                    remaining,
                    remaining_amount,
                    total_amount,
                    used_amount,
                    pack_count: 1,
                    resets_at: item["resetsAt"].as_str().map(str::to_owned),
                    expires_at: item["expiresAt"].as_str().map(str::to_owned),
                    fresh,
                    fetched_at: item["observedAt"]
                        .as_str()
                        .or_else(|| quota["fetchedAt"].as_str())
                        .map(str::to_owned),
                });
            };

            for item in pool["windows"].as_array().into_iter().flatten() {
                push_item(item, false);
            }
            for item in pool["balances"].as_array().into_iter().flatten() {
                push_item(item, true);
            }
        }
    }

    // Aggregate identical credit package titles within the same account (e.g. 10x identical promo packs)
    // so mini-window credit display remains compact and readable like the main card.
    let mut merged_rows: Vec<RawRow> = Vec::with_capacity(raw_rows.len());
    let mut credit_group_index: HashMap<(String, String, Option<String>), usize> = HashMap::new();
    for row in raw_rows {
        if row.kind == "credit" && row.total_amount.is_some() && row.remaining_amount.is_some() {
            let title_key = row
                .pool_label
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(row.window.as_str())
                .to_owned();
            let dedup_key = (row.account.clone(), title_key, row.unit.clone());
            if let Some(&idx) = credit_group_index.get(&dedup_key) {
                let target = &mut merged_rows[idx];
                let next_rem = target.remaining_amount.unwrap_or(0.0) + row.remaining_amount.unwrap_or(0.0);
                let next_tot = target.total_amount.unwrap_or(0.0) + row.total_amount.unwrap_or(0.0);
                let next_used = target.used_amount.unwrap_or(0.0) + row.used_amount.unwrap_or(0.0);
                target.remaining_amount = Some(next_rem);
                target.total_amount = Some(next_tot);
                target.used_amount = Some(next_used);
                if next_tot > 0.0 {
                    target.remaining = ((next_rem / next_tot * 100.0).clamp(0.0, 100.0) + 0.5).floor();
                }
                target.pack_count += 1;
                target.fresh = target.fresh || row.fresh;
                if let Some(ref exp) = row.expires_at {
                    if target.expires_at.as_deref().is_none_or(|prev| exp.as_str() < prev) {
                        target.expires_at = Some(exp.clone());
                    }
                }
                if let Some(ref rst) = row.resets_at {
                    if target.resets_at.as_deref().is_none_or(|prev| rst.as_str() < prev) {
                        target.resets_at = Some(rst.clone());
                    }
                }
                continue;
            }
            credit_group_index.insert(dedup_key, merged_rows.len());
        }
        merged_rows.push(row);
    }
    let mut raw_rows = merged_rows;

    raw_rows.sort_by(|left, right| {
        let left_rank = if left.kind == "percent" { 0u8 } else { 1u8 };
        let right_rank = if right.kind == "percent" { 0u8 } else { 1u8 };
        left_rank
            .cmp(&right_rank)
            .then_with(|| {
                if left_rank == 0 {
                    left.remaining.total_cmp(&right.remaining)
                } else {
                    collate::compare(&left.agent_name, &right.agent_name)
                        .then_with(|| collate::compare(&left.account, &right.account))
                }
            })
            .then_with(|| {
                collate::compare(
                    left.resets_at
                        .as_deref()
                        .or(left.expires_at.as_deref())
                        .unwrap_or("null"),
                    right
                        .resets_at
                        .as_deref()
                        .or(right.expires_at.as_deref())
                        .unwrap_or("null"),
                )
            })
    });

    // Stable account disambiguation per agent: never duplicate `Agent · Agent`; number colliding accounts.
    let mut agent_accounts: HashMap<&str, Vec<(&str, Option<&str>)>> = HashMap::new();
    for row in &raw_rows {
        let entry = agent_accounts.entry(row.agent.as_str()).or_default();
        if !entry.iter().any(|(acct, _)| *acct == row.account.as_str()) {
            let cleaned = row.raw_alias.as_deref().filter(|alias| {
                !alias.eq_ignore_ascii_case(&row.agent_name)
                    && !alias.eq_ignore_ascii_case(&row.agent)
            });
            entry.push((row.account.as_str(), cleaned));
        }
    }
    let mut resolved_alias: HashMap<(&str, &str), Option<String>> = HashMap::new();
    for (agent, list) in &agent_accounts {
        if list.len() <= 1 {
            if let Some((acct, _)) = list.first() {
                resolved_alias.insert((*agent, *acct), None);
            }
            continue;
        }
        let mut counts: HashMap<Option<&str>, usize> = HashMap::new();
        for (_, alias) in list {
            *counts.entry(*alias).or_insert(0) += 1;
        }
        let mut seq: HashMap<Option<&str>, usize> = HashMap::new();
        for (acct, alias) in list {
            let dup = counts.get(alias).copied().unwrap_or(0) > 1;
            let label = match (alias, dup) {
                (Some(name), false) => Some((*name).to_owned()),
                (Some(name), true) => {
                    let n = seq.entry(*alias).or_insert(0);
                    *n += 1;
                    Some(format!("{name} {n}"))
                }
                (None, _) => {
                    let n = seq.entry(None).or_insert(0);
                    *n += 1;
                    Some(format!("账号 {n}"))
                }
            };
            resolved_alias.insert((*agent, *acct), label);
        }
    }

    raw_rows
        .iter()
        .map(|row| {
            let alias = resolved_alias
                .get(&(row.agent.as_str(), row.account.as_str()))
                .and_then(|v| v.as_deref());
            json!({
                "key": row.key,
                "account": row.account,
                "agent": row.agent,
                "agentName": row.agent_name,
                "alias": alias,
                "poolLabel": row.pool_label,
                "window": row.window,
                "kind": row.kind,
                "unit": row.unit,
                "currency": row.currency,
                "remaining": row.remaining,
                "remainingAmount": row.remaining_amount,
                "totalAmount": row.total_amount,
                "usedAmount": row.used_amount,
                "packCount": if row.pack_count > 1 { Some(row.pack_count) } else { None },
                "resetsAt": row.resets_at,
                "expiresAt": row.expires_at,
                "fresh": row.fresh,
                "fetchedAt": row.fetched_at,
            })
        })
        .collect()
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
    Ok(build_mini_quota_rows(accounts))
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
    animate: Option<bool>,
) -> Result<bool, String> {
    guard(&window)?;
    let state = window.state::<TrayCard>();
    let prev_w = state
        .last_width
        .lock()
        .map(|w| if *w >= 320.0 { *w } else { SINGLE_WIDTH })
        .unwrap_or(SINGLE_WIDTH);
    let prev_h = state
        .last_height
        .lock()
        .map(|h| if *h >= 220.0 { *h } else { 520.0 })
        .unwrap_or(520.0);
    let target_w = width
        .filter(|v| v.is_finite())
        .map(|v| v.ceil().clamp(320.0, 720.0))
        .unwrap_or(prev_w);
    let target_h = if height.is_finite() {
        height.ceil().clamp(220.0, 740.0)
    } else {
        prev_h
    };
    let gen = state.resize_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let should_glide = animate.unwrap_or(false) && (target_w - prev_w).abs() >= 24.0;
    if should_glide {
        let card = window.clone();
        std::thread::spawn(move || {
            const STEPS: usize = 16;
            const FRAME_MS: u64 = 12;
            for step in 1..=STEPS {
                std::thread::sleep(Duration::from_millis(FRAME_MS));
                if card.state::<TrayCard>().resize_gen.load(Ordering::Acquire) != gen {
                    return;
                }
                let t = step as f64 / STEPS as f64;
                // Smooth Apple ease-out cubic (fast start, gentle zero-overshoot settle).
                let ease = 1.0 - (1.0 - t).powi(3);
                let cur_w = prev_w + (target_w - prev_w) * ease;
                let cur_h = prev_h + (target_h - prev_h) * ease;
                let st = card.state::<TrayCard>();
                if let Ok(mut w) = st.last_width.lock() {
                    *w = cur_w;
                }
                if let Ok(mut h) = st.last_height.lock() {
                    *h = cur_h;
                }
                let c = card.clone();
                let is_last = step == STEPS;
                let _ = card.run_on_main_thread(move || {
                    if c.state::<TrayCard>().resize_gen.load(Ordering::Acquire) == gen {
                        let _ = place(&c, cur_w, cur_h, is_last);
                    }
                });
            }
        });
        return Ok(true);
    }
    if let Ok(mut w) = state.last_width.lock() {
        *w = target_w;
    }
    if let Ok(mut h) = state.last_height.lock() {
        *h = target_h;
    }
    place(&window, target_w, target_h, true).map_err(|_| "TRAY_WINDOW_FAILED")?;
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

    #[test]
    fn outer_rect_for_inner_compensates_non_client_frame_without_clipping() {
        let inner_size = PhysicalSize::new(460, 625);
        let inner_pos = PhysicalPosition::new(1448, 390);
        let (outer_size, outer_pos) = outer_rect_for_inner(inner_size, inner_pos, 7, 0, 14, 7);
        assert_eq!(outer_size.width, 474);
        assert_eq!(outer_size.height, 632);
        assert_eq!(outer_pos.x, 1441);
        assert_eq!(outer_pos.y, 390);
        // Resulting client rect remains pixel-exact at inner_pos..inner_pos+inner_size
        assert_eq!(outer_pos.x + 7, inner_pos.x);
        assert_eq!(outer_size.width - 14, inner_size.width);
    }

    #[test]
    fn build_mini_quota_rows_formats_credits_localizes_labels_and_deduplicates_aliases() {
        let accounts = vec![
            json!({
                "id": "wb-1",
                "provider": "workbuddy",
                "alias": "WorkBuddy",
                "quota": {
                    "fetchedAt": "2026-12-02T10:00:00Z",
                    "pools": [{
                        "id": "package-0",
                        "label": "个人月度包",
                        "windows": [{
                            "id": "credits",
                            "label": "周期积分",
                            "unit": "credits",
                            "total": "1200",
                            "remaining": "1056",
                            "resetsAt": "2026-12-31T10:00:00Z",
                            "freshness": { "state": "fresh" }
                        }],
                        "balances": [{
                            "id": "addon",
                            "label": "加油包",
                            "unit": "credits",
                            "total": "500",
                            "remaining": "300",
                            "expiresAt": "2027-01-15T10:00:00Z"
                        }]
                    }]
                }
            }),
            json!({
                "id": "wb-2",
                "provider": "workbuddy",
                "alias": "WorkBuddy",
                "quota": {
                    "fetchedAt": "2026-12-02T10:00:00Z",
                    "pools": [{
                        "id": "package-0",
                        "label": "Pro 月度包",
                        "windows": [{
                            "id": "credits",
                            "label": "周期积分",
                            "unit": "credits",
                            "total": "2000",
                            "remaining": "2000",
                            "resetsAt": "2026-12-31T10:00:00Z",
                            "freshness": { "state": "fresh" }
                        }],
                        "balances": []
                    }]
                }
            }),
            json!({
                "id": "ag-1",
                "provider": "antigravity",
                "alias": "Antigravity",
                "quota": {
                    "fetchedAt": "2026-12-02T10:00:00Z",
                    "pools": [{
                        "id": "main",
                        "label": "Antigravity",
                        "windows": [{
                            "id": "weekly",
                            "label": "Weekly Limit Remaining",
                            "remainingPercent": 29,
                            "freshness": { "state": "fresh" }
                        }, {
                            "id": "5h",
                            "label": "Five Hour Limit Remaining",
                            "remainingPercent": 100,
                            "freshness": { "state": "stale" }
                        }]
                    }]
                }
            }),
        ];
        let rows = build_mini_quota_rows(&accounts);
        // wb-1 has 2 items in pool "个人月度包" (merged into 1 credit row for that pool), wb-2 has 1, ag-1 has 2 percent rows = 4 total.
        assert_eq!(rows.len(), 4);
        // Percentage windows always sort ahead of credit/balance rows, with English labels localized cleanly.
        assert_eq!(rows[0]["kind"], "percent");
        assert_eq!(rows[0]["window"], "每周");
        assert!(rows[0]["alias"].is_null());
        // WorkBuddy duplicate aliases become 账号 1 / 账号 2 (never WorkBuddy · WorkBuddy)
        let wb_rows: Vec<&Value> = rows.iter().filter(|r| r["agent"] == "workbuddy").collect();
        assert_eq!(wb_rows.len(), 2);
        assert!(wb_rows.iter().all(|r| r["alias"] != "WorkBuddy" && r["kind"] == "credit"));
        let wb1 = wb_rows.iter().find(|r| r["account"] == "wb-1").unwrap();
        assert_eq!(wb1["remainingAmount"], 1356.0);
        assert_eq!(wb1["totalAmount"], 1700.0);
        assert_eq!(wb1["packCount"], 2);
        assert_eq!(wb1["poolLabel"], "个人月度包");
    }
}
