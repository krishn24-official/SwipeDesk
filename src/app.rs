//! Reel's state machine: reacts to window events and shortcuts, keeps the strip laid out.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, KillTimer,
    SetTimer,
};

use crate::gesture::Swipe;
use crate::overlay;
use crate::overview;
use crate::settings::Settings;
use crate::strip::{Id, PRESETS, Rect, Strip, snap_width};
use crate::win;

pub const TIMER_ANIM: usize = 1;
pub const TIMER_PENDING: usize = 2;
pub const TIMER_SWIPE: usize = 3;
/// One display frame at 60 Hz.
const FRAME_MS: u32 = 16;

const NEW_WINDOW_WIDTH: f32 = 0.5;
const ANIM_DURATION: Duration = Duration::from_millis(180);
/// New windows often reposition themselves right after appearing; wait before adopting.
const SETTLE: Duration = Duration::from_millis(120);
/// Parked (fully off-viewport) columns go this far beyond every monitor.
const PARK_MARGIN: i32 = 200;
/// How much of the release velocity carries on as momentum.
const FLICK_SECONDS: f32 = 0.15;

#[derive(Debug, Clone, Copy)]
pub enum Cmd {
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    MoveLeft,
    MoveRight,
    CycleWidth,
    Stack,
    Unstack,
    /// Index into `strip::PRESETS`.
    Layout(usize),
    /// Every window full screen (swipe flips between them like pages), or back to halves.
    ToggleFullScreenMode,
    /// Take the active window off the strip so it floats freely, or put it back.
    ToggleFloat,
    /// Show/hide the position indicator (mini-map).
    ToggleIndicator,
}

struct Anim {
    from: f32,
    to: f32,
    start: Instant,
}

pub struct App {
    own: isize,
    pub enabled: bool,
    strip: Strip,
    monitor: isize,
    viewport: Rect,
    placed: HashMap<Id, Rect>,
    anim: Option<Anim>,
    pending: Vec<(Id, Instant)>,
    dragging: Option<Id>,
    swiping: bool,
    swipe_dirty: bool,
    pub settings: Settings,
    /// Windows the user took off the strip; never re-adopted while they exist.
    floating: HashSet<Id>,
    last_snapshot: Option<overlay::Snapshot>,
    wheel_acc: i32,
}

macro_rules! log {
    ($($t:tt)*) => { if cfg!(debug_assertions) { eprintln!($($t)*) } };
}

impl App {
    pub fn new(own: isize) -> Self {
        Self {
            own,
            enabled: false,
            strip: Strip::new(0),
            monitor: 0,
            viewport: Rect::default(),
            placed: HashMap::new(),
            anim: None,
            pending: Vec::new(),
            dragging: None,
            swiping: false,
            swipe_dirty: false,
            settings: Settings::load(),
            floating: HashSet::new(),
            last_snapshot: None,
            wheel_acc: 0,
        }
    }

    fn new_window_width(&self) -> f32 {
        if self.settings.full_screen_mode { 1.0 } else { NEW_WINDOW_WIDTH }
    }

    fn should_manage(&self, id: Id) -> bool {
        !self.floating.contains(&id) && win::is_manageable(id) && win::monitor_of(id) == self.monitor
    }

