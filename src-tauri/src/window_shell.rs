use serde::{Deserialize, Serialize};
#[cfg(windows)]
use tauri::Manager;
use tauri::{
    menu::{MenuBuilder, MenuEvent, MenuItem},
    Emitter, Theme, WebviewWindow, Window,
};

#[cfg(windows)]
mod native_frame {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                IsIconic, IsZoomed, SetWindowPos, NCCALCSIZE_PARAMS, SWP_FRAMECHANGED,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_NCCALCSIZE,
                WM_NCDESTROY,
            },
        },
    };

    const FRAME: usize = 1;

    struct Registration(Option<HWND>);

    impl Drop for Registration {
        fn drop(&mut self) {
            if let Some(window) = self.0 {
                // SAFETY: Registration is scoped to the owning UI thread and the live HWND.
                let _ = unsafe { RemoveWindowSubclass(window, Some(frame), FRAME) };
            }
        }
    }

    unsafe extern "system" fn frame(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_NCDESTROY {
            drop(Registration(Some(window)));
        }
        // SAFETY: Windows calls this procedure with its live window and message parameters.
        if message == WM_NCCALCSIZE && lparam.0 != 0
            && unsafe { !IsZoomed(window).as_bool() && !IsIconic(window).as_bool() }
        {
            let rect = if wparam.0 == 0 {
                lparam.0 as *mut RECT
            } else {
                // SAFETY: The TRUE form supplies a valid NCCALCSIZE_PARAMS for this call.
                unsafe { std::ptr::addr_of_mut!((*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0]) }
            };
            // SAFETY: Both forms supply a writable message-scoped RECT. No borrow spans dispatch.
            let proposed_top = unsafe { (*rect).top };
            // SAFETY: Forward the original window message to the next procedure.
            let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
            // SAFETY: The message RECT remains live until this callback returns.
            let client = unsafe { &mut *rect };
            let top_inset = client.top.saturating_sub(proposed_top);
            if result.0 == 0 && (1..=2).contains(&top_inset) {
                // Preserve the client size while aligning its first row with the overlay title bar.
                client.top = proposed_top;
                client.bottom = client.bottom.saturating_sub(top_inset);
            }
            return result;
        }
        // SAFETY: Forward the unchanged parameters along the registered window's subclass chain.
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }

    pub(super) fn install(window: HWND) -> bool {
        // SAFETY: The caller runs on the window's UI thread and owns the live HWND.
        // The callback removes itself at WM_NCDESTROY. It carries no borrowed data.
        if !unsafe { SetWindowSubclass(window, Some(frame), FRAME, 0) }.as_bool() {
            return false;
        }
        let mut registration = Registration(Some(window));
        // SAFETY: A frame recalculation keeps the existing position, size and stacking order.
        if unsafe {
            SetWindowPos(window, None, 0, 0, 0, 0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER)
        }.is_err() {
            return false;
        }
        registration.0 = None;
        true
    }
}

