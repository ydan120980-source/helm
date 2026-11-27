"""Capture only a window belonging to the specified synthetic app instance."""

import ctypes
from ctypes import wintypes
import json
import sys

from PIL import ImageGrab


class MonitorInfo(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("monitor", wintypes.RECT),
                ("work", wintypes.RECT), ("flags", wintypes.DWORD)]


def main():
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    user32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_void_p]
    user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    user32.GetForegroundWindow.restype = wintypes.HWND
    user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
    user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
    user32.GetClientRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
    user32.ClientToScreen.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.POINT)]
    user32.GetDpiForWindow.argtypes = [wintypes.HWND]
    user32.GetDpiForWindow.restype = wintypes.UINT
    user32.MonitorFromWindow.argtypes = [wintypes.HWND, wintypes.DWORD]
    user32.MonitorFromWindow.restype = wintypes.HANDLE
    user32.GetMonitorInfoW.argtypes = [wintypes.HANDLE, ctypes.POINTER(MonitorInfo)]
    user32.IsWindowVisible.argtypes = [wintypes.HWND]
    user32.GetWindowTextLengthW.argtypes = [wintypes.HWND]
    expected = int(sys.argv[1])
    windows = []
    callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    @callback
    def visit(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if (owner.value == expected and user32.IsWindowVisible(hwnd)
                and user32.GetWindowTextLengthW(hwnd)):
            rect = wintypes.RECT()
            if user32.GetWindowRect(hwnd, ctypes.byref(rect)):
                windows.append(((rect.right - rect.left) * (rect.bottom - rect.top), hwnd))
        return True

    if len(sys.argv) > 3:
        visit(int(sys.argv[3]), 0)
    else:
        user32.EnumWindows.argtypes = [callback, wintypes.LPARAM]
        user32.EnumWindows(visit, 0)
    if not windows:
        raise SystemExit("NATIVE_WINDOW_NOT_FOUND")
    hwnd = max(windows)[1]
    if user32.GetForegroundWindow() != hwnd:
        raise SystemExit("NATIVE_CAPTURE_NOT_FOREGROUND")
    rect = wintypes.RECT()
    dwm = ctypes.WinDLL("dwmapi")
    dwm.DwmGetWindowAttribute.argtypes = [wintypes.HWND, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD]
    if dwm.DwmGetWindowAttribute(hwnd, 9, ctypes.byref(rect), ctypes.sizeof(rect)) != 0:
        raise SystemExit("NATIVE_CAPTURE_BOUNDS_FAILED")
    monitor = MonitorInfo(size=ctypes.sizeof(MonitorInfo))
    if not user32.GetMonitorInfoW(user32.MonitorFromWindow(hwnd, 2), ctypes.byref(monitor)):
        raise SystemExit("NATIVE_CAPTURE_MONITOR_BOUNDS_FAILED")
    work = monitor.work
    if not (work.left <= rect.left and rect.right <= work.right
            and work.top <= rect.top and rect.bottom <= work.bottom):
        raise SystemExit("NATIVE_CAPTURE_OUTSIDE_WORK_AREA")
    client = wintypes.RECT()
    origin = wintypes.POINT()
    if not (user32.GetClientRect(hwnd, ctypes.byref(client))
            and user32.ClientToScreen(hwnd, ctypes.byref(origin))):
        raise SystemExit("NATIVE_CAPTURE_CLIENT_BOUNDS_FAILED")
    screenshot = ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom), all_screens=True)
    if user32.GetForegroundWindow() != hwnd:
        raise SystemExit("NATIVE_CAPTURE_FOCUS_CHANGED")
    screenshot.save(sys.argv[2])
    print(json.dumps({
        "width": screenshot.width,
        "height": screenshot.height,
        "dpi": user32.GetDpiForWindow(hwnd),
        "clientWidth": client.right,
        "clientHeight": client.bottom,
        "insideWorkArea": True,
        "frameInsets": {
            "left": origin.x - rect.left,
            "top": origin.y - rect.top,
            "right": rect.right - origin.x - client.right,
            "bottom": rect.bottom - origin.y - client.bottom,
        },
    }))


if __name__ == "__main__":
    main()
