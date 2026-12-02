//! The scrolling strip model: columns laid out left to right on an endless row.
//! Pure logic with no Win32 calls, so it can be unit-tested.

use std::collections::HashSet;

pub type Id = isize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
}

/// Width presets as a fraction of the viewport, cycled by the width shortcut.
pub const WIDTH_PRESETS: [f32; 4] = [1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0];
const MIN_WIDTH: f32 = 0.15;

/// A screen layout: how many windows are stacked in each column, left to right.
/// Columns share the screen width equally.
pub struct Preset {
    pub name: &'static str,
    pub shape: &'static [usize],
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "Full screen", shape: &[1] },
    Preset { name: "2 side by side", shape: &[1, 1] },
    Preset { name: "3 side by side", shape: &[1, 1, 1] },
    Preset { name: "Grid of 4 (2 x 2)", shape: &[2, 2] },
    Preset { name: "Grid of 5 (2 + 1 + 2)", shape: &[2, 1, 2] },
    Preset { name: "Grid of 6 (3 x 2)", shape: &[2, 2, 2] },
    Preset { name: "2 stacked + 1", shape: &[2, 1] },
    Preset { name: "1 + 2 stacked", shape: &[1, 2] },
];

#[derive(Debug, Clone)]
pub struct Column {
    /// Windows stacked top to bottom.
    pub windows: Vec<Id>,
    pub focused: usize,
    /// Fraction of the viewport width.
    pub width: f32,
    /// Show one window at a time at full height, with a tab bar on top.
    pub tabbed: bool,
    /// Width before the maximize button made this column full width.
    pub restore_width: Option<f32>,
}

impl Column {
    fn new(id: Id, width: f32) -> Self {
        Self::with(vec![id], width)
    }

    fn with(windows: Vec<Id>, width: f32) -> Self {
        Self { windows, focused: 0, width, tabbed: false, restore_width: None }
    }

    /// Tabs only make sense with more than one window.
    pub fn shows_tabs(&self) -> bool {
        self.tabbed && self.windows.len() > 1
    }

    fn focused_window(&self) -> Id {
        self.windows[self.focused.min(self.windows.len() - 1)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub id: Id,
    pub rect: Rect,
    /// False when the column lies entirely outside the viewport.
    pub visible: bool,
}

#[derive(Debug, Default)]
pub struct Strip {
    pub columns: Vec<Column>,
    pub focused: usize,
    /// Horizontal scroll offset in pixels (strip coordinates).
    pub scroll: f32,
    pub gap: i32,
    /// Minimized windows keep their spot on the strip (an empty gap).
    pub minimized: HashSet<Id>,
    /// Windows on another virtual desktop: kept in place but taking no space.
    pub hidden: HashSet<Id>,
    /// Height of the tab bar above a tabbed column, in pixels.
    pub tab_bar_h: i32,
}

/// Where to draw a tabbed column's tab bar.
#[derive(Debug, Clone, PartialEq)]
pub struct TabBar {
    pub rect: Rect,
    pub windows: Vec<Id>,
    pub active: Id,
    pub visible: bool,
}

pub fn snap_width(frac: f32) -> f32 {
    *WIDTH_PRESETS
        .iter()
        .min_by(|a, b| (*a - frac).abs().total_cmp(&(*b - frac).abs()))
        .unwrap()
}

impl Strip {
    pub fn new(gap: i32) -> Self {
        Self { gap, ..Default::default() }
    }

    pub fn find(&self, id: Id) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(c, col)| {
            col.windows.iter().position(|&w| w == id).map(|r| (c, r))
        })
    }

    pub fn contains(&self, id: Id) -> bool {
        self.find(id).is_some()
    }

    /// The focused window. It may be minimized: focusing it is how it comes back.
    pub fn focused_window(&self) -> Option<Id> {
        self.columns.get(self.focused).map(Column::focused_window)
    }

    pub fn is_minimized(&self, id: Id) -> bool {
        self.minimized.contains(&id)
    }

    /// Minimized windows keep their spot on the strip (an empty gap) so swiping or
    /// a shortcut can still reach them; they just aren't placed while minimized.
    pub fn set_minimized(&mut self, id: Id, minimized: bool) -> bool {
        if !self.contains(id) {
            return false;
        }
        if minimized { self.minimized.insert(id) } else { self.minimized.remove(&id) }
    }

