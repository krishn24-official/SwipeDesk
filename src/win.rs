//! Thin wrappers over the Win32 calls SwipeDesk needs.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW,
    MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

use crate::strip::{Id, Rect};

pub fn hwnd(id: Id) -> HWND {
    HWND(id as *mut c_void)
}

pub fn id(h: HWND) -> Id {
    h.0 as Id
}

fn to_rect(r: RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

pub fn top_level_windows() -> Vec<Id> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<Id>) };
        v.push(id(h));
        true.into()
    }
    let mut v: Vec<Id> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "ForegroundStaging",
    "MultitaskingViewFrame",
    "NotifyIconOverflowWindow",
    "#32768", // menus
    "#32770", // dialog boxes
];

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    ok.is_ok() && cloaked != 0
}

fn process_is_elevated(pid: u32) -> bool {
    unsafe {
        let process = if pid == GetCurrentProcessId() {
            GetCurrentProcess()
        } else {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(p) => p,
                // Can't even query it: almost always an elevated/system process.
                Err(_) => return true,
            }
        };
        let mut token = HANDLE::default();
        let mut elevated = false;
        if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok() {
            let mut info = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            if GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut info as *mut _ as *mut c_void),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok()
            {
                elevated = info.TokenIsElevated != 0;
            }
            let _ = CloseHandle(token);
        }
        if pid != GetCurrentProcessId() {
            let _ = CloseHandle(process);
        }
        elevated
    }
}

thread_local! {
    static SELF_ELEVATED: bool = process_is_elevated(unsafe { GetCurrentProcessId() });
}

/// Is this a normal, resizable, top-level app window that belongs on the strip (and not minimized)?
pub fn is_manageable(id: Id) -> bool {
    !is_minimized(id) && is_app_window(id)
}

/// Like `is_manageable`, but minimized windows count too.
pub fn is_app_window(id: Id) -> bool {
    let h = hwnd(id);
    unsafe {
        if !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool() {
            return false;
        }
        if GetAncestor(h, GA_ROOT) != h {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false; // owned windows are dialogs/popups
        }
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if style & WS_CHILD.0 != 0 || style & WS_THICKFRAME.0 == 0 {
            return false;
        }
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) != 0 {
            return false;
        }
        if GetWindowTextLengthW(h) == 0 || is_cloaked(h) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return false;
        }
        // Windows blocks a normal process from moving an elevated one's windows.
        if !SELF_ELEVATED.with(|e| *e) && process_is_elevated(pid) {
            return false;
        }
    }
    let class = class_name(h);
    !IGNORED_CLASSES.contains(&class.as_str())
}

pub fn foreground() -> Id {
    id(unsafe { GetForegroundWindow() })
}

pub fn restore(id: Id) {
    unsafe {
        let _ = ShowWindow(hwnd(id), SW_RESTORE);
    }
}

pub fn is_maximized(id: Id) -> bool {
    unsafe { IsZoomed(hwnd(id)).as_bool() }
}

pub fn is_minimized(id: Id) -> bool {
    unsafe { IsIconic(hwnd(id)).as_bool() }
}

pub fn title(id: Id) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd(id), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn primary_monitor() -> isize {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY).0 as isize }
}

pub fn monitor_of(id: Id) -> isize {
    unsafe { MonitorFromWindow(hwnd(id), MONITOR_DEFAULTTONEAREST).0 as isize }
}

pub fn work_area(monitor: isize) -> Rect {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(HMONITOR(monitor as *mut c_void), &mut mi);
    }
    to_rect(mi.rcWork)
}

