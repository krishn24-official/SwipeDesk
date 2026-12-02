// No console window in release builds; debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod gesture;
mod overlay;
mod overview;
mod settings;
mod strip;
mod tabbar;
mod win;

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL,
    MOD_SHIFT, RegisterHotKey, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_LEFT, VK_LWIN, VK_MENU,
    VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_UP, keybd_event,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

use app::{App, Cmd, TIMER_ANIM, TIMER_PENDING, TIMER_SWIPE};

const WM_TRAY: u32 = WM_APP + 1;
const WM_WINEVENT: u32 = WM_APP + 2;
const WM_WHEEL: u32 = WM_APP + 4;
const MENU_TOGGLE: usize = 1;
const MENU_QUIT: usize = 2;
const MENU_FULL_SCREEN: usize = 3;
const MENU_INDICATOR: usize = 4;
const MENU_AUTOSTART: usize = 5;
const MENU_SETTINGS: usize = 6;
const MENU_LAYOUT_BASE: usize = 100;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TOUCHPAD: RefCell<gesture::Touchpad> = RefCell::new(gesture::Touchpad::default());
}
static OWN: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, Copy)]
enum Action {
    Cmd(Cmd),
    Overview,
    TogglePause,
    Quit,
}

const CA: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0);
const CAS: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0);

/// Default shortcuts. Ctrl+Alt mirrors Ribbon-style Control+Option bindings.
const HOTKEYS: &[(HOT_KEY_MODIFIERS, u16, Action, &str)] = &[
    (CA, VK_LEFT.0, Action::Cmd(Cmd::FocusLeft), "Ctrl+Alt+Left    focus column on the left"),
    (CA, VK_RIGHT.0, Action::Cmd(Cmd::FocusRight), "Ctrl+Alt+Right   focus column on the right"),
    (CA, VK_UP.0, Action::Cmd(Cmd::FocusUp), "Ctrl+Alt+Up      focus window above (in a stack)"),
    (CA, VK_DOWN.0, Action::Cmd(Cmd::FocusDown), "Ctrl+Alt+Down    focus window below (in a stack)"),
    (CAS, VK_LEFT.0, Action::Cmd(Cmd::MoveLeft), "Ctrl+Alt+Shift+Left   move column left"),
    (CAS, VK_RIGHT.0, Action::Cmd(Cmd::MoveRight), "Ctrl+Alt+Shift+Right  move column right"),
    (CA, b'R' as u16, Action::Cmd(Cmd::CycleWidth), "Ctrl+Alt+R       cycle width 1/3 > 1/2 > 2/3 > full"),
    (CA, b'K' as u16, Action::Cmd(Cmd::Stack), "Ctrl+Alt+K       stack window into the column on the left"),
    (CA, b'T' as u16, Action::Cmd(Cmd::ToggleTabs), "Ctrl+Alt+T       turn a stack into tabs (one window at a time) / back"),
    (CA, b'N' as u16, Action::Cmd(Cmd::SendToNextMonitor), "Ctrl+Alt+N       send window to the next monitor"),
    (CA, b'U' as u16, Action::Cmd(Cmd::Unstack), "Ctrl+Alt+U       unstack window into its own column"),
    (CA, b'O' as u16, Action::Overview, "Ctrl+Alt+O       overview of all windows (also: 3-finger swipe up)"),
    (CA, VK_SPACE.0, Action::Cmd(Cmd::ToggleFloat), "Ctrl+Alt+Space   float the active window (off the strip) / put it back"),
    (CA, b'F' as u16, Action::Cmd(Cmd::ToggleFullScreenMode), "Ctrl+Alt+F       full-screen mode on/off (every window full screen)"),
    (CA, b'1' as u16, Action::Cmd(Cmd::Layout(0)), "Ctrl+Alt+1       layout: full screen"),
    (CA, b'2' as u16, Action::Cmd(Cmd::Layout(1)), "Ctrl+Alt+2       layout: 2 side by side"),
    (CA, b'3' as u16, Action::Cmd(Cmd::Layout(2)), "Ctrl+Alt+3       layout: 3 side by side"),
    (CA, b'4' as u16, Action::Cmd(Cmd::Layout(3)), "Ctrl+Alt+4       layout: grid of 4 (2 x 2)"),
    (CA, b'5' as u16, Action::Cmd(Cmd::Layout(4)), "Ctrl+Alt+5       layout: grid of 5 (2 + 1 + 2)"),
    (CA, b'6' as u16, Action::Cmd(Cmd::Layout(5)), "Ctrl+Alt+6       layout: grid of 6 (3 x 2)"),
    (CA, b'7' as u16, Action::Cmd(Cmd::Layout(6)), "Ctrl+Alt+7       layout: 2 stacked + 1"),
    (CA, b'8' as u16, Action::Cmd(Cmd::Layout(7)), "Ctrl+Alt+8       layout: 1 + 2 stacked"),
    (CA, b'P' as u16, Action::TogglePause, "Ctrl+Alt+P       pause / resume (pausing restores windows)"),
    (CA, b'Q' as u16, Action::Quit, "Ctrl+Alt+Q       quit (restores windows)"),
];