    /// Not placed right now: minimized, or hidden by another virtual desktop.
    fn is_shown(&self, id: Id) -> bool {
        !self.minimized.contains(&id) && !self.hidden.contains(&id)
    }

    /// Windows on another virtual desktop (Windows "cloaks" them). Unlike minimized
    /// windows they take no space and are skipped, but keep their place, width and
    /// stack/tabs, so switching back restores the strip exactly.
    pub fn set_hidden(&mut self, id: Id, hidden: bool) -> bool {
        if !self.contains(id) {
            return false;
        }
        let changed = if hidden { self.hidden.insert(id) } else { self.hidden.remove(&id) };
        if changed && hidden {
            self.move_focus_off_collapsed();
        }
        changed
    }

    /// A column whose windows are all on another virtual desktop.
    pub fn is_collapsed(&self, c: usize) -> bool {
        self.columns[c].windows.iter().all(|w| self.hidden.contains(w))
    }

    fn move_focus_off_collapsed(&mut self) {
        if self.columns.is_empty() || !self.is_collapsed(self.focused) {
            return;
        }
        let left = (0..self.focused).rev().find(|&c| !self.is_collapsed(c));
        let right = (self.focused + 1..self.columns.len()).find(|&c| !self.is_collapsed(c));
        if let Some(c) = left.or(right) {
            self.focused = c;
        }
    }

    fn clamp_focus(&mut self) {
        self.focused = self.focused.min(self.columns.len().saturating_sub(1));
    }

    /// Append at the far right without moving focus (used when adopting existing windows).
    pub fn push(&mut self, id: Id, width: f32) {
        self.columns.push(Column::new(id, width));
    }

    /// New windows open to the right of the focused column and take focus.
    pub fn insert_after_focused(&mut self, id: Id, width: f32) {
        let at = if self.columns.is_empty() { 0 } else { self.focused + 1 };
        self.columns.insert(at, Column::new(id, width));
        self.focused = at;
    }

    pub fn remove(&mut self, id: Id) -> bool {
        let Some((c, r)) = self.find(id) else { return false };
        self.minimized.remove(&id);
        self.hidden.remove(&id);
        let col = &mut self.columns[c];
        col.windows.remove(r);
        if col.windows.is_empty() {
            self.columns.remove(c);
            // Fall back to the left neighbour, like closing a tab.
            if self.focused > c || (self.focused == c && c > 0) {
                self.focused -= 1;
            }
        } else if col.focused > r || col.focused >= col.windows.len() {
            col.focused = col.focused.saturating_sub(1);
        }
        self.focused = self.focused.min(self.columns.len().saturating_sub(1));
        true
    }

    /// Returns true if focus changed.
    pub fn focus_window(&mut self, id: Id) -> bool {
        let Some((c, r)) = self.find(id) else { return false };
        let changed = self.focused != c || self.columns[c].focused != r;
        self.focused = c;
        self.columns[c].focused = r;
        changed
    }

    /// Next column in direction `delta` (±1), skipping ones on another virtual desktop.
    fn neighbour(&self, delta: isize) -> Option<usize> {
        let mut c = self.focused as isize + delta;
        while c >= 0 && c < self.columns.len() as isize {
            if !self.is_collapsed(c as usize) {
                return Some(c as usize);
            }
            c += delta;
        }
        None
    }

    pub fn focus_column(&mut self, delta: isize) -> bool {
        let Some(next) = self.neighbour(delta) else { return false };
        self.focused = next;
        true
    }

    /// Like `focus_column`, but past the last column comes the first (and vice versa).
    pub fn focus_column_wrapping(&mut self, delta: isize) -> bool {
        if self.focus_column(delta) {
            return true;
        }
        // At the end: continue from the far other end.
        let n = self.columns.len();
        let shown = |c: &usize| !self.is_collapsed(*c);
        let wrapped = if delta > 0 { (0..n).find(shown) } else { (0..n).rev().find(shown) };
        match wrapped {
            Some(c) if c != self.focused => {
                self.focused = c;
                true
            }
            _ => false,
        }
    }

