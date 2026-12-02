//! Overview: every window on the strip as a live thumbnail, in strip order.
//! Click one (or arrows + Enter) to jump to it; Esc, a click on the background,
//! or a 3-finger swipe down closes it.

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::strip::{Id, Rect};
use crate::win;

/// Posted to the main window when the user picks a window: LPARAM = window id.
pub const WM_OVERVIEW_PICK: u32 = WM_APP + 3;

pub struct Item {
    pub id: Id,
    pub title: String,
    pub minimized: bool,
}

struct Cell {
    item: Item,
    /// Whole cell (thumbnail area + title).
    rect: RECT,
    /// Where the thumbnail is drawn inside the cell.
    thumb_rect: RECT,
    thumb: Option<isize>,
}

#[derive(Default)]
struct State {
    hwnd: isize,
    main: isize,
    cells: Vec<Cell>,
    selected: usize,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

// ---- pure layout ----

/// Lay `n` cells of aspect `aspect` (w/h) plus a title strip into `area`, choosing the row
/// count that makes the cells largest. Returns cell rects in reading order, centred.
pub fn grid(n: usize, area: Rect, aspect: f32, title_h: i32, gap: i32) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let mut best = (0, 1, 1); // (cell width, rows, cols)
    for rows in 1..=n {
        let cols = n.div_ceil(rows);
        let w_by_width = (area.w - gap * (cols as i32 - 1)) / cols as i32;
        let h_avail = (area.h - gap * (rows as i32 - 1)) / rows as i32 - title_h;
        let w_by_height = (h_avail as f32 * aspect) as i32;
        let w = w_by_width.min(w_by_height);
        if w > best.0 {
            best = (w, rows, cols);
        }
    }
    let (cw, rows, cols) = best;
    let cw = cw.max(1);
    let ch = (cw as f32 / aspect) as i32 + title_h;
    let total_h = rows as i32 * ch + gap * (rows as i32 - 1);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (r, c) = (i / cols, i % cols);
        // Centre each row on its own, so a short last row sits in the middle.
        let in_row = if r == rows - 1 { n - r * cols } else { cols };
        let row_w = in_row as i32 * cw + gap * (in_row as i32 - 1);
        let x0 = area.x + (area.w - row_w) / 2;
        let y0 = area.y + (area.h - total_h) / 2;
        out.push(Rect { x: x0 + c as i32 * (cw + gap), y: y0 + r as i32 * (ch + gap), w: cw, h: ch });
    }
    out
}

// ---- window ----

fn hwnd() -> HWND {
    win::hwnd(STATE.with(|s| s.borrow().hwnd))
}

pub fn create(main: HWND) {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let class = w!("SwipeDeskOverview");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        if let Ok(h) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            w!("SwipeDesk overview"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.hwnd = win::id(h);
                s.main = win::id(main);
            });
        }
    }
}

pub fn is_open() -> bool {
    unsafe { IsWindowVisible(hwnd()).as_bool() }
}

pub fn open(items: Vec<Item>, focused: usize, work: Rect) {
    let h = hwnd();
    if h.is_invalid() || items.is_empty() {
        return;
    }
    close_thumbnails();
    let s = unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0;
    let margin = (48.0 * s) as i32;
    let title_h = (30.0 * s) as i32;
    let gap = (24.0 * s) as i32;
    let area = Rect { x: margin, y: margin, w: work.w - 2 * margin, h: work.h - 2 * margin };
    let aspect = work.w as f32 / work.h.max(1) as f32;
    let rects = grid(items.len(), area, aspect, title_h, gap);

    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), work.x, work.y, work.w, work.h, SWP_SHOWWINDOW);
    }
    let cells: Vec<Cell> = items
        .into_iter()
        .zip(rects)
        .map(|(item, r)| {
            let rect = RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
            let area = RECT { bottom: rect.bottom - title_h, ..rect };
            let (thumb, thumb_rect) = if item.minimized {
                (None, area)
            } else {
                register_thumbnail(h, item.id, area)
            };
            Cell { item, rect, thumb_rect, thumb }
        })
        .collect();
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.selected = focused.min(cells.len() - 1);
        st.cells = cells;
    });
    unsafe {
        let _ = InvalidateRect(Some(h), None, true);
    }
    win::focus(win::id(h)); // so Esc / arrows / Enter reach us
}

/// Live DWM thumbnail of `source`, fitted inside `area` keeping its shape.
fn register_thumbnail(dest: HWND, source: Id, area: RECT) -> (Option<isize>, RECT) {
    unsafe {
        let Ok(thumb) = DwmRegisterThumbnail(dest, win::hwnd(source)) else { return (None, area) };
        let size = DwmQueryThumbnailSourceSize(thumb).unwrap_or_default();
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let fit = if size.cx > 0 && size.cy > 0 {
            let k = (aw as f32 / size.cx as f32).min(ah as f32 / size.cy as f32);
            let (w, h) = ((size.cx as f32 * k) as i32, (size.cy as f32 * k) as i32);
            let x = area.left + (aw - w) / 2;
            let y = area.top + (ah - h) / 2;
            RECT { left: x, top: y, right: x + w, bottom: y + h }
        } else {
            area
        };
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: fit,
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(thumb, &props);
        (Some(thumb), fit)
    }
}

fn close_thumbnails() {
    let thumbs: Vec<isize> =
        STATE.with(|s| s.borrow_mut().cells.drain(..).filter_map(|c| c.thumb).collect());
    for t in thumbs {
        unsafe {
            let _ = DwmUnregisterThumbnail(t);
        }
    }
}

