//! Pure Win32 native taskbar Dock quota pill (zero WebView2, zero GPU process, ~0.4 MB RAM).
//!
//! Displays 1 pinned quota window as a compact single-line chip (`[Mark] 36%`) or
//! 2 pinned quota windows as a stacked two-line chip (`[Mark] 5 小时 36% / 每周 62%`)
//! directly beside the Windows 11 system tray. Hidden with zero timers when 0 windows are pinned.

use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, AtomicIsize, Ordering},
    Arc, Mutex,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockItem {
    pub key: String,
    pub agent: String,
    pub agent_name: String,
    pub window: String,
    pub remaining: i32,
    pub fresh: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DockSnapshot {
    pub items: Vec<DockItem>,
    pub dark: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockGeometry {
    pub logical_width: i32,
    pub logical_height: i32,
    pub dual_line: bool,
    pub same_agent: bool,
}

/// Computes logical chip size from pinned items; returns `None` when empty (chip stays hidden).
pub fn compute_dock_geometry(items: &[DockItem]) -> Option<DockGeometry> {
    match items.len() {
        0 => None,
        1 => Some(DockGeometry {
            logical_width: 76,
            logical_height: 30,
            dual_line: false,
            same_agent: true,
        }),
        _ => {
            let same_agent = items[0].agent == items[1].agent;
            let max_label_chars = items
                .iter()
                .take(2)
                .map(|item| {
                    let label = if same_agent {
                        short_window_label(&item.window)
                    } else {
                        short_agent_label(&item.agent_name)
                    };
                    label.chars().count()
                })
                .max()
                .unwrap_or(2);
            let width = (92 + (max_label_chars as i32) * 9).clamp(112, 152);
            Some(DockGeometry {
                logical_width: width,
                logical_height: 34,
                dual_line: true,
                same_agent,
            })
        }
    }
}

pub fn short_window_label(window: &str) -> String {
    let trimmed = window.trim();
    match trimmed {
        "每周统一额度" | "Weekly Limit Remaining" | "weekly" | "Weekly" => "每周".to_owned(),
        "周期积分" => "周期".to_owned(),
        "5 小时" | "5h" | "Session" => "5 小时".to_owned(),
        _ => trimmed.chars().take(5).collect(),
    }
}

pub fn short_agent_label(name: &str) -> String {
    let first = name.split([' ', '·', '-']).next().unwrap_or(name).trim();
    if first.chars().count() > 6 {
        first.chars().take(6).collect()
    } else {
        first.to_owned()
    }
}

/// Palette C Agent identity colors matching `design/desktop-reference/tokens.css`.
pub fn agent_rgb(agent: &str, dark: bool) -> (u8, u8, u8) {
    match (agent, dark) {
        ("codex", false) => (0x33, 0x91, 0xe7),
        ("codex", true) => (0x73, 0xb6, 0xfa),
        ("claude", false) => (0xda, 0x67, 0x3d),
        ("claude", true) => (0xf2, 0x96, 0x76),
        ("cursor", false) => (0xa5, 0x71, 0xd7),
        ("cursor", true) => (0xc5, 0x9c, 0xef),
        ("workbuddy", false) => (0x19, 0xad, 0x84),
        ("workbuddy", true) => (0x6e, 0xcd, 0xab),
        ("antigravity", false) => (0x61, 0xb4, 0x4f),
        ("antigravity", true) => (0x93, 0xd5, 0x85),
        ("deepseek", false) => (0x7b, 0x74, 0xdd),
        ("deepseek", true) => (0x9e, 0x9c, 0xf3),
        ("gemini", false) => (0xc6, 0x65, 0xb1),
        ("gemini", true) => (0xe2, 0x92, 0xcf),
        ("zcode", false) => (0x00, 0xa5, 0xbe),
        ("zcode", true) => (0x33, 0xc6, 0xd9),
        ("mimo", false) => (0xd9, 0x88, 0x00),
        ("mimo", true) => (0xf2, 0xb3, 0x66),
        ("copilot", false) => (0x78, 0x8b, 0xc5),
        ("copilot", true) => (0xa1, 0xb5, 0xf2),
        (_, false) => (0x5b, 0x98, 0xfa),
        (_, true) => (0x95, 0xb4, 0xe5),
    }
}

pub fn agent_monogram(agent: &str) -> &'static str {
    match agent {
        "codex" => "C",
        "claude" => "A",
        "antigravity" => "G",
        "cursor" => "U",
        "workbuddy" => "W",
        "deepseek" => "D",
        "gemini" => "M",
        "opencode" => "O",
        "zcode" => "Z",
        "mimo" => "I",
        "copilot" => "P",
        "qwen" => "Q",
        "kimi" => "K",
        _ => "H",
    }
}

/// Computes physical screen position on a Windows taskbar (horizontal or vertical) beside the tray.
pub fn compute_taskbar_dock_pos(
    taskbar_left: i32,
    taskbar_top: i32,
    taskbar_right: i32,
    taskbar_bottom: i32,
    tray_left: Option<i32>,
    chip_w: i32,
    chip_h: i32,
    gap: i32,
) -> (i32, i32) {
    let bar_w = (taskbar_right - taskbar_left).max(1);
    let bar_h = (taskbar_bottom - taskbar_top).max(1);
    if bar_h > bar_w {
        // Vertical taskbar (left or right edge): place neatly beside its bottom corner.
        let x = if taskbar_left > 0 {
            (taskbar_left - chip_w - gap).max(gap)
        } else {
            taskbar_right + gap
        };
        let y = (taskbar_bottom - chip_h - gap).max(taskbar_top + gap);
        return (x, y);
    }
    let anchor_right = tray_left.unwrap_or(taskbar_right - gap);
    let x = (anchor_right - chip_w - gap)
        .max(taskbar_left + gap)
        .min((taskbar_right - chip_w - gap).max(taskbar_left));
    let y = taskbar_top + (bar_h.max(chip_h) - chip_h) / 2;
    (x, y)
}

#[derive(Clone)]
pub struct DockCallbacks {
    pub on_click: Arc<dyn Fn(i32, i32, i32, i32) + Send + Sync>,
    pub on_open_main: Arc<dyn Fn() + Send + Sync>,
    pub on_hide_dock: Arc<dyn Fn() + Send + Sync>,
    pub on_quit: Arc<dyn Fn() + Send + Sync>,
    pub on_theme_change: Arc<dyn Fn() + Send + Sync>,
}

pub struct DockBar {
    state: Arc<Mutex<DockSnapshot>>,
    hwnd: Arc<AtomicIsize>,
    closed: Arc<AtomicBool>,
}

impl DockBar {
    pub fn disabled() -> Self {
        Self {
            state: Arc::new(Mutex::new(DockSnapshot::default())),
            hwnd: Arc::new(AtomicIsize::new(0)),
            closed: Arc::new(AtomicBool::new(true)),
        }
    }

    #[cfg(windows)]
    pub fn start(callbacks: DockCallbacks) -> Self {
        let state = Arc::new(Mutex::new(DockSnapshot::default()));
        let hwnd = Arc::new(AtomicIsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let t_state = state.clone();
        let t_hwnd = hwnd.clone();
        let t_closed = closed.clone();
        let _ = std::thread::Builder::new()
            .name("helm-dock-bar".into())
            .spawn(move || win32::run_loop(t_state, t_hwnd, t_closed, callbacks));
        Self {
            state,
            hwnd,
            closed,
        }
    }

    #[cfg(not(windows))]
    pub fn start(_callbacks: DockCallbacks) -> Self {
        Self::disabled()
    }

    pub fn update(&self, snapshot: DockSnapshot) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let changed = {
            let Ok(mut slot) = self.state.lock() else {
                return;
            };
            if *slot == snapshot {
                false
            } else {
                *slot = snapshot;
                true
            }
        };
        if changed {
            #[cfg(windows)]
            win32::post_update(self.hwnd.load(Ordering::Acquire));
        }
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(windows)]
        win32::post_close(self.hwnd.load(Ordering::Acquire));
    }
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
            Graphics::Gdi::{
                CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
                GetDC, GetDeviceCaps, ReleaseDC, SelectObject, SetBkColor, SetBkMode, SetTextColor,
                AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO,
                BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
                DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
                DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_MEDIUM, FW_SEMIBOLD, HBITMAP,
                HDC, HFONT, LOGPIXELSX, OPAQUE, OUT_DEFAULT_PRECIS, TRANSPARENT,
            },
            UI::{
                HiDpi::GetDpiForWindow,
                Shell::{SHAppBarMessage, ABM_GETTASKBARPOS, APPBARDATA},
                WindowsAndMessaging::{
                    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                    DestroyWindow, DispatchMessageW, FindWindowExW, FindWindowW, GetCursorPos,
                    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, KillTimer,
                    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
                    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
                    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
                    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST,
                    IDC_HAND, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN, SM_CYSCREEN,
                    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
                    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, ULW_ALPHA, WM_APP, WM_CLOSE,
                    WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONUP, WM_MOUSEMOVE,
                    WM_NCDESTROY, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW,
                    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
                },
            },
        },
    };

    const WM_APP_UPDATE: u32 = WM_APP + 1;
    const TIMER_SYNC: usize = 1;
    const CMD_OPEN: u32 = 1001;
    const CMD_HIDE: u32 = 1002;
    const CMD_QUIT: u32 = 1003;

    struct WindowCtx {
        state: Arc<Mutex<DockSnapshot>>,
        callbacks: DockCallbacks,
        hovered: bool,
        last_rect: Option<(i32, i32, i32, i32)>,
        visible: bool,
        taskbar_created: u32,
    }

    pub(super) fn post_update(raw: isize) {
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: Posting a private WM_APP message to our own live HWND is thread-safe.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_UPDATE, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(super) fn post_close(raw: isize) {
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }

    pub(super) fn run_loop(
        state: Arc<Mutex<DockSnapshot>>,
        hwnd_slot: Arc<AtomicIsize>,
        closed: Arc<AtomicBool>,
        callbacks: DockCallbacks,
    ) {
        let class_name = w!("HelmDockQuotaBarClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hCursor: unsafe { LoadCursorW(None, IDC_HAND).unwrap_or_default() },
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };

        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let ctx = Box::new(WindowCtx {
            state,
            callbacks,
            hovered: false,
            last_rect: None,
            visible: false,
            taskbar_created,
        });
        let ctx_ptr = Box::into_raw(ctx);

        let Ok(hwnd) = (unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class_name,
                w!("Helm Dock"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }) else {
            unsafe { drop(Box::from_raw(ctx_ptr)) };
            return;
        };

        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize) };
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);

        if closed.load(Ordering::Acquire) {
            let _ = unsafe { DestroyWindow(hwnd) };
        } else {
            // Paint immediately if pins were already loaded before the window registered.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_UPDATE, WPARAM(0), LPARAM(0)) };
        }

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }

        hwnd_slot.store(0, Ordering::Release);
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowCtx;
        if ptr.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_NCDESTROY {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let ctx = unsafe { &mut *ptr };

        if ctx.taskbar_created != 0 && msg == ctx.taskbar_created {
            ctx.last_rect = None;
            ctx.visible = false;
            sync_window(hwnd, ctx, true);
            return LRESULT(0);
        }

        match msg {
            WM_APP_UPDATE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                sync_window(hwnd, ctx, true);
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                (ctx.callbacks.on_theme_change)();
                sync_window(hwnd, ctx, true);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_SYNC => {
                sync_window(hwnd, ctx, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if !ctx.hovered {
                    ctx.hovered = true;
                    sync_window(hwnd, ctx, true);
                    // Short one-shot check to clear hover state cleanly once cursor leaves.
                    unsafe { SetTimer(Some(hwnd), 2, 140, None) };
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == 2 => {
                let mut pt = POINT::default();
                let mut rect = RECT::default();
                let still_inside = unsafe { GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut rect).is_ok() }
                    && pt.x >= rect.left
                    && pt.x <= rect.right
                    && pt.y >= rect.top
                    && pt.y <= rect.bottom;
                if !still_inside {
                    let _ = unsafe { KillTimer(Some(hwnd), 2) };
                    if ctx.hovered {
                        ctx.hovered = false;
                        sync_window(hwnd, ctx, true);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rect).is_ok() } {
                    (ctx.callbacks.on_click)(
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                    );
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                show_context_menu(hwnd, &ctx.callbacks);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_SYNC) };
                let _ = unsafe { KillTimer(Some(hwnd), 2) };
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn show_context_menu(hwnd: HWND, callbacks: &DockCallbacks) {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let _ = unsafe { AppendMenuW(menu, MF_STRING, CMD_OPEN as usize, w!("打开 Helm 主窗口")) };
        let _ = unsafe { AppendMenuW(menu, MF_STRING, CMD_HIDE as usize, w!("隐藏任务栏额度条")) };
        let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
        let _ = unsafe { AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("退出 Helm")) };
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(hwnd) };
        let cmd = unsafe {
            TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(menu) };
        match cmd.0 as u32 {
            CMD_OPEN => (callbacks.on_open_main)(),
            CMD_HIDE => (callbacks.on_hide_dock)(),
            CMD_QUIT => (callbacks.on_quit)(),
            _ => {}
        }
    }

    fn taskbar_and_tray_rects() -> (RECT, Option<RECT>) {
        let tray_wnd = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok();
        if let Some(bar) = tray_wnd {
            let mut bar_rect = RECT::default();
            if unsafe { GetWindowRect(bar, &mut bar_rect).is_ok() }
                && (((bar_rect.right - bar_rect.left) > 100 && (bar_rect.bottom - bar_rect.top) >= 24)
                    || ((bar_rect.bottom - bar_rect.top) > 100 && (bar_rect.right - bar_rect.left) >= 40))
            {
                let notify =
                    unsafe { FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), PCWSTR::null()) }
                        .ok();
                let notify_rect = notify.and_then(|n| {
                    let mut r = RECT::default();
                    unsafe { GetWindowRect(n, &mut r).is_ok() }.then_some(r)
                });
                return (bar_rect, notify_rect);
            }
        }
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } != 0
            && (abd.rc.right - abd.rc.left) > 100
        {
            return (abd.rc, None);
        }
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
        (
            RECT {
                left: 0,
                top: sh - 48,
                right: sw,
                bottom: sh,
            },
            None,
        )
    }

    fn sync_window(hwnd: HWND, ctx: &mut WindowCtx, force_paint: bool) {
        let snapshot = match ctx.state.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        let Some(geom) = compute_dock_geometry(&snapshot.items) else {
            if ctx.visible {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_SYNC) };
                let _ = unsafe { KillTimer(Some(hwnd), 2) };
                ctx.visible = false;
                ctx.hovered = false;
                ctx.last_rect = None;
            }
            return;
        };

        let win_dpi = unsafe { GetDpiForWindow(hwnd) };
        let dpi: f64 = if win_dpi >= 96 {
            win_dpi as f64
        } else {
            let screen_dc = unsafe { GetDC(Some(hwnd)) };
            if !screen_dc.is_invalid() {
                let v = unsafe { GetDeviceCaps(Some(screen_dc), LOGPIXELSX) };
                let _ = unsafe { ReleaseDC(Some(hwnd), screen_dc) };
                v.max(96) as f64
            } else {
                96.0
            }
        };
        let scale: f64 = dpi / 96.0;
        let chip_w = (geom.logical_width as f64 * scale).round() as i32;
        let chip_h = (geom.logical_height as f64 * scale).round() as i32;
        let gap = (6.0 * scale).round() as i32;

        let (bar_rect, notify_rect) = taskbar_and_tray_rects();
        let (x, y) = compute_taskbar_dock_pos(
            bar_rect.left,
            bar_rect.top,
            bar_rect.right,
            bar_rect.bottom,
            notify_rect.map(|r| r.left),
            chip_w,
            chip_h,
            gap,
        );
        let target_rect = (x, y, chip_w, chip_h);
        if !force_paint && ctx.visible && ctx.last_rect == Some(target_rect) {
            // Re-assert HWND_TOPMOST without repainting so taskbar clicks never bury the chip.
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )
            };
            return;
        }
        ctx.last_rect = Some(target_rect);

        paint_layered(hwnd, &snapshot, geom, chip_w, chip_h, scale, x, y, ctx.hovered);

        let flags = if ctx.visible {
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE
        } else {
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE
        };
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, chip_w, chip_h, flags) };
        if !ctx.visible {
            unsafe { SetTimer(Some(hwnd), TIMER_SYNC, 4000, None) };
            ctx.visible = true;
        }
    }

    fn blend_pixel(buf: &mut [u32], w: i32, h: i32, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= w || y >= h || a == 0 {
            return;
        }
        let idx = (y * w + x) as usize;
        let dst = buf[idx];
        let da = ((dst >> 24) & 0xff) as f32 / 255.0;
        let dr = ((dst >> 16) & 0xff) as f32;
        let dg = ((dst >> 8) & 0xff) as f32;
        let db = (dst & 0xff) as f32;

        let sa = a as f32 / 255.0;
        let inv = 1.0 - sa;
        let out_a = sa + da * inv;
        let out_r = (r as f32 * sa + dr * inv).clamp(0.0, 255.0) as u32;
        let out_g = (g as f32 * sa + dg * inv).clamp(0.0, 255.0) as u32;
        let out_b = (b as f32 * sa + db * inv).clamp(0.0, 255.0) as u32;
        let out_a_u8 = (out_a * 255.0).round().clamp(0.0, 255.0) as u32;
        buf[idx] = (out_a_u8 << 24) | (out_r << 16) | (out_g << 8) | out_b;
    }

    fn sdf_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5 - r;
        let hh = (y1 - y0) * 0.5 - r;
        let dx = (px - cx).abs() - hw;
        let dy = (py - cy).abs() - hh;
        let outside = (dx.max(0.0).hypot(dy.max(0.0))) - r;
        let inside = dx.max(dy).min(0.0);
        outside + inside
    }

    fn draw_round_pill(
        buf: &mut [u32],
        w: i32,
        h: i32,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        fill: (u8, u8, u8, u8),
        border: Option<(u8, u8, u8, u8)>,
    ) {
        let min_x = (x0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(w - 1);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_y = (y1.ceil() as i32 + 1).min(h - 1);
        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let d = sdf_round_rect(px as f32 + 0.5, py as f32 + 0.5, x0, y0, x1, y1, radius);
                let fill_cov = (0.5 - d).clamp(0.0, 1.0);
                if fill_cov > 0.0 {
                    let a = (fill.3 as f32 * fill_cov).round() as u8;
                    blend_pixel(buf, w, h, px, py, fill.0, fill.1, fill.2, a);
                }
                if let Some((br, bg, bb, ba)) = border {
                    let ring = (0.5 - (d + 0.6).abs()).clamp(0.0, 1.0);
                    if ring > 0.0 {
                        let a = (ba as f32 * ring).round() as u8;
                        blend_pixel(buf, w, h, px, py, br, bg, bb, a);
                    }
                }
            }
        }
    }

    fn draw_circle(
        buf: &mut [u32],
        w: i32,
        h: i32,
        cx: f32,
        cy: f32,
        radius: f32,
        color: (u8, u8, u8, u8),
    ) {
        let min_x = ((cx - radius).floor() as i32 - 1).max(0);
        let max_x = ((cx + radius).ceil() as i32 + 1).min(w - 1);
        let min_y = ((cy - radius).floor() as i32 - 1).max(0);
        let max_y = ((cy + radius).ceil() as i32 + 1).min(h - 1);
        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let dist = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - radius;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = (color.3 as f32 * cov).round() as u8;
                    blend_pixel(buf, w, h, px, py, color.0, color.1, color.2, a);
                }
            }
        }
    }

    /// Renders crisp anti-aliased text into the premultiplied ARGB buffer by
    #[derive(Clone, Copy)]
    enum TextAlign {
        Left,
        Center,
        Right,
    }

    /// rasterizing white text on black in a temporary mask DIB and compositing alpha cleanly.
    #[allow(clippy::too_many_arguments)]
    fn draw_text_alpha(
        buf: &mut [u32],
        w: i32,
        h: i32,
        text: &str,
        rect: RECT,
        font_height: i32,
        weight: i32,
        align: TextAlign,
        ellipsis: bool,
        color: (u8, u8, u8, u8),
    ) {
        let rw = (rect.right - rect.left).max(1);
        let rh = (rect.bottom - rect.top).max(1);
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rw,
                biHeight: -rh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bmp) = (unsafe { CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            let _ = unsafe { DeleteDC(dc) };
            return;
        };
        if bits.is_null() {
            let _ = unsafe { DeleteObject(bmp.into()) };
            let _ = unsafe { DeleteDC(dc) };
            return;
        }
        let old_bmp = unsafe { SelectObject(dc, bmp.into()) };
        let font: HFONT = unsafe {
            CreateFontW(
                -font_height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                w!("Segoe UI"),
            )
        };
        let old_font = unsafe { SelectObject(dc, font.into()) };
        unsafe {
            SetBkMode(dc, OPAQUE);
            SetBkColor(dc, COLORREF(0x0000_0000));
            SetTextColor(dc, COLORREF(0x00ff_ffff));
        }
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut local_rect = RECT {
            left: 0,
            top: 0,
            right: rw,
            bottom: rh,
        };
        let align_flag = match align {
            TextAlign::Left => DT_LEFT,
            TextAlign::Center => DT_CENTER,
            TextAlign::Right => DT_RIGHT,
        };
        let flags = DT_SINGLELINE
            | DT_VCENTER
            | DT_NOPREFIX
            | align_flag
            | if ellipsis { DT_END_ELLIPSIS } else { DT_LEFT };
        unsafe { DrawTextW(dc, &mut wide, &mut local_rect, flags) };

        let mask = unsafe { std::slice::from_raw_parts(bits as *const u32, (rw * rh) as usize) };
        for py in 0..rh {
            for px in 0..rw {
                let pixel = mask[(py * rw + px) as usize];
                let lum = ((pixel >> 16) & 0xff)
                    .max((pixel >> 8) & 0xff)
                    .max(pixel & 0xff);
                if lum > 0 {
                    let a = ((lum as u32 * color.3 as u32) / 255) as u8;
                    blend_pixel(
                        buf,
                        w,
                        h,
                        rect.left + px,
                        rect.top + py,
                        color.0,
                        color.1,
                        color.2,
                        a,
                    );
                }
            }
        }

        let _ = unsafe { SetBkMode(dc, TRANSPARENT) };
        unsafe {
            SelectObject(dc, old_font);
            SelectObject(dc, old_bmp);
            let _ = DeleteObject(font.into());
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_layered(
        hwnd: HWND,
        snapshot: &DockSnapshot,
        geom: DockGeometry,
        w: i32,
        h: i32,
        scale: f64,
        x: i32,
        y: i32,
        hovered: bool,
    ) {
        let dc: HDC = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bmp): Result<HBITMAP, _> =
            (unsafe { CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            let _ = unsafe { DeleteDC(dc) };
            return;
        };
        if bits.is_null() {
            let _ = unsafe { DeleteObject(bmp.into()) };
            let _ = unsafe { DeleteDC(dc) };
            return;
        }
        let old = unsafe { SelectObject(dc, bmp.into()) };
        let buf = unsafe { std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize) };
        buf.fill(0);

        let dark = snapshot.dark;
        let fill = match (dark, hovered) {
            (false, false) => (0xff, 0xff, 0xff, 0xd8),
            (false, true) => (0xff, 0xff, 0xff, 0xf2),
            (true, false) => (0x26, 0x26, 0x2a, 0xdc),
            (true, true) => (0x32, 0x32, 0x38, 0xf2),
        };
        let border = if dark {
            (0xff, 0xff, 0xff, 0x22)
        } else {
            (0x11, 0x13, 0x18, 0x1a)
        };
        let fg = if dark {
            (0xf5, 0xf5, 0xf5, 0xff)
        } else {
            (0x20, 0x22, 0x26, 0xff)
        };
        let muted = if dark {
            (0xb4, 0xb6, 0xbc, 0xff)
        } else {
            (0x62, 0x64, 0x6a, 0xff)
        };
        let warn = if dark {
            (0xe0, 0xb2, 0x5c, 0xff)
        } else {
            (0x8a, 0x5a, 0x12, 0xff)
        };

        let s = |v: f64| (v * scale).round() as i32;
        let sf = |v: f64| (v * scale) as f32;
        draw_round_pill(
            buf,
            w,
            h,
            0.5,
            0.5,
            w as f32 - 0.5,
            h as f32 - 0.5,
            sf(8.0),
            fill,
            Some(border),
        );

        let pct_color = |item: &DockItem| {
            if !item.fresh {
                muted
            } else if item.remaining <= 20 {
                warn
            } else {
                fg
            }
        };

        if !geom.dual_line {
            let item = &snapshot.items[0];
            let (ar, ag, ab) = agent_rgb(&item.agent, dark);
            let badge_r = sf(8.5);
            let cx = sf(17.0);
            let cy = h as f32 * 0.5;
            draw_circle(buf, w, h, cx, cy, badge_r, (ar, ag, ab, 0xff));
            draw_text_alpha(
                buf,
                w,
                h,
                agent_monogram(&item.agent),
                RECT {
                    left: (cx - badge_r).round() as i32,
                    top: (cy - badge_r).round() as i32,
                    right: (cx + badge_r).round() as i32,
                    bottom: (cy + badge_r).round() as i32,
                },
                s(10.5),
                FW_SEMIBOLD.0 as i32,
                TextAlign::Center,
                false,
                (0xff, 0xff, 0xff, 0xff),
            );
            let text = format!("{}%", item.remaining);
            draw_text_alpha(
                buf,
                w,
                h,
                &text,
                RECT {
                    left: s(30.0),
                    top: 0,
                    right: w - s(9.0),
                    bottom: h,
                },
                s(13.0),
                FW_SEMIBOLD.0 as i32,
                TextAlign::Right,
                false,
                pct_color(item),
            );
        } else if geom.same_agent {
            let first = &snapshot.items[0];
            let second = &snapshot.items[1];
            let (ar, ag, ab) = agent_rgb(&first.agent, dark);
            let badge_r = sf(9.0);
            let cx = sf(17.5);
            let cy = h as f32 * 0.5;
            draw_circle(buf, w, h, cx, cy, badge_r, (ar, ag, ab, 0xff));
            draw_text_alpha(
                buf,
                w,
                h,
                agent_monogram(&first.agent),
                RECT {
                    left: (cx - badge_r).round() as i32,
                    top: (cy - badge_r).round() as i32,
                    right: (cx + badge_r).round() as i32,
                    bottom: (cy + badge_r).round() as i32,
                },
                s(11.0),
                FW_SEMIBOLD.0 as i32,
                TextAlign::Center,
                false,
                (0xff, 0xff, 0xff, 0xff),
            );
            let half = h / 2;
            for (idx, item) in [first, second].iter().enumerate() {
                let top = if idx == 0 { s(2.0) } else { half - s(1.0) };
                let bottom = if idx == 0 { half + s(1.0) } else { h - s(2.0) };
                let lbl = short_window_label(&item.window);
                let val = format!("{}%", item.remaining);
                draw_text_alpha(
                    buf,
                    w,
                    h,
                    &lbl,
                    RECT {
                        left: s(31.0),
                        top,
                        right: w - s(42.0),
                        bottom,
                    },
                    s(10.5),
                    FW_MEDIUM.0 as i32,
                    TextAlign::Left,
                    true,
                    muted,
                );
                draw_text_alpha(
                    buf,
                    w,
                    h,
                    &val,
                    RECT {
                        left: w - s(40.0),
                        top,
                        right: w - s(8.0),
                        bottom,
                    },
                    s(10.5),
                    FW_SEMIBOLD.0 as i32,
                    TextAlign::Right,
                    false,
                    pct_color(item),
                );
            }
        } else {
            let half = h / 2;
            for (idx, item) in snapshot.items.iter().take(2).enumerate() {
                let top = if idx == 0 { s(2.0) } else { half - s(1.0) };
                let bottom = if idx == 0 { half + s(1.0) } else { h - s(2.0) };
                let (ar, ag, ab) = agent_rgb(&item.agent, dark);
                draw_circle(
                    buf,
                    w,
                    h,
                    sf(12.5),
                    (top + bottom) as f32 * 0.5,
                    sf(3.5),
                    (ar, ag, ab, 0xff),
                );
                let lbl = short_agent_label(&item.agent_name);
                let val = format!("{}%", item.remaining);
                draw_text_alpha(
                    buf,
                    w,
                    h,
                    &lbl,
                    RECT {
                        left: s(20.0),
                        top,
                        right: w - s(42.0),
                        bottom,
                    },
                    s(10.5),
                    FW_MEDIUM.0 as i32,
                    TextAlign::Left,
                    true,
                    muted,
                );
                draw_text_alpha(
                    buf,
                    w,
                    h,
                    &val,
                    RECT {
                        left: w - s(40.0),
                        top,
                        right: w - s(8.0),
                        bottom,
                    },
                    s(10.5),
                    FW_SEMIBOLD.0 as i32,
                    TextAlign::Right,
                    false,
                    pct_color(item),
                );
            }
        }

        let dst = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                Some(dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };

        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(agent: &str, name: &str, window: &str, remaining: i32) -> DockItem {
        DockItem {
            key: format!("{agent}/{window}"),
            agent: agent.into(),
            agent_name: name.into(),
            window: window.into(),
            remaining,
            fresh: true,
        }
    }

    #[test]
    fn dock_geometry_handles_zero_one_and_two_pinned_windows() {
        assert_eq!(compute_dock_geometry(&[]), None);

        let single = compute_dock_geometry(&[item("codex", "Codex", "5 小时", 36)]).unwrap();
        assert!(!single.dual_line);
        assert_eq!(single.logical_width, 76);
        assert_eq!(single.logical_height, 30);

        let dual_same = compute_dock_geometry(&[
            item("codex", "Codex", "5 小时", 36),
            item("codex", "Codex", "每周", 62),
        ])
        .unwrap();
        assert!(dual_same.dual_line);
        assert!(dual_same.same_agent);
        assert!((112..=152).contains(&dual_same.logical_width));

        let dual_diff = compute_dock_geometry(&[
            item("codex", "Codex", "5 小时", 36),
            item("claude", "Claude", "每周", 58),
        ])
        .unwrap();
        assert!(dual_diff.dual_line);
        assert!(!dual_diff.same_agent);
    }

    #[test]
    fn taskbar_dock_pos_snaps_left_of_tray_and_centers_vertically() {
        let (x, y) = compute_taskbar_dock_pos(0, 1032, 1920, 1080, Some(1710), 120, 34, 6);
        assert_eq!(x, 1584); // 1710 - 120 - 6
        assert_eq!(y, 1039); // 1032 + (48 - 34) / 2
        // Vertical right-edge taskbar
        let (vx, vy) = compute_taskbar_dock_pos(1858, 0, 1920, 1080, None, 120, 34, 6);
        assert_eq!(vx, 1732); // 1858 - 120 - 6
        assert_eq!(vy, 1040); // 1080 - 34 - 6
    }
}
