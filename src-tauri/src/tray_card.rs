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
        atomic::{AtomicBool, AtomicI64, Ordering},
        Mutex,
    },
};
use tauri::{
    window::Color, AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Rect, Theme,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use usage_engine::{agent_catalog::builtin_agents, collate, time::now_ms};

const PATH: &str = "design/desktop-reference/tray/card.html";
pub const SINGLE_WIDTH: f64 = 520.0;
pub const FIXED_HEIGHT: f64 = 560.0;

#[derive(Default)]
pub struct TrayCard {
    anchor: Mutex<Option<Rect>>,
    opening: AtomicBool,
    pinned: AtomicBool,
    opened_at: AtomicI64,
    closed_at: AtomicI64,
}

pub(crate) fn theme_background(dark: bool) -> Color {
    // Exact Helm window ground `--bg` colors (tokens.css) so there is zero flash on open or theme switch.
    if dark {
        Color(0x08, 0x08, 0x0a, 0xff)
    } else {
        Color(0xec, 0xec, 0xee, 0xff)
    }
}

pub fn close(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let state = app.state::<TrayCard>();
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
    state.pinned.store(false, Ordering::Release);

    let theme = if dark { "dark" } else { "light" };
    let tauri_theme = if dark { Theme::Dark } else { Theme::Light };
    let background = theme_background(dark);
    let result = WebviewWindowBuilder::new(
        app,
        CARD,
        WebviewUrl::App(format!("{PATH}?theme={theme}").into()),
    )
    .title("Helm")
    .inner_size(SINGLE_WIDTH, FIXED_HEIGHT)
    .theme(Some(tauri_theme))
    .background_color(background)
    .decorations(false)
    .shadow(true)
    .resizable(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .initialization_script("document.documentElement.classList.add('tauri-reader');")
    .data_directory(directory.to_path_buf())
    .additional_browser_args(arguments)
    .on_navigation(|url| {
        let allowed_origin = (url.scheme() == "http" && url.host_str() == Some("tauri.localhost"))
            || (url.scheme() == "tauri" && url.host_str() == Some("localhost"));
        allowed_origin && url.path() == format!("/{PATH}")
    })
    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
    .build();
    state.opening.store(false, Ordering::Release);
    let Ok(card) = result else { return };

    #[cfg(windows)]
    crate::app_bus::disable_webview_non_client_region(&card);
    apply_native_chrome(&card, dark);
    #[cfg(windows)]
    if let Ok(hwnd) = card.hwnd() {
        mini_chrome::install(hwnd, dark);
    }
    let _ = place_fixed(&card);
    state.opened_at.store(now_ms(), Ordering::Release);

    let app_events = app.clone();
    card.on_window_event(move |event| {
        if let WindowEvent::Focused(false) = event {
            dismiss_if_unpinned(&app_events);
        }
    });
    let _ = card.show();
    #[cfg(windows)]
    if let Ok(hwnd) = card.hwnd() {
        mini_chrome::focus(hwnd);
    }
    let _ = card.set_focus();
}

pub(crate) fn should_dismiss_on_blur(pinned: bool, elapsed_ms: i64) -> bool {
    !pinned && elapsed_ms >= 250
}

/// Closes the mini window when it is not pinned and past the initial activation grace window.
pub fn dismiss_if_unpinned(app: &AppHandle) {
    if app.get_webview_window(CARD).is_none() {
        return;
    }
    let st = app.state::<TrayCard>();
    let elapsed = now_ms().saturating_sub(st.opened_at.load(Ordering::Acquire));
    if should_dismiss_on_blur(st.pinned.load(Ordering::Acquire), elapsed) {
        close(app);
    }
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
            WindowsAndMessaging::{
                BringWindowToTop, GetClientRect, SetForegroundWindow, SetWindowPos, HTCLIENT,
                NCCALCSIZE_PARAMS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SWP_NOZORDER, WM_ERASEBKGND, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST,
            },
        },
    };

    const SUBCLASS_ID: usize = 2;
    static DARK_MODE: AtomicBool = AtomicBool::new(false);

    fn bg_colorref(dark: bool) -> COLORREF {
        // COLORREF is 0x00BBGGRR matching tokens.css --bg (#08080a dark, #ececee light).
        if dark {
            COLORREF(0x000a_0808)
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
        // Match main window's proven DWM frame handling (`window_shell.rs`): keep WS_THICKFRAME
        // so DWM paints a transparent rounded shadow without a thick solid white dialog frame,
        // and strip only the 1-2px top inset while blocking resize hit-test borders below.
        if msg == WM_NCCALCSIZE && lparam.0 != 0 {
            let rect = if wparam.0 == 0 {
                lparam.0 as *mut RECT
            } else {
                unsafe { std::ptr::addr_of_mut!((*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0]) }
            };
            let proposed_top = unsafe { (*rect).top };
            let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            let client = unsafe { &mut *rect };
            let top_inset = client.top.saturating_sub(proposed_top);
            if result.0 == 0 && (1..=2).contains(&top_inset) {
                client.top = proposed_top;
            }
            return result;
        }
        if msg == WM_NCHITTEST {
            let hit = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
            // Convert resize border hit codes (HTLEFT=10 .. HTBOTTOMRIGHT=17) to HTCLIENT
            // so the popup stays fixed-size while keeping DWM WS_THICKFRAME shadow hygiene.
            if (10..=17).contains(&hit.0) {
                return LRESULT(HTCLIENT as isize);
            }
            return hit;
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
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    pub(super) fn focus(hwnd: HWND) {
        let _ = unsafe { BringWindowToTop(hwnd) };
        let _ = unsafe { SetForegroundWindow(hwnd) };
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
    // COLORREF is 0x00BBGGRR: whisper-quiet outer DWM window seam matching tokens.css --line (#23232a dark, #e5e5e7 light).
    let border_color: u32 = if dark { 0x002a_2323 } else { 0x00e7_e5e5 };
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

fn place_fixed(card: &WebviewWindow) -> tauri::Result<()> {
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
    let max_h = ((f64::from(area.size.height) / scale) - 24.0).clamp(320.0, FIXED_HEIGHT);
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
        SINGLE_WIDTH,
        max_h,
    );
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
        plan: Option<String>,
        status: &'static str,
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
        let plan = account["plan"]
            .as_str()
            .or_else(|| quota["entitlement"]["plan"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let status = if account["errorCode"].as_str().is_some_and(|s| !s.is_empty()) {
            "warn"
        } else {
            "ok"
        };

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
                    let short = label
                        .split(" · ")
                        .next()
                        .unwrap_or(label.as_str())
                        .split(['（', '('])
                        .next()
                        .unwrap_or(label.as_str())
                        .trim();
                    if short.is_empty()
                        || short.eq_ignore_ascii_case(&agent_name)
                        || short.eq_ignore_ascii_case(agent)
                        || short == window.as_str()
                    {
                        None
                    } else {
                        Some(short.to_owned())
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
                    plan: plan.clone(),
                    status,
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
            let balances = pool["balances"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let has_currency_total = balances
                .iter()
                .any(|b| b["unit"].as_str() == Some("currency") && b["id"].as_str() == Some("total"));
            if has_currency_total {
                // Mirror main card (`quota-model.js:figureOf`): pools that report total + component
                // sub-balances (e.g. DeepSeek total/granted/topup) render only the single lead total
                // card in the compact mini-window instead of duplicating 3 cards.
                if let Some(lead) = balances
                    .iter()
                    .find(|b| b["id"].as_str() == Some("total"))
                {
                    push_item(lead, true);
                }
            } else {
                for item in balances {
                    push_item(item, true);
                }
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

    // Compute stable per-agent account aliases BEFORE sorting by volatile remaining percentages,
    // so multi-account numbering (账号 1 / 账号 2) never swaps when quotas fluctuate, and
    // single-account custom aliases (e.g. DeepSeek "API 余额") are preserved cleanly.
    let mut agent_accounts: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    for row in &raw_rows {
        let entry = agent_accounts.entry(row.agent.clone()).or_default();
        if !entry.iter().any(|(acct, _)| acct == &row.account) {
            let cleaned = row
                .raw_alias
                .as_deref()
                .filter(|alias| {
                    !alias.eq_ignore_ascii_case(&row.agent_name)
                        && !alias.eq_ignore_ascii_case(&row.agent)
                })
                .map(str::to_owned);
            entry.push((row.account.clone(), cleaned));
        }
    }
    let mut resolved_alias: HashMap<(String, String), Option<String>> = HashMap::new();
    for (agent, list) in &agent_accounts {
        if list.len() <= 1 {
            if let Some((acct, alias)) = list.first() {
                resolved_alias.insert((agent.clone(), acct.clone()), alias.clone());
            }
            continue;
        }
        let mut counts: HashMap<Option<&str>, usize> = HashMap::new();
        for (_, alias) in list {
            *counts.entry(alias.as_deref()).or_insert(0) += 1;
        }
        let mut seq: HashMap<Option<&str>, usize> = HashMap::new();
        for (acct, alias) in list {
            let alias_ref = alias.as_deref();
            let dup = counts.get(&alias_ref).copied().unwrap_or(0) > 1;
            let label = match (alias_ref, dup) {
                (Some(name), false) => Some(name.to_owned()),
                (Some(name), true) => {
                    let n = seq.entry(alias_ref).or_insert(0);
                    *n += 1;
                    Some(format!("{name} {n}"))
                }
                (None, _) => {
                    let n = seq.entry(None).or_insert(0);
                    *n += 1;
                    Some(format!("账号 {n}"))
                }
            };
            resolved_alias.insert((agent.clone(), acct.clone()), label);
        }
    }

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

    raw_rows
        .iter()
        .map(|row| {
            let alias = resolved_alias
                .get(&(row.agent.clone(), row.account.clone()))
                .and_then(|v| v.as_deref());
            json!({
                "key": row.key,
                "account": row.account,
                "agent": row.agent,
                "agentName": row.agent_name,
                "alias": alias,
                "plan": row.plan,
                "status": row.status,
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
        "drawerOpen": false,
        "widgets": Value::Null,
        "memoryMb": process_memory_mb(),
        "hostMemoryMb": host_process_memory_mb(),
        "theme": if dark { "dark" } else { "light" },
        "mainOpen": app.get_webview_window(MAIN_WINDOW).is_some(),
    }))
}

#[tauri::command]
pub async fn tray_size(
    window: WebviewWindow,
    _height: f64,
    _width: Option<f64>,
    _animate: Option<bool>,
) -> Result<bool, String> {
    guard(&window)?;
    // Mini-window stays at a single unified fixed size to guarantee zero DWM/WebView2 edge tearing.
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
                | "show-projects"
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
pub async fn tray_set_drawer(window: WebviewWindow, _open: bool) -> Result<bool, String> {
    guard(&window)?;
    Ok(false)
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
    fn should_dismiss_on_blur_respects_pin_and_grace_window() {
        assert!(!should_dismiss_on_blur(false, 0));
        assert!(!should_dismiss_on_blur(false, 249));
        assert!(should_dismiss_on_blur(false, 250));
        assert!(should_dismiss_on_blur(false, 1_500));
        assert!(!should_dismiss_on_blur(true, 1_500));
    }

    #[test]
    fn card_position_anchors_fixed_window_cleanly_within_work_area() {
        // Bottom-right taskbar at 125% DPI (scale = 1.25), work area 0..1920 x 0..1030
        let (single_size, single_pos) = card_position_sized(
            1850.0, 1040.0, 24.0, 24.0, 0.0, 0.0, 1920.0, 1030.0, 1.25, SINGLE_WIDTH, FIXED_HEIGHT,
        );
        assert_eq!(single_size.width, (SINGLE_WIDTH * 1.25) as u32);
        assert_eq!(single_size.height, (FIXED_HEIGHT * 1.25) as u32);
        assert!(single_pos.x >= 0 && single_pos.x + single_size.width as i32 <= 1920);
        assert!(single_pos.y >= 0 && single_pos.y + single_size.height as i32 <= 1030);

        // Top taskbar on secondary monitor at (-1920, 0), icon near top edge (y = 10)
        let (_, top_pos) = card_position_sized(
            -1880.0, 10.0, 24.0, 24.0, -1920.0, 40.0, 1920.0, 1040.0, 1.0, SINGLE_WIDTH, FIXED_HEIGHT,
        );
        assert_eq!(top_pos.x, -1910);
        assert_eq!(top_pos.y, 50);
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

    #[test]
    fn build_mini_quota_rows_preserves_single_custom_alias_and_stabilizes_multi_account_order() {
        let accounts = vec![
            json!({
                "id": "ag-first",
                "provider": "antigravity",
                "alias": "Antigravity",
                "quota": {
                    "fetchedAt": "2026-12-06T10:00:00Z",
                    "pools": [{
                        "id": "main",
                        "label": "Antigravity",
                        "windows": [{
                            "id": "w5h",
                            "label": "5 小时",
                            "remainingPercent": 80,
                            "freshness": { "state": "fresh" }
                        }]
                    }]
                }
            }),
            json!({
                "id": "ag-second",
                "provider": "antigravity",
                "alias": "Antigravity",
                "quota": {
                    "fetchedAt": "2026-12-06T10:00:00Z",
                    "pools": [{
                        "id": "main",
                        "label": "Antigravity",
                        "windows": [{
                            "id": "w5h",
                            "label": "5 小时",
                            "remainingPercent": 12,
                            "freshness": { "state": "fresh" }
                        }]
                    }]
                }
            }),
            json!({
                "id": "ds-only",
                "provider": "deepseek",
                "alias": "API 余额",
                "quota": {
                    "fetchedAt": "2026-12-06T10:00:00Z",
                    "pools": [{
                        "id": "wallet",
                        "label": "账户余额",
                        "windows": [],
                        "balances": [{
                            "id": "usd",
                            "label": "美元余额",
                            "unit": "currency",
                            "currency": "USD",
                            "remaining": "18.40"
                        }]
                    }]
                }
            }),
        ];
        let rows = build_mini_quota_rows(&accounts);
        // Even though ag-second has lower remaining (12% < 80%) and sorts first,
        // numbering must follow original account order (ag-first = 账号 1, ag-second = 账号 2).
        assert_eq!(rows[0]["account"], "ag-second");
        assert_eq!(rows[0]["alias"], "账号 2");
        assert_eq!(rows[1]["account"], "ag-first");
        assert_eq!(rows[1]["alias"], "账号 1");
        // Single-account custom alias is preserved (not wiped to null).
        let ds = rows.iter().find(|r| r["account"] == "ds-only").unwrap();
        assert_eq!(ds["alias"], "API 余额");
    }
}