#[derive(Debug, Clone)]
pub struct Monitor {
    pub handle: isize,
    /// Stable name like \\.\DISPLAY2; handles can change when displays are reconfigured.
    pub device: String,
    pub work: Rect,
    pub full: Rect,
    pub primary: bool,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let out = unsafe { &mut *(lp.0 as *mut Vec<Monitor>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() {
            let len = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
            out.push(Monitor {
                handle: m.0 as isize,
                device: String::from_utf16_lossy(&mi.szDevice[..len]),
                work: to_rect(mi.monitorInfo.rcWork),
                full: to_rect(mi.monitorInfo.rcMonitor),
                primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        true.into()
    }
    let mut out: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    out
}

/// Covers its whole monitor (taskbar included): a movie, game or slideshow in full screen.
/// SwipeDesk leaves these alone. A strip window never covers the taskbar, so it can't match.
pub fn is_fullscreen(id: Id) -> bool {
    let h = hwnd(id);
    let mut wr = RECT::default();
    unsafe {
        if GetWindowRect(h, &mut wr).is_err() || IsIconic(h).as_bool() {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(m, &mut mi).as_bool()
            && wr.left <= mi.rcMonitor.left
            && wr.top <= mi.rcMonitor.top
            && wr.right >= mi.rcMonitor.right
            && wr.bottom >= mi.rcMonitor.bottom
            && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
    }
}

/// Display scaling of a monitor (1.0 = 100%, 1.5 = 150%).
pub fn scale_of(monitor: isize) -> f32 {
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(HMONITOR(monitor as *mut c_void), MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x.max(96) as f32 / 96.0
}

pub fn cursor_monitor() -> isize {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST).0 as isize
    }
}

pub fn virtual_screen() -> Rect {
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// The visible frame (excluding Windows 10/11 invisible resize borders).
pub fn frame_rect(id: Id) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd(id),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some(to_rect(r))
}

/// Move a window so its *visible* frame lands exactly on `target`.
pub fn place(id: Id, target: Rect) {
    let h = hwnd(id);
    unsafe {
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return;
        }
        let (l, t, r, b) = match frame_rect(id) {
            Some(f) => (f.x - wr.left, f.y - wr.top, wr.right - f.right(), wr.bottom - (f.y + f.h)),
            None => (0, 0, 0, 0),
        };
        let _ = SetWindowPos(
            h,
            None,
            target.x - l,
            target.y - t,
            target.w + l + r,
            target.h + t + b,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        );
    }
}

pub fn focus(id: Id) {
    let h = hwnd(id);
    unsafe {
        if GetForegroundWindow() == h {
            return;
        }
        if SetForegroundWindow(h).as_bool() {
            return;
        }
        // Windows refuses to hand over focus unless we "just had input".
        // Tapping Alt satisfies that rule (skip if the user is holding Alt already).
        if GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000 == 0 {
            let key = |flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: flags, ..Default::default() },
                },
            };
            SendInput(&[key(Default::default()), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
        }
        let _ = SetForegroundWindow(h);
    }
}

// ---- original placements, restored on quit/pause/panic ----

#[derive(Clone, Copy)]
struct SavedPlacement(WINDOWPLACEMENT);
// WINDOWPLACEMENT is plain data; safe to share.
unsafe impl Send for SavedPlacement {}

static ORIGINALS: Mutex<Option<HashMap<Id, SavedPlacement>>> = Mutex::new(None);

fn originals<R>(f: impl FnOnce(&mut HashMap<Id, SavedPlacement>) -> R) -> R {
    let mut g = ORIGINALS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

pub fn remember_original(id: Id) {
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if unsafe { GetWindowPlacement(hwnd(id), &mut wp) }.is_err() {
        return;
    }
    // A window already lost off-screen (e.g. after a crash) comes back centred instead.
    if unsafe { MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONULL) }.is_invalid() {
        let wa = work_area(primary_monitor());
        let (w, h) = (wa.w * 2 / 3, wa.h * 2 / 3);
        wp.rcNormalPosition = RECT {
            left: wa.x + (wa.w - w) / 2,
            top: wa.y + (wa.h - h) / 2,
            right: wa.x + (wa.w + w) / 2,
            bottom: wa.y + (wa.h + h) / 2,
        };
    }
    originals(|m| {
        m.entry(id).or_insert(SavedPlacement(wp));
    });
}

pub fn forget_original(id: Id) {
    originals(|m| {
        m.remove(&id);
    });
}

pub fn restore_all_originals() {
    let all: Vec<_> = originals(|m| m.drain().collect());
    for (id, SavedPlacement(mut wp)) in all {
        unsafe {
            if IsWindow(Some(hwnd(id))).as_bool() {
                if IsIconic(hwnd(id)).as_bool() {
                    // Stay minimized; restoring later brings back the original size.
                    wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
                }
                let _ = SetWindowPlacement(hwnd(id), &wp);
            }
        }
    }
}