    pub fn focus_row(&mut self, delta: isize) -> bool {
        let Some(col) = self.columns.get_mut(self.focused) else { return false };
        let next = col.focused as isize + delta;
        if next < 0 || next >= col.windows.len() as isize {
            return false;
        }
        col.focused = next as usize;
        true
    }

    /// Move the focused column past its next visible neighbour.
    pub fn move_column(&mut self, delta: isize) -> bool {
        let Some(next) = self.neighbour(delta) else { return false };
        let col = self.columns.remove(self.focused);
        self.columns.insert(next, col);
        self.focused = next;
        true
    }

    pub fn cycle_width(&mut self) -> bool {
        let Some(col) = self.columns.get_mut(self.focused) else { return false };
        col.width = WIDTH_PRESETS
            .iter()
            .copied()
            .find(|&p| p > col.width + 0.01)
            .unwrap_or(WIDTH_PRESETS[0]);
        true
    }

    /// Break up every stack/grid so each window has its own column of width `frac`.
    pub fn unstack_all(&mut self, frac: f32) {
        let focused = self.focused_window();
        let columns = std::mem::take(&mut self.columns);
        self.columns = columns
            .into_iter()
            .flat_map(|c| c.windows.into_iter().map(move |w| Column::new(w, frac)))
            .collect();
        self.focused = 0;
        if let Some(id) = focused {
            self.focus_window(id);
        }
        self.clamp_focus();
    }

    /// True when every window has its own column of width `frac` (nothing stacked or gridded).
    pub fn is_uniform(&self, frac: f32) -> bool {
        self.columns.iter().all(|c| c.windows.len() == 1 && (c.width - frac).abs() < 0.01)
    }

    pub fn set_width(&mut self, id: Id, frac: f32) {
        if let Some((c, _)) = self.find(id) {
            self.columns[c].width = frac.clamp(MIN_WIDTH, 1.0);
        }
    }

    /// Move the focused window into the column on its left.
    pub fn stack_left(&mut self) -> bool {
        let c = self.focused;
        if c == 0 || c >= self.columns.len() {
            return false;
        }
        let col = &mut self.columns[c];
        let id = col.windows.remove(col.focused.min(col.windows.len() - 1));
        if col.windows.is_empty() {
            self.columns.remove(c);
        } else {
            col.focused = col.focused.min(col.windows.len() - 1);
        }
        let target = &mut self.columns[c - 1];
        target.windows.push(id);
        target.focused = target.windows.len() - 1;
        self.focused = c - 1;
        true
    }

    /// Pop the focused window out of its stack into a new column on the right.
    pub fn unstack(&mut self) -> bool {
        let c = self.focused;
        let Some(col) = self.columns.get_mut(c) else { return false };
        if col.windows.len() < 2 {
            return false;
        }
        let r = col.focused.min(col.windows.len() - 1);
        let id = col.windows.remove(r);
        col.focused = col.focused.min(col.windows.len() - 1);
        let width = col.width;
        self.columns.insert(c + 1, Column::new(id, width));
        self.focused = c + 1;
        true
    }

    /// Arrange the focused window and the ones after it (or before, near the end of the
    /// strip) into `shape`. Returns the index of the layout's first column.
    pub fn apply_layout(&mut self, shape: &[usize]) -> Option<usize> {
        // Only shown (not minimized) windows count towards the layout.
        let shown_in = |c: &Column| c.windows.iter().filter(|&&w| self.is_shown(w)).count();
        let total: usize = self.columns.iter().map(shown_in).sum();
        if total == 0 || shape.is_empty() {
            return None;
        }
        let needed = shape.iter().sum::<usize>().min(total);
        let focused_window = self.focused_window();

        // Whole columns from the focused one rightwards; extend left if we run out.
        let (mut a, mut b, mut count) = (self.focused, self.focused, 0);
        while count < needed && b < self.columns.len() {
            count += shown_in(&self.columns[b]);
            b += 1;
        }
        while count < needed && a > 0 {
            a -= 1;
            count += shown_in(&self.columns[a]);
        }

        let (mut taken, hidden): (Vec<Id>, Vec<Id>) = self.columns[a..b]
            .iter()
            .flat_map(|c| c.windows.iter().copied())
            .partition(|&w| self.is_shown(w));
        let mut extra = taken.split_off(needed);
        extra.extend(hidden); // minimized / other-desktop ones wait in a column after the layout
        let leftover_width = self.columns[b - 1].width;

        // With fewer windows than the shape wants, fill columns in order and drop the rest.
        let mut remaining = needed;
        let shape: Vec<usize> = shape
            .iter()
            .map_while(|&n| {
                (remaining > 0).then(|| {
                    let k = n.min(remaining);
                    remaining -= k;
                    k
                })
            })
            .collect();
        let width = 1.0 / shape.len() as f32;
        let mut windows = taken.into_iter();
        let mut new_cols: Vec<Column> = shape
            .iter()
            .map(|&k| Column::with(windows.by_ref().take(k).collect(), width))
            .collect();
        if !extra.is_empty() {
            new_cols.push(Column::with(extra, leftover_width));
        }
        self.columns.splice(a..b, new_cols);

        self.focused = a;
        if let Some(id) = focused_window {
            self.focus_window(id);
        }
        Some(a)
    }

