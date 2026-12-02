//! Tab bars drawn above tabbed columns. One small popup window per visible bar, reused
//! from a pool. Clicking a tab posts WM_TAB_PICK to the main window; the bar itself
//! never takes focus.

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::strip::{Id, Rect};
use crate::win;

/// Posted to the main window when a tab is clicked: LPARAM = window id.
pub const WM_TAB_PICK: u32 = WM_APP + 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub rect: Rect,
    /// (window id, title, is minimized)
    pub tabs: Vec<(Id, String, bool)>,
    pub active: Id,
}

#[derive(Default)]
struct State {
    main: isize,
    /// (hwnd, what it currently shows)
    pool: Vec<(isize, Option<Bar>)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn init(main: HWND) {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("SwipeDeskTabBar"),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
    STATE.with(|s| s.borrow_mut().main = win::id(main));
}

fn new_bar_window() -> Option<isize> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("SwipeDeskTabBar"),
            w!("SwipeDesk tabs"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()
        .map(win::id)
    }
}

/// Show exactly these bars (in order); hide the rest of the pool.
pub fn sync(bars: &[Bar]) {
    // Grow the pool outside the borrow: creating a window sends messages to wndproc.
    let have = STATE.with(|s| s.borrow().pool.len());
    for _ in have..bars.len() {
        if let Some(h) = new_bar_window() {
            STATE.with(|s| s.borrow_mut().pool.push((h, None)));
        }
    }
    let mut repaint = Vec::new();
    let mut moves = Vec::new();
    let mut hides = Vec::new();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        for (i, (h, shown)) in s.pool.iter_mut().enumerate() {
            match bars.get(i) {
                Some(bar) => {
                    if shown.as_ref() != Some(bar) {
                        let first = shown.is_none();
                        if shown.as_ref().map(|b| b.rect) != Some(bar.rect) {
                            moves.push((*h, bar.rect, first));
                        }
                        *shown = Some(bar.clone());
                        repaint.push(*h);
                    }
                }
                None => {
                    if shown.take().is_some() {
                        hides.push(*h);
                    }
                }
            }
        }
    });
    unsafe {
        for (h, r, first) in moves {
            // On first show put it on top; afterwards just move it.
            let z = if first { SWP_SHOWWINDOW } else { SWP_NOZORDER | SWP_SHOWWINDOW };
            let _ = SetWindowPos(win::hwnd(h), Some(HWND_TOP), r.x, r.y, r.w, r.h, SWP_NOACTIVATE | z);
        }
        for h in repaint {
            let _ = InvalidateRect(Some(win::hwnd(h)), None, false);
        }
        for h in hides {
            let _ = ShowWindow(win::hwnd(h), SW_HIDE);
        }
    }
}

pub fn hide_all() {
    sync(&[]);
}

fn bar_of(h: HWND) -> Option<Bar> {
    STATE.with(|s| s.borrow().pool.iter().find(|(p, _)| *p == win::id(h)).and_then(|(_, b)| b.clone()))
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, r, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn tab_rects(width: i32, height: i32, n: usize) -> Vec<RECT> {
    let n = n.max(1) as i32;
    (0..n)
        .map(|i| RECT { left: width * i / n, top: 0, right: width * (i + 1) / n, bottom: height })
        .collect()
}

fn paint(h: HWND) {
    let Some(bar) = bar_of(h) else { return };
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(h, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(h, &mut client);
        let s = GetDpiForWindow(h).max(96) as f32 / 96.0;

        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, client.right, client.bottom);
        let old = SelectObject(dc, bmp.into());
        fill(dc, &client, rgb(32, 32, 36));

        let font = CreateFontW(
            (14.0 * s) as i32, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32, w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        let gap = (2.0 * s) as i32;
        for (r, (id, title, minimized)) in tab_rects(client.right, client.bottom, bar.tabs.len()).iter().zip(&bar.tabs) {
            let active = *id == bar.active;
            let tab = RECT { left: r.left + gap, top: r.top + gap, right: r.right - gap, bottom: r.bottom };
            fill(dc, &tab, if active { rgb(52, 52, 58) } else { rgb(40, 40, 44) });
            if active {
                let line = RECT { top: tab.bottom - (3.0 * s) as i32, ..tab };
                fill(dc, &line, rgb(0, 120, 215));
            }
            SetTextColor(dc, if active { rgb(255, 255, 255) } else if *minimized { rgb(120, 120, 125) } else { rgb(190, 190, 195) });
            let mut text_rect = RECT { left: tab.left + (8.0 * s) as i32, right: tab.right - (8.0 * s) as i32, ..tab };
            let mut text: Vec<u16> = title.encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut text_rect, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        }
        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());

        let _ = BitBlt(screen, 0, 0, client.right, client.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(h, &ps);
    }
}

fn click(h: HWND, x: i32) {
    let Some(bar) = bar_of(h) else { return };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut client);
    }
    let rects = tab_rects(client.right, client.bottom, bar.tabs.len());
    if let Some(i) = rects.iter().position(|r| x >= r.left && x < r.right) {
        let main = STATE.with(|s| s.borrow().main);
        unsafe {
            let _ = PostMessageW(Some(win::hwnd(main)), WM_TAB_PICK, WPARAM(0), LPARAM(bar.tabs[i].0));
        }
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(h);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            click(h, (lp.0 & 0xFFFF) as i16 as i32);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_split_the_bar_evenly_without_gaps() {
        let r = tab_rects(301, 30, 3);
        assert_eq!(r[0].left, 0);
        assert_eq!(r[2].right, 301);
        assert_eq!(r[0].right, r[1].left);
        assert_eq!(r[1].right, r[2].left);
    }
}
