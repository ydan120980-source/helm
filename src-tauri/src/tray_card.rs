use crate::quota_host::QuotaHost;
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
    window::Color, AppHandle, Manager, PhysicalPosition, PhysicalSize, Rect, Theme, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use usage_engine::time::now_ms;

pub const CARD: &str = "tray-card";
const PATH: &str = "design/desktop-reference/tray/card.html";
const WIDTH: f64 = 340.0;

#[derive(Default)]
pub struct TrayCard {
    anchor: Mutex<Option<Rect>>,
    opening: AtomicBool,
    focused: AtomicBool,
    closed_at: AtomicI64,
}

pub fn close(app: &AppHandle) {
    if let Some(card) = app.get_webview_window(CARD) {
        let state = app.state::<TrayCard>();
        state.focused.store(false, Ordering::Release);
        state.closed_at.store(now_ms(), Ordering::Release);
        let _ = card.destroy();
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

pub fn toggle(app: &AppHandle, anchor: Rect, directory: &Path, arguments: &str) {
    let state = app.state::<TrayCard>();
    if app.get_webview_window(CARD).is_some() {
        close(app);
        return;
    }
    if now_ms().saturating_sub(state.closed_at.load(Ordering::Acquire)) < 250
        || state.opening.swap(true, Ordering::AcqRel)
    {
        return;
    }
    if let Ok(mut saved) = state.anchor.lock() {
        *saved = Some(anchor);
    }
    let main_theme = app
        .get_webview_window("main")
        .and_then(|window| window.theme().ok());
    let persisted = app
        .try_state::<crate::desktop_shell::DesktopShell>()
        .and_then(|shell| shell.theme());
    let dark = resolve_dark_theme(
        main_theme,
        persisted.as_deref(),
        quota_engine::windows_startup::system_uses_dark_theme(),
    );
    let theme = if dark { "dark" } else { "light" };
    let tauri_theme = if dark { Theme::Dark } else { Theme::Light };
    let background = if dark {
        Color(0x16, 0x16, 0x15, 0xff)
    } else {
        Color(0xfa, 0xf8, 0xf5, 0xff)
    };
    let result = WebviewWindowBuilder::new(
        app,
        CARD,
        WebviewUrl::App(format!("{PATH}?theme={theme}").into()),
    )
    .title("Helm")
    .inner_size(WIDTH, 240.0)
    .theme(Some(tauri_theme))
    .background_color(background)
    .decorations(false)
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
    let _ = place(&card, 240.0);
    let app = app.clone();
    card.on_window_event(move |event| match event {
        WindowEvent::Focused(true) => app
            .state::<TrayCard>()
            .focused
            .store(true, Ordering::Release),
        WindowEvent::Focused(false) if app.state::<TrayCard>().focused.load(Ordering::Acquire) => {
            close(&app)
        }
        _ => {}
    });
    let _ = card.show();
    let _ = card.set_focus();
}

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
    let (width, height) = (WIDTH * scale, logical_height * scale);
    let gap = 8.0 * scale;
    let x = (icon_x + icon_w / 2.0 - width / 2.0)
        .max(area_x + gap)
        .min(area_x + area_w - width - gap);
    let above = icon_y - height - gap;
    let y = (if above >= area_y {
        above
    } else {
        icon_y + icon_h + gap
    })
    .max(area_y + gap)
    .min(area_y + area_h - height - gap);
    (
        PhysicalSize::new(width.round() as u32, height.round() as u32),
        PhysicalPosition::new(x.round() as i32, y.round() as i32),
    )
}

fn place(card: &WebviewWindow, height: f64) -> tauri::Result<()> {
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
    let (phys_size, phys_pos) = card_position(
        icon.x,
        icon.y,
        size.width,
        size.height,
        f64::from(area.position.x),
        f64::from(area.position.y),
        f64::from(area.size.width),
        f64::from(area.size.height),
        scale,
        height,
    );
    card.set_size(phys_size)?;
    card.set_position(phys_pos)
}

fn guard(card: &WebviewWindow) -> Result<(), String> {
    if card.label() == CARD {
        Ok(())
    } else {
        Err("IPC_SENDER_REJECTED".to_owned())
    }
}

#[tauri::command]
pub fn tray_rows(window: WebviewWindow) -> Result<Value, String> {
    guard(&window)?;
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
    let result: Vec<_> = rows.iter().take(6).map(|row| json!({
        "agent":row.agent,"agentName":row.agent_name,
        "alias":if duplicates.get(row.agent).is_some_and(|ids| ids.len()>1) {row.alias} else {None},
        "window":row.window,"remaining":row.remaining,"resetsAt":row.resets_at,"fresh":row.fresh
    })).collect();
    Ok(json!({"rows":result,"more":rows.len().saturating_sub(6)}))
}

#[tauri::command]
pub async fn tray_size(window: WebviewWindow, height: f64) -> Result<bool, String> {
    guard(&window)?;
    place(&window, height.ceil().clamp(120.0, 640.0)).map_err(|_| "TRAY_WINDOW_FAILED")?;
    Ok(true)
}

#[tauri::command]
pub async fn tray_open(window: WebviewWindow, command: Option<String>) -> Result<bool, String> {
    guard(&window)?;
    if command
        .as_deref()
        .is_some_and(|command| !matches!(command, "show-quota" | "show-connect"))
    {
        return Err("IPC_SENDER_REJECTED".to_owned());
    }
    let app = window.app_handle();
    close(app);
    crate::reader::schedule_open_command(app, command);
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
        // When main window is alive, its explicit theme wins
        assert!(resolve_dark_theme(Some(Theme::Dark), Some("light"), false));
        assert!(!resolve_dark_theme(Some(Theme::Light), Some("dark"), true));

        // When main window is destroyed (None), persisted DesktopShell theme wins
        assert!(resolve_dark_theme(None, Some("dark"), false));
        assert!(!resolve_dark_theme(None, Some("light"), true));

        // When main window is destroyed and no persisted theme is stored yet, OS dark theme fallback applies
        assert!(resolve_dark_theme(None, None, true));
        assert!(!resolve_dark_theme(None, None, false));
    }

    #[test]
    fn card_position_clamps_within_work_area_across_dpi_and_taskbar_edges() {
        // Bottom-right taskbar at 125% DPI (scale = 1.25), work area 0..1920 x 0..1030
        let (size, pos) = card_position(1850.0, 1040.0, 24.0, 24.0, 0.0, 0.0, 1920.0, 1030.0, 1.25, 240.0);
        assert_eq!(size.width, 425); // 340 * 1.25
        assert_eq!(size.height, 300); // 240 * 1.25
        // Clamped to right edge minus gap (1920 - 425 - 10 = 1485)
        assert_eq!(pos.x, 1485);
        // Placed above tray icon and clamped within work area bottom (1030 - 300 - 10 = 720)
        assert_eq!(pos.y, 720);

        // Top taskbar on secondary monitor at (-1920, 0), icon near top edge (y = 10)
        let (_, top_pos) = card_position(-1880.0, 10.0, 24.0, 24.0, -1920.0, 40.0, 1920.0, 1040.0, 1.0, 200.0);
        // Above would be 10 - 200 - 8 = -198 < 40, so places below icon: max(10 + 24 + 8, 40 + 8) = 48
        assert_eq!(top_pos.x, -1912);
        assert_eq!(top_pos.y, 48);
    }
}