    // ---- geometry ----

    /// Scroll offset that puts column `i` at the left edge of the screen.
    pub fn column_left(&self, i: usize, vw: i32) -> f32 {
        let x = self.spans(vw).get(i).map_or(0, |&(x, _)| x - self.gap);
        (x as f32).clamp(0.0, self.max_scroll(vw))
    }

    pub fn width_px(&self, frac: f32, vw: i32) -> i32 {
        (((vw - self.gap) as f32 * frac).round() as i32 - self.gap).max(50)
    }

    /// Inverse of `width_px`.
    pub fn frac_for_px(&self, px: i32, vw: i32) -> f32 {
        (px + self.gap) as f32 / (vw - self.gap).max(1) as f32
    }

    /// (left edge, width) of each column in strip coordinates.
    pub fn spans(&self, vw: i32) -> Vec<(i32, i32)> {
        let mut x = self.gap;
        (0..self.columns.len())
            .map(|i| {
                // On another virtual desktop: takes no space at all.
                if self.is_collapsed(i) {
                    return (x, 0);
                }
                let w = self.width_px(self.columns[i].width, vw);
                let span = (x, w);
                x += w + self.gap;
                span
            })
            .collect()
    }

    pub fn total_width(&self, vw: i32) -> i32 {
        self.spans(vw).iter().rev().find(|s| s.1 > 0).map_or(0, |&(x, w)| x + w + self.gap)
    }

    pub fn max_scroll(&self, vw: i32) -> f32 {
        (self.total_width(vw) - vw).max(0) as f32
    }

    /// Resting positions after a swipe: every column's left edge, plus the far right end.
    pub fn nearest_snap(&self, scroll: f32, vw: i32) -> f32 {
        let max = self.max_scroll(vw);
        self.spans(vw)
            .iter()
            .filter(|s| s.1 > 0)
            .map(|&(x, _)| ((x - self.gap) as f32).min(max))
            .chain(std::iter::once(max))
            .min_by(|a, b| (a - scroll).abs().total_cmp(&(b - scroll).abs()))
            .unwrap_or(0.0)
    }

    fn fully_visible(&self, col: usize, scroll: f32, vw: i32) -> bool {
        self.spans(vw).get(col).is_some_and(|&(x, w)| {
            x as f32 >= scroll && (x + w) as f32 <= scroll + vw as f32
        })
    }

    /// After a swipe lands at `scroll`: keep focus if that column is still fully on screen,
    /// otherwise focus the column nearest the middle of the screen.
    pub fn focus_landed(&mut self, scroll: f32, vw: i32) {
        if self.fully_visible(self.focused, scroll, vw) {
            return;
        }
        let mid = scroll + vw as f32 / 2.0;
        if let Some((i, _)) = self.spans(vw).iter().enumerate().filter(|(_, s)| s.1 > 0).min_by(|(_, a), (_, b)| {
            let da = (a.0 as f32 + a.1 as f32 / 2.0 - mid).abs();
            let db = (b.0 as f32 + b.1 as f32 / 2.0 - mid).abs();
            da.total_cmp(&db)
        }) {
            self.focused = i;
        }
    }

