//! Position indicator: a small mini-map of the strip at the bottom of the screen.
//! It appears whenever the strip moves, then fades out. Click-through and never focused.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::strip::Rect;

const HOLD: Duration = Duration::from_millis(900);
const MAX_ALPHA: u8 = 235;
const FADE_STEP: u8 = 25;
const TIMER_FADE: usize = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub x: f32,
    pub w: f32,
    /// One entry per window in the column: true if minimized.
    pub windows: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub columns: Vec<Column>,
    pub focused: usize,
    pub scroll: f32,
    pub view_w: f32,
    pub total: f32,
}

struct State {
    hwnd: isize,
    snap: Option<Snapshot>,
    alpha: u8,
    shown_at: Instant,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { hwnd: 0, snap: None, alpha: 0, shown_at: Instant::now() });
}

fn hwnd() -> HWND {
    crate::win::hwnd(STATE.with(|s| s.borrow().hwnd))
}

pub fn create() {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let class = w!("SwipeDeskIndicator");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(h) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            class,
            w!("SwipeDesk position"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as *const _,
            size_of_val(&round) as u32,
        );
        STATE.with(|s| s.borrow_mut().hwnd = crate::win::id(h));
    }
}

fn scale() -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd()) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// Size of the mini-map area in pixels at 1x scale: the visible screen is 120 px wide.
fn map_width(snap: &Snapshot) -> f32 {
    (snap.total / snap.view_w.max(1.0) * 120.0).clamp(120.0, 520.0)
}

const PAD: f32 = 10.0;
const HEIGHT: f32 = 46.0;
const TEXT_W: f32 = 54.0;

pub fn show(snap: Snapshot, work: Rect) {
    let h = hwnd();
    if h.is_invalid() || snap.columns.is_empty() {
        return;
    }
    let s = scale();
    let width = ((map_width(&snap) + PAD * 2.0 + TEXT_W) * s) as i32;
    let height = (HEIGHT * s) as i32;
    let x = work.x + (work.w - width) / 2;
    let y = work.y + work.h - height - (28.0 * s) as i32;

    let changed = STATE.with(|st| {
        let mut st = st.borrow_mut();
        let changed = st.snap.as_ref() != Some(&snap) || st.alpha == 0;
        st.snap = Some(snap);
        st.alpha = MAX_ALPHA;
        st.shown_at = Instant::now();
        changed
    });
    unsafe {
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), MAX_ALPHA, LWA_ALPHA);
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if changed {
            let _ = InvalidateRect(Some(h), None, false);
        }
        SetTimer(Some(h), TIMER_FADE, 16, None);
    }
}

pub fn hide() {
    unsafe {
        let h = hwnd();
        let _ = KillTimer(Some(h), TIMER_FADE);
        let _ = ShowWindow(h, SW_HIDE);
    }
    STATE.with(|s| s.borrow_mut().alpha = 0);
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn fill(dc: HDC, r: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &r, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn frame(dc: HDC, r: RECT, color: COLORREF, thickness: i32) {
    for i in 0..thickness {
        let inner = RECT { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
        unsafe {
            let brush = CreateSolidBrush(color);
            FrameRect(dc, &inner, brush);
            let _ = DeleteObject(brush.into());
        }
    }
}

fn paint(h: HWND) {
    let Some(snap) = STATE.with(|s| s.borrow().snap.clone()) else { return };
    let s = scale();
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(h, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(h, &mut client);

        // Draw off-screen first to avoid flicker.
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, client.right, client.bottom);
        let old = SelectObject(dc, bmp.into());

        fill(dc, client, rgb(28, 28, 30));

        let pad = (PAD * s) as i32;
        let map_w = map_width(&snap) * s;
        let k = map_w / snap.total.max(1.0);
        let top = pad;
        let bottom = client.bottom - pad;
        let px = |v: f32| pad + (v * k).round() as i32;

        for (i, col) in snap.columns.iter().enumerate() {
            // Inset each block so neighbouring windows read as separate blocks.
            let gap = (3.0 * s).max(2.0) as i32;
            let left = px(col.x) + gap / 2;
            let right = (px(col.x + col.w) - gap / 2).max(left + 2);
            let n = col.windows.len().max(1) as i32;
            let cell_h = ((bottom - top) - gap * (n - 1)) / n;
            for (r, &minimized) in col.windows.iter().enumerate() {
                let y0 = top + r as i32 * (cell_h + gap);
                let cell = RECT { left, top: y0, right, bottom: y0 + cell_h };
                let color = if i == snap.focused { rgb(0, 120, 215) } else { rgb(96, 96, 100) };
                if minimized {
                    frame(dc, cell, color, 1); // hollow: minimized, waiting in its spot
                } else {
                    fill(dc, cell, color);
                }
            }
        }

        // White frame = what's on screen right now.
        let view = RECT {
            left: px(snap.scroll) - (2.0 * s) as i32,
            top: top - (4.0 * s) as i32,
            right: px(snap.scroll + snap.view_w) + (2.0 * s) as i32,
            bottom: bottom + (4.0 * s) as i32,
        };
        frame(dc, view, rgb(240, 240, 240), (2.0 * s).max(1.0) as i32);

        // "3 / 6"
        let font = CreateFontW(
            (15.0 * s) as i32, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32, w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(235, 235, 235));
        let mut wide: Vec<u16> =
            format!("{} / {}", snap.focused + 1, snap.columns.len()).encode_utf16().collect();
        let mut text_rect = RECT {
            left: pad + map_w as i32 + pad,
            top: 0,
            right: client.right - pad / 2,
            bottom: client.bottom,
        };
        DrawTextW(dc, &mut wide, &mut text_rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());

        let _ = BitBlt(screen, 0, 0, client.right, client.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(h, &ps);
    }
}

fn tick(h: HWND) {
    let alpha = STATE.with(|st| {
        let mut st = st.borrow_mut();
        if st.shown_at.elapsed() >= HOLD {
            st.alpha = st.alpha.saturating_sub(FADE_STEP);
        }
        st.alpha
    });
    if alpha == 0 {
        hide();
    } else {
        unsafe {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA);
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
        WM_TIMER if wp.0 == TIMER_FADE => {
            tick(h);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}