#[cfg(windows)]
pub(crate) fn show_main(window: &WebviewWindow) -> tauri::Result<()> {
    let owned = window.clone();
    window.run_on_main_thread(move || {
        if !owned.hwnd().is_ok_and(native_frame::install) {
            eprintln!("WINDOW_FRAME_SETUP_FAILED");
        }
        if matches!(owned.is_maximized(), Ok(false)) {
            let monitor = owned.current_monitor().ok().flatten()
                .or_else(|| owned.primary_monitor().ok().flatten());
            if let (Some(monitor), Ok(outer)) = (monitor, owned.outer_size()) {
                let area = monitor.work_area();
                // Clamp initial window dimensions to monitor work area so 1080p @ 150%/200% DPI never clips.
                let max_w = area.size.width.saturating_sub(24).max(640);
                let max_h = area.size.height.saturating_sub(24).max(480);
                let mut target_w = outer.width;
                let mut target_h = outer.height;
                if target_w > max_w || target_h > max_h {
                    target_w = target_w.min(max_w);
                    target_h = target_h.min(max_h);
                    let _ = owned.set_size(tauri::PhysicalSize::new(target_w, target_h));
                }
                let x = area.position.x + (area.size.width.saturating_sub(target_w) / 2) as i32;
                let y = area.position.y + (area.size.height.saturating_sub(target_h) / 2) as i32;
                if owned.set_position(tauri::PhysicalPosition::new(x, y)).is_err() {
                    eprintln!("WINDOW_POSITION_FAILED");
                }
            }
        }
        if owned.show().and_then(|()| owned.set_focus()).is_err() {
            eprintln!("WINDOW_SHOW_FAILED");
        }
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub focused: bool,
    pub maximized: bool,
}

#[tauri::command]
pub fn desktop_state(window: WebviewWindow) -> Result<WindowState, String> {
    Ok(WindowState {
        focused: window.is_focused().map_err(rejected)?,
        maximized: window.is_maximized().map_err(rejected)?,
    })
}

pub fn publish_state(window: &Window) {
    if let (Ok(focused), Ok(maximized)) = (window.is_focused(), window.is_maximized()) {
        #[cfg(windows)]
        if matches!(window.is_minimized(), Ok(false)) {
            if let Err(code) = window
                .state::<crate::desktop_shell::DesktopShell>()
                .remember_maximized(maximized)
            {
                eprintln!("{code}");
            }
        }
        let _ = window.emit("window:state", WindowState { focused, maximized });
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptionAction {
    Minimize,
    ToggleMaximize,
    Close,
    Drag,
}

#[tauri::command]
pub async fn desktop_caption(window: WebviewWindow, action: CaptionAction) -> Result<(), String> {
    match action {
        CaptionAction::Minimize => window.minimize(),
        CaptionAction::ToggleMaximize => {
            if window.is_maximized().map_err(rejected)? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        CaptionAction::Close => window.close(),
        CaptionAction::Drag => window.start_dragging(),
    }
    .map_err(rejected)
}

#[tauri::command]
pub fn desktop_theme(window: WebviewWindow, value: String) -> Result<bool, String> {
    let theme = match value.as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        "system" => None,
        _ => return Err("WINDOW_ACTION_REJECTED".to_owned()),
    };
    window.set_theme(theme).map_err(rejected)?;
    #[cfg(windows)]
    {
        let dark_now = match value.as_str() {
            "dark" => true,
            "light" => false,
            _ => crate::tray_card::current_dark_theme(window.app_handle()),
        };
        let _ = window.set_background_color(Some(crate::tray_card::theme_background(dark_now)));
    }
    #[cfg(windows)]
    if matches!(value.as_str(), "light" | "dark" | "system") {
        if let Err(code) = window
            .state::<crate::desktop_shell::DesktopShell>()
            .remember_theme(&value)
        {
            eprintln!("{code}");
        }
    }
    #[cfg(windows)]
    {
        crate::app_bus::sync_dock_bar(window.app_handle());
        crate::tray_card::sync_theme(window.app_handle());
    }
    Ok(true)
}

const STATISTICS: &[(&str, &str, Option<&str>)] = &[
    ("refresh", "刷新当前页面", Some("Ctrl+R")),
    ("export", "导出统计…", Some("Ctrl+E")),
];
const APPEARANCE: &[(&str, &str, Option<&str>)] = &[
    ("sidebar", "显示 / 隐藏侧栏", Some("Ctrl+B")),
    ("summary", "显示 / 隐藏概要", Some("Ctrl+Shift+B")),
    ("theme", "切换深浅外观", None),
    ("settings", "设置", Some("Ctrl+,")),
];

fn rejected(_: tauri::Error) -> String {
    "WINDOW_ACTION_REJECTED".to_owned()
}

#[tauri::command]
pub async fn desktop_menu(window: WebviewWindow, name: String) -> Result<bool, String> {
    let groups = match name.as_str() {
        "app" => &[STATISTICS, APPEARANCE][..],
        "statistics" => &[STATISTICS][..],
        "appearance" => &[APPEARANCE][..],
        _ => return Err("WINDOW_ACTION_REJECTED".to_owned()),
    };
    let mut menu = MenuBuilder::new(&window);
    #[cfg(windows)]
    if name == "app" {
        menu = menu.item(
            &MenuItem::with_id(
                &window,
                "shell-import-legacy",
                "导入旧版账户…",
                true,
                None::<&str>,
            )
            .map_err(rejected)?,
        );
        menu = menu.separator();
    }
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            menu = menu.separator();
        }
        for &(id, title, accelerator) in *group {
            let item = MenuItem::with_id(&window, format!("shell-{id}"), title, true, accelerator)
                .map_err(rejected)?;
            menu = menu.item(&item);
        }
    }
    window
        .popup_menu(&menu.build().map_err(rejected)?)
        .map_err(rejected)?;
    Ok(true)
}

pub fn menu_event(window: &Window, event: MenuEvent) {
    #[cfg(windows)]
    if event.id().as_ref() == "shell-import-legacy" {
        crate::app_bus::select_legacy(window.app_handle());
        return;
    }
    if let Some(command) = event.id().as_ref().strip_prefix("shell-") {
        let _ = window.emit("window:command", command);
    }
}