    /// The smallest scroll change that brings the focused column fully into view.
    pub fn target_scroll(&self, vw: i32) -> f32 {
        let spans = self.spans(vw);
        let Some(&(x, w)) = spans.get(self.focused) else { return 0.0 };
        let left = (x - self.gap) as f32;
        let right = (x + w + self.gap) as f32;
        let mut s = self.scroll;
        if left < s {
            s = left;
        }
        if right > s + vw as f32 {
            s = right - vw as f32;
        }
        let max = (self.total_width(vw) - vw).max(0) as f32;
        s.clamp(0.0, max)
    }

    /// The window a tabbed column is showing: its focused one, or the first not minimized.
    fn active_tab(&self, col: &Column) -> Id {
        let f = col.focused_window();
        if self.is_shown(f) {
            return f;
        }
        col.windows.iter().copied().find(|&id| self.is_shown(id)).unwrap_or(f)
    }

    /// The maximize button: make the window's column full width, or (pressed again on a
    /// full-width column) go back to the width it had. Stacks and tabs stay as they are.
    pub fn toggle_full_width(&mut self, id: Id) -> bool {
        let Some((c, _)) = self.find(id) else { return false };
        let col = &mut self.columns[c];
        if col.width < 0.99 {
            col.restore_width = Some(col.width);
            col.width = 1.0;
        } else if let Some(w) = col.restore_width.take() {
            col.width = w;
        } else {
            return false; // already full width with nothing to go back to
        }
        true
    }

    pub fn toggle_tabs(&mut self) -> bool {
        let Some(col) = self.columns.get_mut(self.focused) else { return false };
        col.tabbed = !col.tabbed;
        true
    }

    /// Screen rectangles for every window at the current scroll offset.
    /// Hidden tabs come back with `visible: false` so they get parked off screen.
    pub fn layout(&self, viewport: Rect) -> Vec<Placement> {
        let scroll = self.scroll.round() as i32;
        let mut out = Vec::new();
        for (col, (x, w)) in self.columns.iter().zip(self.spans(viewport.w)) {
            // Minimized windows leave an empty gap; the others in a stack share the height.
            let shown: Vec<Id> = col.windows.iter().copied().filter(|&id| self.is_shown(id)).collect();
            if shown.is_empty() {
                continue;
            }
            let sx = viewport.x + x - scroll;
            let visible = sx < viewport.right() && sx + w > viewport.x;
            if col.shows_tabs() {
                let active = self.active_tab(col);
                let y = viewport.y + self.gap + self.tab_bar_h;
                let h = (viewport.h - 2 * self.gap - self.tab_bar_h).max(50);
                for &id in &shown {
                    let on = id == active;
                    out.push(Placement { id, rect: Rect { x: sx, y, w, h }, visible: visible && on });
                }
                continue;
            }
            let n = shown.len() as i32;
            let h = ((viewport.h - self.gap * (n + 1)) / n).max(50);
            for (i, &id) in shown.iter().enumerate() {
                let y = viewport.y + self.gap + i as i32 * (h + self.gap);
                out.push(Placement { id, rect: Rect { x: sx, y, w, h }, visible });
            }
        }
        out
    }

    /// Tab bars for tabbed columns, at the current scroll offset.
    pub fn tab_bars(&self, viewport: Rect) -> Vec<TabBar> {
        let scroll = self.scroll.round() as i32;
        self.columns
            .iter()
            .zip(self.spans(viewport.w))
            .filter(|(col, (_, w))| col.shows_tabs() && *w > 0)
            .map(|(col, (x, w))| {
                let sx = viewport.x + x - scroll;
                TabBar {
                    rect: Rect { x: sx, y: viewport.y + self.gap, w, h: self.tab_bar_h },
                    windows: col.windows.clone(),
                    active: self.active_tab(col),
                    // Only when fully on screen, so a bar never spills onto another monitor.
                    visible: sx >= viewport.x && sx + w <= viewport.right(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VW: i32 = 1000;

    fn strip(ids: &[Id]) -> Strip {
        let mut s = Strip::new(10);
        for &id in ids {
            s.push(id, 0.5);
        }
        s
    }

    #[test]
    fn two_halves_fill_viewport_exactly() {
        let s = strip(&[1, 2]);
        assert_eq!(s.total_width(VW), VW);
    }

    #[test]
    fn insert_goes_right_of_focus_and_takes_focus() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 0;
        s.insert_after_focused(9, 0.5);
        assert_eq!(s.columns[1].windows, vec![9]);
        assert_eq!(s.focused_window(), Some(9));
    }

    #[test]
    fn removing_focused_falls_back_left() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 2;
        s.remove(3);
        assert_eq!(s.focused_window(), Some(2));
        s.focused = 0;
        s.remove(1);
        assert_eq!(s.focused_window(), Some(2));
        s.remove(2);
        assert_eq!(s.focused_window(), None);
    }

    #[test]
    fn removing_left_of_focus_keeps_same_window_focused() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 2;
        s.remove(1);
        assert_eq!(s.focused_window(), Some(3));
    }

    #[test]
    fn scroll_reveals_focused_column() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 3;
        let t = s.target_scroll(VW);
        assert_eq!(t, (s.total_width(VW) - VW) as f32);
        s.scroll = t;
        s.focused = 0;
        assert_eq!(s.target_scroll(VW), 0.0);
    }

    #[test]
    fn scroll_does_not_move_when_focus_already_visible() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 1;
        assert_eq!(s.target_scroll(VW), 0.0);
    }