/// The message Explorer broadcasts after it (re)creates the taskbar.
fn taskbar_created() -> u32 {
    static MSG: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// Second choice for a shortcut whose first choice another app already owns
/// (index into HOTKEYS, modifiers, key, label). Windows gives a key to one app only.
const FALLBACKS: &[(usize, HOT_KEY_MODIFIERS, u16, &str)] = &[(
    12, // Ctrl+Alt+Space (float); e.g. the Copilot app can take it
    CAS,
    VK_SPACE.0,
    "Ctrl+Alt+Shift+Space  float the active window (Ctrl+Alt+Space is taken by another app)",
)];

fn own() -> HWND {
    win::hwnd(OWN.load(Ordering::Relaxed))
}

/// Run `f` on the app unless it is already borrowed (re-entrant message). Returns None if busy.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Only whole top-level windows; queue it so it's handled from the message loop.
    if id_object == OBJID_WINDOW.0 && id_child == CHILDID_SELF as i32 && !hwnd.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(own()), WM_WINEVENT, WPARAM(event as usize), LPARAM(hwnd.0 as isize));
        }
    }
}

/// Low-level mouse hook: Alt + wheel is taken over for the strip; everything else passes through.
/// Must return fast, so it only posts a message.
unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 && wp.0 as u32 == WM_MOUSEWHEEL && !overview::is_open() {
            let held = |vk: VIRTUAL_KEY| GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0;
            let only_alt = held(VK_MENU) && !held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_LWIN) && !held(VK_RWIN);
            if only_alt {
                let info = &*(lp.0 as *const MSLLHOOKSTRUCT);
                let delta = (info.mouseData >> 16) as i16;
                let _ = PostMessageW(Some(own()), WM_WHEEL, WPARAM(delta as u16 as usize), LPARAM(0));
                return LRESULT(1); // swallow: the app under the mouse doesn't scroll
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

unsafe extern "system" fn console_ctrl(_ctrl: u32) -> BOOL {
    // Ctrl+C in the dev console: shut down cleanly so windows get restored.
    unsafe {
        let _ = PostMessageW(Some(own()), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    true.into()
}

/// SwipeDesk's icon (resource 1, embedded by build.rs) at the given system-metric size.
fn app_icon(cx: SYSTEM_METRICS_INDEX, cy: SYSTEM_METRICS_INDEX) -> HICON {
    unsafe {
        let instance = GetModuleHandleW(None).ok().map(Into::into);
        // MAKEINTRESOURCE(1): resources are addressed by an integer disguised as a pointer.
        let id = PCWSTR(std::ptr::without_provenance(1));
        LoadImageW(instance, id, IMAGE_ICON, GetSystemMetrics(cx), GetSystemMetrics(cy), LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = app_icon(SM_CXSMICON, SM_CYSMICON);
    let tip: Vec<u16> = "SwipeDesk - scrolling windows".encode_utf16().collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid
}

fn show_tray_menu(hwnd: HWND) {
    let (enabled, settings) = with_app(|a| (a.enabled, a.settings)).unwrap_or((true, Default::default()));
    let full_screen = settings.full_screen_mode;
    let checked = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let toggle = if enabled { w!("Pause tiling\tCtrl+Alt+P") } else { w!("Resume tiling\tCtrl+Alt+P") };
        // Layouts submenu. Labels must outlive TrackPopupMenu, so keep the HSTRINGs alive.
        let labels: Vec<HSTRING> = strip::PRESETS
            .iter()
            .enumerate()
            .map(|(i, p)| HSTRING::from(format!("{}\tCtrl+Alt+{}", p.name, i + 1)))
            .collect();
        if enabled {
            let check = if full_screen { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(menu, MF_STRING | check, MENU_FULL_SCREEN, w!("Full-screen mode\tCtrl+Alt+F"));
        }
        if enabled && let Ok(layouts) = CreatePopupMenu() {
            for (i, label) in labels.iter().enumerate() {
                let _ = AppendMenuW(layouts, MF_STRING, MENU_LAYOUT_BASE + i, PCWSTR(label.as_ptr()));
            }
            let _ = AppendMenuW(menu, MF_POPUP, layouts.0 as usize, w!("Layouts"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let _ = AppendMenuW(
            menu,
            MF_STRING | checked(settings.show_indicator),
            MENU_INDICATOR,
            w!("Show position indicator"),
        );
        // The debug build has a console window, so only the release exe should autostart.
        if cfg!(debug_assertions) {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, MENU_AUTOSTART, w!("Start with Windows (release build only)"));
        } else {
            let _ = AppendMenuW(
                menu,
                MF_STRING | checked(settings::autostart::is_enabled()),
                MENU_AUTOSTART,
                w!("Start with Windows"),
            );
        }
        let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, w!("Edit settings..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit SwipeDesk\tCtrl+Alt+Q"));
        let mut pt = Default::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        // App is not borrowed here: the menu runs its own message loop.
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
        match chosen.0 as usize {
            MENU_TOGGLE => {
                with_app(App::toggle);
            }
            MENU_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            MENU_FULL_SCREEN => {
                with_app(|a| a.command(Cmd::ToggleFullScreenMode));
            }
            MENU_INDICATOR => {
                with_app(|a| a.command(Cmd::ToggleIndicator));
            }
            MENU_SETTINGS => {
                // Write the current values (with comments) so the file is complete, then open it.
                settings.save();
                if let Some(path) = settings::path() {
                    let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
                }
            }
            MENU_AUTOSTART => {
                let on = !settings::autostart::is_enabled();
                if !settings::autostart::set(on) {
                    MessageBoxW(Some(hwnd), w!("Couldn't change the Start with Windows setting."), w!("SwipeDesk"), MB_OK | MB_ICONWARNING);
                }
            }
            n if (MENU_LAYOUT_BASE..MENU_LAYOUT_BASE + strip::PRESETS.len()).contains(&n) => {
                with_app(|a| a.command(Cmd::Layout(n - MENU_LAYOUT_BASE)));
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            match HOTKEYS.get(wp.0).map(|h| h.2) {
                Some(Action::Cmd(c)) => {
                    with_app(|a| a.command(c));
                }
                Some(Action::Overview) => {
                    with_app(App::toggle_overview);
                }
                Some(Action::TogglePause) => {
                    with_app(App::toggle);
                }
                Some(Action::Quit) => unsafe {
                    let _ = DestroyWindow(hwnd);
                },
                None => {}
            }
            LRESULT(0)
        }
        WM_WINEVENT => {
            if with_app(|a| a.on_event(wp.0 as u32, lp.0)).is_none() {
                // Busy (re-entrant): try again shortly rather than lose a close/open event.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), msg, wp, lp);
                }
            }
            LRESULT(0)
        }
        overview::WM_OVERVIEW_PICK | tabbar::WM_TAB_PICK => {
            with_app(|a| a.pick(lp.0));
            LRESULT(0)
        }
        WM_WHEEL => {
            // Tap an unused key while Alt is held, so releasing Alt doesn't open the
            // app's menu bar (Alt pressed + released alone = menu).
            unsafe {
                keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), 0);
                keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
            }
            with_app(|a| a.wheel(wp.0 as i16 as i32));
            LRESULT(0)
        }
        WM_INPUT => {
            let swipe = TOUCHPAD.with(|t| t.borrow_mut().handle(lp.0));
            if let Some(ev) = swipe {
                if cfg!(debug_assertions) && !matches!(ev, gesture::Swipe::Move(_)) {
                    eprintln!("swipe  {ev:?}");
                }
                with_app(|a| a.swipe(ev));
            }
            // Required so Windows can free the raw input buffer.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_ANIM => with_app(App::tick_anim),
                TIMER_PENDING => with_app(App::process_pending),
                TIMER_SWIPE => with_app(App::tick_swipe),
                _ => None,
            };
            LRESULT(0)
        }
        WM_TRAY => {
            let event = (lp.0 as u32) & 0xFFFF;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP || event == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        // Explorer restarted (update, crash): the tray is new and empty, so add the icon again.
        m if m == taskbar_created() => {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_ADD, &tray_data(hwnd));
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            with_app(App::on_display_change);
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_DESTROY => {
            with_app(App::stop);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// First launch: say what just happened and how to use it, because SwipeDesk has no
/// window of its own (only a tray icon that Windows hides under ^). Shown once.
fn welcome_once() {
    let shown = with_app(|a| a.settings.welcome_shown).unwrap_or(true);
    if shown || cfg!(debug_assertions) {
        return;
    }
    let text = HSTRING::from(
        "SwipeDesk is running. Your windows now sit side by side on one long strip.\n\n\
         \u{2022} 3-finger swipe left / right: move between windows\n\
         \u{2022} 3-finger swipe up: see all your windows\n\
         \u{2022} Ctrl+Alt+Left / Right: the same with the keyboard\n\
         \u{2022} Ctrl+Alt+2, 4 or 6: two side by side, or a grid\n\
         \u{2022} Ctrl+Alt+Q: quit (your windows go back where they were)\n\n\
         SwipeDesk lives in the tray: click the ^ next to the clock, then right-click its icon \
         for options, Start with Windows, and Quit.\n\n\
         For 3-finger swipes, Windows' own three-finger swipes must be set to \"Nothing\".\n\
         Open the touchpad settings now?",
    );
    // No borrow is held here: the message box runs its own message loop.
    let answer = unsafe { MessageBoxW(Some(own()), &text, w!("Welcome to SwipeDesk"), MB_YESNO | MB_ICONINFORMATION) };
    if answer == IDYES {
        let _ = std::process::Command::new("explorer.exe").arg("ms-settings:devices-touchpad").spawn();
    }
    with_app(|a| {
        a.settings.welcome_shown = true;
        a.settings.save();
    });
}

/// Before the rename the app was "Reel". If that version is still running it would fight
/// SwipeDesk over the same windows, so ask it to quit (it puts its windows back first).
fn close_legacy_instance() {
    unsafe {
        let Ok(old) = FindWindowW(w!("ReelHiddenWindow"), PCWSTR::null()) else { return };
        if old.is_invalid() {
            return;
        }
        let _ = PostMessageW(Some(old), WM_CLOSE, WPARAM(0), LPARAM(0));
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if !IsWindow(Some(old)).as_bool() {
                break;
            }
        }
    }
}

fn main() -> windows::core::Result<()> {
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\SwipeDeskScrollingWindowManager"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            MessageBoxW(None, w!("SwipeDesk is already running (see the tray icon)."), w!("SwipeDesk"), MB_OK | MB_ICONINFORMATION);
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        close_legacy_instance();
    }
    if !cfg!(debug_assertions) {
        settings::autostart::migrate_legacy();
    }

    // If anything panics, never leave windows stranded off-screen.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        win::restore_all_originals();
        default_hook(info);
    }));

    let hwnd = unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("SwipeDeskHiddenWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hIcon: app_icon(SM_CXICON, SM_CYICON),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("SwipeDesk"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    OWN.store(win::id(hwnd), Ordering::Relaxed);
    overlay::create();
    overview::create(hwnd);
    tabbar::init(hwnd);

    let hooks: Vec<HWINEVENTHOOK> = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE), // to catch maximize
    ]
    .into_iter()
    .map(|(min, max)| unsafe {
        SetWinEventHook(min, max, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
    })
    .collect();

    println!("SwipeDesk is running. Shortcuts:");
    for (i, (mods, vk, _, label)) in HOTKEYS.iter().enumerate() {
        let register = |mods: HOT_KEY_MODIFIERS, vk: u16| unsafe { RegisterHotKey(Some(hwnd), i as i32, mods, vk as u32) }.is_ok();
        if register(*mods, *vk) {
            println!("  {label}");
        } else if let Some(&(_, fmods, fvk, flabel)) = FALLBACKS.iter().find(|f| f.0 == i)
            && register(fmods, fvk)
        {
            println!("  {flabel}");
        } else {
            println!("  {label}   [unavailable: taken by another app]");
        }
    }
    if gesture::register(hwnd) {
        println!("  3-finger swipe   slide the strip (set Windows' own 3-finger swipes to \"Nothing\")");
    } else {
        println!("  3-finger swipe   [unavailable: couldn't listen to the touchpad]");
    }
    println!("Tray icon: right-click to pause or quit. Ctrl+C here also quits and restores windows.");

    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &tray_data(hwnd));
        let _ = SetConsoleCtrlHandler(Some(console_ctrl), true);
    }

    APP.with(|cell| *cell.borrow_mut() = Some(App::new(win::id(hwnd))));
    with_app(App::start);

    let mouse_hook = if with_app(|a| a.settings.alt_wheel).unwrap_or(false) {
        println!("  Alt + wheel      move along the strip");
        unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), GetModuleHandleW(None).ok().map(Into::into), 0).ok() }
    } else {
        None
    };
    welcome_once();

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
        if let Some(h) = mouse_hook {
            let _ = UnhookWindowsHookEx(h);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallbacks_point_at_the_right_shortcut() {
        for &(i, _, _, label) in FALLBACKS {
            assert!(matches!(HOTKEYS[i].2, Action::Cmd(Cmd::ToggleFloat)), "{label}");
        }
    }

    #[test]
    fn no_two_shortcuts_share_a_key() {
        let mut seen = std::collections::HashSet::new();
        for (mods, vk, _, label) in HOTKEYS {
            assert!(seen.insert((mods.0, *vk)), "duplicate key: {label}");
        }
        for (_, mods, vk, label) in FALLBACKS {
            assert!(!seen.contains(&(mods.0, *vk)), "fallback clashes: {label}");
        }
    }
}