pub fn close() {
    if !is_open() {
        return;
    }
    close_thumbnails();
    unsafe {
        let _ = ShowWindow(hwnd(), SW_HIDE);
    }
}

fn pick(index: usize) {
    let (id, main) = STATE.with(|s| {
        let s = s.borrow();
        (s.cells.get(index).map(|c| c.item.id), s.main)
    });
    close();
    if let Some(id) = id {
        unsafe {
            let _ = PostMessageW(Some(win::hwnd(main)), WM_OVERVIEW_PICK, WPARAM(0), LPARAM(id));
        }
    }
}

fn hit(x: i32, y: i32) -> Option<usize> {
    STATE.with(|s| {
        s.borrow().cells.iter().position(|c| {
            x >= c.rect.left && x < c.rect.right && y >= c.rect.top && y < c.rect.bottom
        })
    })
}

fn select(index: usize) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let i = index.min(s.cells.len().saturating_sub(1));
        let changed = s.selected != i;
        s.selected = i;
        changed
    });
    if changed {
        unsafe {
            let _ = InvalidateRect(Some(hwnd()), None, false);
        }
    }
}

/// Arrow keys: move through the grid in reading order; up/down jump a whole row.
fn move_selection(key: u16) {
    let (selected, n, per_row) = STATE.with(|s| {
        let s = s.borrow();
        let top = s.cells.first().map_or(0, |c| c.rect.top);
        let per_row = s.cells.iter().filter(|c| c.rect.top == top).count().max(1);
        (s.selected, s.cells.len(), per_row)
    });
    if n == 0 {
        return;
    }
    let next = match key {
        k if k == VK_LEFT.0 => selected.saturating_sub(1),
        k if k == VK_RIGHT.0 => (selected + 1).min(n - 1),
        k if k == VK_UP.0 => selected.saturating_sub(per_row),
        k if k == VK_DOWN.0 => (selected + per_row).min(n - 1),
        _ => selected,
    };
    select(next);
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

fn paint(h: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(h, &mut client);
        let s = GetDpiForWindow(h).max(96) as f32 / 96.0;
        fill(dc, &client, rgb(18, 18, 20));

        let font = CreateFontW(
            (16.0 * s) as i32, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32, w!("Segoe UI"),
        );
        let old_font = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);

        STATE.with(|st| {
            let st = st.borrow();
            for (i, c) in st.cells.iter().enumerate() {
                let pad = (6.0 * s) as i32;
                if i == st.selected {
                    // Blue ring around the selected thumbnail.
                    let ring = RECT {
                        left: c.thumb_rect.left - pad,
                        top: c.thumb_rect.top - pad,
                        right: c.thumb_rect.right + pad,
                        bottom: c.thumb_rect.bottom + pad,
                    };
                    fill(dc, &ring, rgb(0, 120, 215));
                    let inner = RECT { left: ring.left + 3, top: ring.top + 3, right: ring.right - 3, bottom: ring.bottom - 3 };
                    fill(dc, &inner, rgb(18, 18, 20));
                }
                if c.thumb.is_none() {
                    // Minimized (or no live preview): a placeholder card.
                    fill(dc, &c.thumb_rect, rgb(40, 40, 44));
                    SetTextColor(dc, rgb(150, 150, 155));
                    let mut r = c.thumb_rect;
                    let mut label: Vec<u16> = "Minimized".encode_utf16().collect();
                    DrawTextW(dc, &mut label, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                SetTextColor(dc, if i == st.selected { rgb(255, 255, 255) } else { rgb(200, 200, 205) });
                let mut title_rect = RECT { left: c.rect.left, top: c.rect.bottom - (26.0 * s) as i32, right: c.rect.right, bottom: c.rect.bottom };
                let mut title: Vec<u16> = c.item.title.encode_utf16().collect();
                DrawTextW(dc, &mut title, &mut title_rect, DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
        });

        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(h, &ps);
    }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(h);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            if let Some(i) = hit(x, y) {
                select(i);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            match hit(x, y) {
                Some(i) => pick(i),
                None => close(),
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wp.0 as u16;
            if key == VK_ESCAPE.0 {
                close();
            } else if key == VK_RETURN.0 {
                pick(STATE.with(|s| s.borrow().selected));
            } else {
                move_selection(key);
            }
            LRESULT(0)
        }
        // Clicking another app or Alt+Tab away closes the overview.
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            close();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0, y: 0, w: 1600, h: 900 };

    #[test]
    fn one_window_is_large_and_centred() {
        let g = grid(1, AREA, 16.0 / 9.0, 30, 20);
        assert_eq!(g.len(), 1);
        assert!(g[0].w > 1300);
        assert_eq!(g[0].x + g[0].w / 2, 800);
    }

    #[test]
    fn four_windows_make_a_two_by_two_grid() {
        let g = grid(4, AREA, 16.0 / 9.0, 30, 20);
        assert_eq!(g[0].y, g[1].y);
        assert!(g[2].y > g[0].y);
        assert_eq!(g[0].x, g[2].x);
    }

    #[test]
    fn short_last_row_is_centred_and_nothing_overflows() {
        for n in 1..=12 {
            let g = grid(n, AREA, 16.0 / 9.0, 30, 20);
            assert_eq!(g.len(), n);
            for r in &g {
                assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= 1600 && r.y + r.h <= 900, "n={n} {r:?}");
            }
        }
        let g = grid(3, Rect { w: 1000, h: 1000, ..AREA }, 16.0 / 9.0, 30, 20);
        if g[2].y > g[0].y {
            assert!((g[2].x + g[2].w / 2 - 500).abs() <= 1); // lone last item centred (±1 px rounding)
        }
    }
}