    #[test]
    fn offscreen_columns_are_marked_invisible() {
        let s = strip(&[1, 2, 3]);
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let p = s.layout(vp);
        assert!(p[0].visible && p[1].visible && !p[2].visible);
    }

    #[test]
    fn stack_and_unstack_round_trip() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 1;
        assert!(s.stack_left());
        assert_eq!(s.columns.len(), 2);
        assert_eq!(s.columns[0].windows, vec![1, 2]);
        assert_eq!(s.focused_window(), Some(2));
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let p = s.layout(vp);
        assert_eq!(p[0].rect.x, p[1].rect.x);
        assert!(p[1].rect.y > p[0].rect.y);
        assert!(s.unstack());
        assert_eq!(s.columns.len(), 3);
        assert_eq!(s.focused_window(), Some(2));
    }

    #[test]
    fn cycle_width_wraps() {
        let mut s = strip(&[1]);
        s.cycle_width();
        assert!((s.columns[0].width - 2.0 / 3.0).abs() < 1e-6);
        s.cycle_width();
        assert_eq!(s.columns[0].width, 1.0);
        s.cycle_width();
        assert!((s.columns[0].width - 1.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn width_px_round_trips() {
        let s = Strip::new(10);
        let px = s.width_px(0.5, VW);
        assert!((s.frac_for_px(px, VW) - 0.5).abs() < 0.01);
    }

    #[test]
    fn swipe_snaps_to_column_edges() {
        let s = strip(&[1, 2, 3, 4]); // halves: edges at 0, 495, 990 (= max)
        assert_eq!(s.max_scroll(VW), 990.0);
        assert_eq!(s.nearest_snap(180.0, VW), 0.0);
        assert_eq!(s.nearest_snap(320.0, VW), 495.0);
        assert_eq!(s.nearest_snap(5000.0, VW), s.max_scroll(VW));
        assert_eq!(s.nearest_snap(-300.0, VW), 0.0);
    }

    #[test]
    fn landing_keeps_visible_focus_else_picks_middle() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 1;
        s.focus_landed(0.0, VW);
        assert_eq!(s.focused, 1); // still on screen
        s.focus_landed(990.0, VW);
        assert_eq!(s.focused, 2); // scrolled away: nearest the middle, leftmost on a tie
    }

    fn shape_of(s: &Strip) -> Vec<Vec<Id>> {
        s.columns.iter().map(|c| c.windows.clone()).collect()
    }

    #[test]
    fn grid_of_four_takes_focused_and_following() {
        let mut s = strip(&[1, 2, 3, 4, 5, 6]);
        s.focused = 1;
        assert_eq!(s.apply_layout(&[2, 2]), Some(1));
        assert_eq!(shape_of(&s), vec![vec![1], vec![2, 3], vec![4, 5], vec![6]]);
        assert_eq!(s.columns[1].width, 0.5);
        assert_eq!(s.focused_window(), Some(2));
        // The 2x2 grid exactly fills the screen.
        let left = s.column_left(1, VW);
        let spans = s.spans(VW);
        assert_eq!(spans[2].0 + spans[2].1 + s.gap - left as i32, VW);
    }

    #[test]
    fn layout_near_end_extends_left() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 3;
        assert_eq!(s.apply_layout(&[1, 1, 1]), Some(1));
        assert_eq!(shape_of(&s), vec![vec![1], vec![2], vec![3], vec![4]]);
        assert_eq!(s.focused_window(), Some(4));
    }

    #[test]
    fn layout_with_too_few_windows_fills_what_it_can() {
        let mut s = strip(&[1, 2, 3]);
        s.apply_layout(&[2, 2, 2]);
        assert_eq!(shape_of(&s), vec![vec![1, 2], vec![3]]);
        assert_eq!(s.columns[0].width, 0.5);
    }

    #[test]
    fn layout_splits_an_overfull_stack() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 1;
        s.stack_left(); // columns: [1, 2], [3]; focus on column 0
        assert_eq!(s.apply_layout(&[1]), Some(0));
        assert_eq!(shape_of(&s), vec![vec![1], vec![2], vec![3]]);
        assert_eq!(s.columns[0].width, 1.0);
    }

    #[test]
    fn minimized_window_leaves_a_gap_in_its_spot() {
        let mut s = strip(&[1, 2, 3]);
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let before = s.layout(vp);
        s.set_minimized(2, true);
        let after = s.layout(vp);
        // Not placed while minimized...
        assert_eq!(after.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1, 3]);
        // ...but its neighbours don't move into its space.
        assert_eq!(after[1].rect, before[2].rect);
        assert_eq!(s.total_width(VW), strip(&[1, 2, 3]).total_width(VW));
    }

    #[test]
    fn navigation_reaches_minimized_windows() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 0;
        s.set_minimized(2, true);
        assert!(s.focus_column(1));
        assert_eq!(s.focused_window(), Some(2)); // the app restores it on focus
        assert!(s.is_minimized(2));
    }

    #[test]
    fn minimize_all_then_restore_keeps_order() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 2;
        for id in 1..=4 {
            s.set_minimized(id, true);
        }
        assert_eq!(s.focused_window(), Some(3));
        for id in [3, 1, 4, 2] {
            s.set_minimized(id, false); // Windows restores in any order
        }
        assert_eq!(shape_of(&s), vec![vec![1], vec![2], vec![3], vec![4]]);
        assert!(s.minimized.is_empty());
    }

    #[test]
    fn layout_ignores_minimized_windows() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 0;
        s.set_minimized(2, true);
        s.apply_layout(&[1, 1]);
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let ids: Vec<Id> = s.layout(vp).iter().filter(|p| p.visible).map(|p| p.id).collect();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn unstack_all_turns_a_grid_back_into_pages() {
        let mut s = strip(&[1, 2, 3, 4, 5]);
        s.focused = 2;
        s.apply_layout(&[2, 2]); // [1], [2, 3], [4, 5]; extends left at the end of the strip
        assert!(!s.is_uniform(1.0));
        s.unstack_all(1.0);
        assert_eq!(shape_of(&s), vec![vec![1], vec![2], vec![3], vec![4], vec![5]]);
        assert!(s.is_uniform(1.0));
        assert_eq!(s.focused_window(), Some(3));
    }

    #[test]
    fn tabbed_column_shows_one_window_under_a_tab_bar() {
        let mut s = strip(&[1, 2, 3]);
        s.tab_bar_h = 30;
        s.focused = 1;
        s.stack_left(); // [1, 2], [3]; focus on 2
        s.focused = 0;
        assert!(s.toggle_tabs());
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let p = s.layout(vp);
        let one = p.iter().find(|p| p.id == 1).unwrap();
        let two = p.iter().find(|p| p.id == 2).unwrap();
        assert!(two.visible && !one.visible); // only the focused tab is shown
        assert_eq!(two.rect.y, 10 + 30);
        assert_eq!(two.rect.h, 800 - 20 - 30); // full height minus the bar
        let bars = s.tab_bars(vp);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].windows, vec![1, 2]);
        assert_eq!(bars[0].active, 2);
        assert_eq!(bars[0].rect.h, 30);
        // Switching tabs = moving focus within the column.
        assert!(s.focus_row(-1));
        assert_eq!(s.tab_bars(vp)[0].active, 1);
        assert!(s.layout(vp).iter().find(|p| p.id == 1).unwrap().visible);
    }

    #[test]
    fn single_window_tabbed_column_has_no_bar_and_untabbing_restores_split() {
        let mut s = strip(&[1, 2]);
        s.tab_bar_h = 30;
        s.toggle_tabs();
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        assert!(s.tab_bars(vp).is_empty());
        s.focused = 1;
        s.stack_left(); // the tabbed column gains a second window
        assert_eq!(s.tab_bars(vp).len(), 1);
        s.toggle_tabs();
        assert!(s.tab_bars(vp).is_empty());
        assert!(s.layout(vp).iter().all(|p| p.visible)); // back to a split stack
    }

    #[test]
    fn maximize_toggles_full_width_and_keeps_the_tab_group() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 1;
        s.stack_left();
        s.toggle_tabs(); // [1, 2] tabbed at 0.5, [3]
        assert!(s.toggle_full_width(1));
        assert_eq!(s.columns[0].width, 1.0);
        assert_eq!(s.columns[0].windows, vec![1, 2]);
        assert!(s.columns[0].tabbed);
        assert!(s.toggle_full_width(2)); // maximize again (any window in it): back to half
        assert_eq!(s.columns[0].width, 0.5);
        s.columns[1].width = 1.0;
        assert!(!s.toggle_full_width(3)); // full already, nothing remembered
    }

    #[test]
    fn focus_wraps_around_the_ends() {
        let mut s = strip(&[1, 2, 3, 4]);
        s.focused = 3;
        assert!(s.focus_column_wrapping(1));
        assert_eq!(s.focused_window(), Some(1)); // after 4 comes 1
        assert!(s.focus_column_wrapping(-1));
        assert_eq!(s.focused_window(), Some(4)); // before 1 comes 4
        assert!(s.focus_column_wrapping(1));
        assert!(s.focus_column_wrapping(1));
        assert_eq!(s.focused_window(), Some(2)); // normal steps still normal
        let mut one = strip(&[1]);
        assert!(!one.focus_column_wrapping(1));
    }

    #[test]
    fn other_desktop_windows_take_no_space_and_come_back_in_place() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 1;
        s.stack_left(); // [1, 2], [3]
        s.toggle_tabs();
        s.columns[1].width = 1.0;
        // Switch virtual desktop: Windows cloaks the tab group.
        s.set_hidden(1, true);
        s.set_hidden(2, true);
        assert_eq!(s.focused_window(), Some(3)); // focus moved off the hidden group
        let vp = Rect { x: 0, y: 0, w: VW, h: 800 };
        let p = s.layout(vp);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, 3);
        assert_eq!(p[0].rect.x, 10); // nothing to its left takes space
        assert!(s.tab_bars(vp).is_empty());
        assert_eq!(s.total_width(VW), VW);
        assert!(!s.focus_column(-1)); // can't move onto hidden windows
        assert!(!s.focus_column_wrapping(1)); // nothing else to wrap to
        // Switch back: same order, stack, tabs and widths.
        s.set_hidden(1, false);
        s.set_hidden(2, false);
        assert_eq!(shape_of(&s), vec![vec![1, 2], vec![3]]);
        assert!(s.columns[0].tabbed);
        assert_eq!(s.columns[1].width, 1.0);
        assert_eq!(s.tab_bars(vp).len(), 1);
    }

    #[test]
    fn navigation_and_moves_skip_other_desktop_columns() {
        let mut s = strip(&[1, 2, 3]);
        s.set_hidden(2, true);
        s.focused = 0;
        assert!(s.focus_column(1));
        assert_eq!(s.focused_window(), Some(3));
        assert!(s.focus_column_wrapping(1));
        assert_eq!(s.focused_window(), Some(1)); // wraps past the hidden one too
        assert!(s.move_column(1)); // jumps past the hidden column and swaps with 3
        assert_eq!(shape_of(&s), vec![vec![2], vec![3], vec![1]]); // visible order: 3, 1
        assert_eq!(s.nearest_snap(400.0, VW), 0.0); // hidden column is never a stop
    }

    #[test]
    fn move_column_swaps() {
        let mut s = strip(&[1, 2, 3]);
        s.focused = 0;
        assert!(s.move_column(1));
        assert_eq!(s.columns[1].windows, vec![1]);
        assert_eq!(s.focused, 1);
        assert!(!s.move_column(5));
    }
}