    /// Adopt every existing window on the primary monitor, ordered by where it sits now.
    pub fn start(&mut self) {
        self.enabled = true;
        // Re-read settings so Pause + Resume picks up edits to the settings file.
        self.settings = Settings::load();
        self.monitor = win::primary_monitor();
        self.viewport = win::work_area(self.monitor);
        self.strip = Strip::new(self.settings.gap);

        let candidates: Vec<Id> = win::top_level_windows()
            .into_iter()
            .filter(|&id| {
                !self.floating.contains(&id)
                    && win::is_app_window(id)
                    && win::monitor_of(id) == self.monitor
            })
            .collect();
        let (minimized, open): (Vec<Id>, Vec<Id>) =
            candidates.into_iter().partition(|&id| win::is_minimized(id));
        let mut found: Vec<(Id, i32, f32)> = open
            .into_iter()
            .filter_map(|id| {
                let f = win::frame_rect(id)?;
                Some((id, f.x, f.w as f32 / self.viewport.w as f32))
            })
            .collect();
        found.sort_by_key(|&(_, x, _)| x);
        // Already-minimized windows join at the end, so swiping can still reach them.
        found.extend(minimized.into_iter().map(|id| (id, i32::MAX, NEW_WINDOW_WIDTH)));

        let fg = win::id(unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() });
        for (id, _, frac) in found {
            win::remember_original(id);
            let width = if self.settings.full_screen_mode { 1.0 } else { snap_width(frac) };
            self.strip.push(id, width);
            if win::is_minimized(id) {
                self.strip.set_minimized(id, true);
            }
            log!("adopt  {:>10x} {}", id, win::title(id));
        }
        self.strip.focus_window(fg);
        self.relayout(false);
    }

    /// Stop managing and put every window back where it was.
    pub fn stop(&mut self) {
        self.enabled = false;
        self.end_swipe();
        self.stop_anim();
        unsafe {
            let _ = KillTimer(Some(win::hwnd(self.own)), TIMER_PENDING);
        }
        self.pending.clear();
        self.placed.clear();
        self.strip = Strip::new(self.settings.gap);
        self.last_snapshot = None;
        overlay::hide();
        overview::close();
        win::restore_all_originals();
    }

    pub fn toggle(&mut self) {
        if self.enabled { self.stop() } else { self.start() }
    }

    pub fn command(&mut self, cmd: Cmd) {
        if !self.enabled {
            log!("key    {cmd:?} ignored: Reel is paused (Ctrl+Alt+P to resume)");
            return;
        }
        if self.sync_minimized() {
            self.relayout(false);
        }
        let target = self.strip.focused_window().map_or_else(|| "nothing".into(), win::title);
        log!("key    {cmd:?} on \"{target}\"");
        if let Cmd::Layout(i) = cmd {
            let Some(preset) = PRESETS.get(i) else { return };
            if let Some(first) = self.strip.apply_layout(preset.shape) {
                // Line the layout up with the left edge so it fills the screen.
                let target = self.strip.column_left(first, self.viewport.w);
                self.scroll_to(target, true);
                self.focus_current();
            }
            return;
        }
        if let Cmd::ToggleFullScreenMode = cmd {
            // After a grid/layout, the first press just goes back to full-screen pages.
            // Only when everything is already full screen does it turn the mode off.
            if !self.settings.full_screen_mode || self.strip.is_uniform(1.0) {
                self.settings.full_screen_mode = !self.settings.full_screen_mode;
                self.settings.save();
            }
            log!("mode   full screen: {}", self.settings.full_screen_mode);
            self.strip.unstack_all(self.new_window_width());
            // Land on the focused window's own page.
            if let Some(id) = self.strip.focused_window()
                && let Some((c, _)) = self.strip.find(id)
            {
                let target = self.strip.column_left(c, self.viewport.w);
                self.scroll_to(target, true);
            } else {
                self.relayout(true);
            }
            return;
        }
        if let Cmd::ToggleFloat = cmd {
            self.toggle_float();
            return;
        }
        if let Cmd::ToggleIndicator = cmd {
            self.settings.show_indicator = !self.settings.show_indicator;
            self.settings.save();
            if self.settings.show_indicator {
                self.show_indicator();
            } else {
                overlay::hide();
            }
            return;
        }
        let s = &mut self.strip;
        let changed = match cmd {
            Cmd::Layout(_) | Cmd::ToggleFullScreenMode | Cmd::ToggleFloat | Cmd::ToggleIndicator => {
                false
            }
            Cmd::FocusLeft => s.focus_column(-1),
            Cmd::FocusRight => s.focus_column(1),
            Cmd::FocusUp => s.focus_row(-1),
            Cmd::FocusDown => s.focus_row(1),
            Cmd::MoveLeft => s.move_column(-1),
            Cmd::MoveRight => s.move_column(1),
            Cmd::CycleWidth => s.cycle_width(),
            Cmd::Stack => s.stack_left(),
            Cmd::Unstack => s.unstack(),
        };
        if changed {
            self.relayout(true);
            self.focus_current();
        }
    }

    /// Float the active window (off the strip, centred, left alone), or dock a floating one back.
    fn toggle_float(&mut self) {
        let id = win::foreground();
        if self.floating.remove(&id) {
            log!("dock   {:>10x} {}", id, win::title(id));
            if self.should_manage(id) {
                win::remember_original(id);
                self.strip.insert_after_focused(id, self.new_window_width());
                self.relayout(true);
                self.focus_current();
            }
        } else if self.strip.contains(id) {
            log!("float  {:>10x} {}", id, win::title(id));
            if self.strip.is_minimized(id) {
                win::restore(id);
            }
            self.strip.remove(id);
            self.placed.remove(&id);
            win::forget_original(id);
            self.floating.insert(id);
            // A comfortable size in the middle of the screen, above the strip.
            let vp = self.viewport;
            let (w, h) = (vp.w * 3 / 5, vp.h * 7 / 10);
            win::place(id, Rect { x: vp.x + (vp.w - w) / 2, y: vp.y + (vp.h - h) / 2, w, h });
            self.relayout(true);
            win::focus(id);
        }
    }

    fn focus_current(&self) {
        if let Some(id) = self.strip.focused_window() {
            if self.strip.is_minimized(id) {
                // Landing on a minimized window brings it back; its restore event re-lays it out.
                log!("unmin  {:>10x} {}", id, win::title(id));
                win::restore(id);
            }
            win::focus(id);
        }
    }

    pub fn on_event(&mut self, event: u32, id: Id) {
        if !self.enabled || id == self.own {
            return;
        }
        match event {
            EVENT_SYSTEM_MINIMIZESTART if self.strip.contains(id) => {
                // Keep its spot on the strip (an empty gap); reaching it again restores it.
                log!("min    {:>10x}", id);
                self.strip.set_minimized(id, true);
                self.relayout(true);
            }
            EVENT_SYSTEM_MINIMIZEEND if self.strip.contains(id) => {
                log!("restore {:>9x}", id);
                self.strip.set_minimized(id, false);
                self.sync_minimized(); // "restore all" may skip events for other windows
                self.strip.focus_window(id);
                self.relayout(true);
            }
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_MINIMIZEEND => {
                if !self.strip.contains(id) && !self.pending.iter().any(|&(p, _)| p == id) {
                    self.pending.push((id, Instant::now()));
                    unsafe {
                        SetTimer(Some(win::hwnd(self.own)), TIMER_PENDING, 40, None);
                    }
                }
            }
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED => {
                self.pending.retain(|&(p, _)| p != id);
                if event == EVENT_OBJECT_DESTROY {
                    self.floating.remove(&id);
                }
                let was_focused = self.strip.focused_window() == Some(id);
                if self.strip.remove(id) {
                    log!("remove {:>10x}", id);
                    self.placed.remove(&id);
                    win::forget_original(id);
                    self.relayout(true);
                    if was_focused {
                        self.focus_current();
                    }
                }
            }
            EVENT_SYSTEM_FOREGROUND => {
                let synced = self.sync_minimized();
                if synced && self.strip.contains(id) {
                    self.strip.focus_window(id);
                    self.relayout(true);
                } else if self.strip.contains(id) {
                    if self.strip.focus_window(id) {
                        self.relayout(true);
                    }
                } else if self.should_manage(id) {
                    self.adopt_new(id);
                    self.relayout(true);
                }
            }
            EVENT_SYSTEM_MOVESIZESTART => {
                if self.strip.contains(id) {
                    self.dragging = Some(id);
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                self.dragging = None;
                if !self.strip.contains(id) {
                    return;
                }
                if win::monitor_of(id) != self.monitor {
                    // Dragged to another screen: let it go.
                    self.strip.remove(id);
                    win::forget_original(id);
                } else if let (Some(now), Some(before)) = (win::frame_rect(id), self.placed.get(&id))
                    && (now.w - before.w).abs() > 2
                {
                    // User resized the window: keep the new width for its column.
                    let frac = self.strip.frac_for_px(now.w, self.viewport.w);
                    self.strip.set_width(id, frac);
                }
                self.strip.focus_window(id);
                self.placed.remove(&id);
                self.relayout(true);
            }
            _ => {}
        }
    }

    /// Re-check which strip windows are minimized. Windows doesn't always send minimize/restore
    /// events (e.g. "Show desktop"), so we never trust the event stream alone. Returns true if
    /// anything changed.
    fn sync_minimized(&mut self) -> bool {
        let ids: Vec<Id> = self.strip.columns.iter().flat_map(|c| c.windows.clone()).collect();
        let mut changed = false;
        for id in ids {
            changed |= self.strip.set_minimized(id, win::is_minimized(id));
        }
        if changed {
            log!("sync   minimized windows now: {}", self.strip.minimized.len());
        }
        changed
    }

    fn adopt_new(&mut self, id: Id) {
        log!("new    {:>10x} {}", id, win::title(id));
        win::remember_original(id);
        self.strip.insert_after_focused(id, self.new_window_width());
    }

    pub fn process_pending(&mut self) {
        let now = Instant::now();
        let (ready, waiting): (Vec<_>, Vec<_>) =
            self.pending.drain(..).partition(|&(_, t)| now - t >= SETTLE);
        self.pending = waiting;
        let mut added = false;
        for (id, _) in ready {
            if !self.strip.contains(id) && self.should_manage(id) {
                self.adopt_new(id);
                added = true;
            }
        }
        if self.pending.is_empty() {
            unsafe {
                let _ = KillTimer(Some(win::hwnd(self.own)), TIMER_PENDING);
            }
        }
        if added {
            self.relayout(true);
            self.focus_current();
        }
    }

    pub fn on_display_change(&mut self) {
        if !self.enabled {
            return;
        }
        self.monitor = win::primary_monitor();
        self.viewport = win::work_area(self.monitor);
        self.relayout(false);
    }

    pub fn swipe(&mut self, ev: Swipe) {
        if !self.enabled || self.strip.columns.is_empty() {
            return;
        }
        if overview::is_open() {
            if ev == Swipe::Down {
                overview::close();
            }
            return; // the overview covers the strip; sideways swipes do nothing
        }
        let vw = self.viewport.w as f32;
        // Natural direction: the strip moves with your fingers (unless reversed in settings).
        let sign = if self.settings.reverse_swipe { 1.0 } else { -1.0 };
        let speed = self.settings.swipe_speed;
        let to_scroll = |d: f32| sign * d * vw * speed;
        match ev {
            Swipe::Up => self.open_overview(),
            Swipe::Begin => {
                if self.sync_minimized() {
                    self.relayout(false);
                }
                self.stop_anim();
                self.swiping = true;
                // Touchpads report >100x/s; apps can't repaint that fast. Move windows once per frame.
                unsafe {
                    SetTimer(Some(win::hwnd(self.own)), TIMER_SWIPE, FRAME_MS, None);
                }
            }
            Swipe::Move(d) if self.swiping => {
                let max = self.strip.max_scroll(self.viewport.w);
                self.strip.scroll = (self.strip.scroll + to_scroll(d)).clamp(0.0, max);
                self.swipe_dirty = true;
            }
            Swipe::End(velocity) if self.swiping => {
                self.end_swipe();
                // A quick flick carries on a little further before snapping.
                let projected = self.strip.scroll + to_scroll(velocity) * FLICK_SECONDS;
                let target = self.strip.nearest_snap(projected, self.viewport.w);
                self.strip.focus_landed(target, self.viewport.w);
                self.scroll_to(target, true);
                self.focus_current();
            }
            _ => {}
        }
    }

    // ---- overview ----

    pub fn toggle_overview(&mut self) {
        if overview::is_open() {
            overview::close();
        } else {
            self.open_overview();
        }
    }

    fn open_overview(&mut self) {
        if !self.enabled {
            return;
        }
        self.sync_minimized();
        let focused = self.strip.focused_window();
        let items: Vec<overview::Item> = self
            .strip
            .columns
            .iter()
            .flat_map(|c| c.windows.iter().copied())
            .map(|id| overview::Item { id, title: win::title(id), minimized: self.strip.is_minimized(id) })
            .collect();
        let selected = items.iter().position(|i| Some(i.id) == focused).unwrap_or(0);
        log!("overview with {} windows", items.len());
        overlay::hide();
        overview::open(items, selected, self.viewport);
    }

    /// The user picked a window in the overview.
    pub fn pick(&mut self, id: Id) {
        log!("pick   {:>10x} {}", id, win::title(id));
        if self.strip.focus_window(id) || self.strip.is_minimized(id) {
            self.relayout(true);
        }
        self.focus_current();
    }

    // ---- mouse wheel ----

    /// Alt + wheel: one column per notch (wheel down = right). Touchpad two-finger
    /// scrolling sends small deltas, so they add up first.
    pub fn wheel(&mut self, delta: i32) {
        if !self.enabled || overview::is_open() {
            return;
        }
        self.wheel_acc += delta;
        while self.wheel_acc.abs() >= 120 {
            let step = self.wheel_acc.signum();
            self.wheel_acc -= step * 120;
            self.command(if step < 0 { Cmd::FocusRight } else { Cmd::FocusLeft });
        }
    }

    pub fn tick_swipe(&mut self) {
        if self.swipe_dirty {
            self.swipe_dirty = false;
            self.apply();
        }
    }

    fn end_swipe(&mut self) {
        self.swiping = false;
        self.swipe_dirty = false;
        unsafe {
            let _ = KillTimer(Some(win::hwnd(self.own)), TIMER_SWIPE);
        }
    }

    fn relayout(&mut self, animate: bool) {
        if self.swiping {
            return; // the swipe owns the scroll position; it re-lays out when fingers lift
        }
        let target = self.strip.target_scroll(self.viewport.w);
        self.scroll_to(target, animate);
    }

    fn scroll_to(&mut self, target: f32, animate: bool) {
        // Re-place everything once per discrete change; animation frames reuse the cache.
        self.placed.clear();
        if animate && (target - self.strip.scroll).abs() > 1.0 {
            self.anim = Some(Anim { from: self.strip.scroll, to: target, start: Instant::now() });
            unsafe {
                SetTimer(Some(win::hwnd(self.own)), TIMER_ANIM, FRAME_MS, None);
            }
            self.apply();
        } else {
            self.stop_anim();
            self.strip.scroll = target;
            self.apply();
        }
    }

    fn stop_anim(&mut self) {
        self.anim = None;
        unsafe {
            let _ = KillTimer(Some(win::hwnd(self.own)), TIMER_ANIM);
        }
    }

    pub fn tick_anim(&mut self) {
        let Some(a) = &self.anim else {
            self.stop_anim();
            return;
        };
        let t = (a.start.elapsed().as_secs_f32() / ANIM_DURATION.as_secs_f32()).min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        self.strip.scroll = a.from + (a.to - a.from) * eased;
        if t >= 1.0 {
            self.stop_anim();
        }
        self.apply();
    }

    fn apply(&mut self) {
        let vs = win::virtual_screen();
        for p in self.strip.layout(self.viewport) {
            if Some(p.id) == self.dragging {
                continue;
            }
            let rect = if p.visible {
                p.rect
            } else if p.rect.x >= self.viewport.right() {
                Rect { x: vs.right() + PARK_MARGIN, ..p.rect }
            } else {
                Rect { x: vs.x - p.rect.w - PARK_MARGIN, ..p.rect }
            };
            if self.placed.get(&p.id) != Some(&rect) {
                win::place(p.id, rect);
                self.placed.insert(p.id, rect);
            }
        }
        // Only pop the indicator up when something visibly changed.
        let snap = self.snapshot();
        if self.settings.show_indicator && self.last_snapshot.as_ref() != Some(&snap) {
            self.show_indicator();
        }
    }

    fn snapshot(&self) -> overlay::Snapshot {
        let vw = self.viewport.w;
        overlay::Snapshot {
            columns: self
                .strip
                .columns
                .iter()
                .zip(self.strip.spans(vw))
                .map(|(c, (x, w))| overlay::Column {
                    x: x as f32,
                    w: w as f32,
                    windows: c.windows.iter().map(|&id| self.strip.is_minimized(id)).collect(),
                })
                .collect(),
            focused: self.strip.focused,
            scroll: self.strip.scroll.round(),
            view_w: vw as f32,
            total: self.strip.total_width(vw) as f32,
        }
    }

    fn show_indicator(&mut self) {
        let snap = self.snapshot();
        self.last_snapshot = Some(snap.clone());
        overlay::show(snap, self.viewport);
    }
}
