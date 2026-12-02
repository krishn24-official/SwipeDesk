//! SwipeDesk's state machine: reacts to window events and shortcuts, keeps the strip laid out.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, KillTimer,
    SetTimer,
};

use crate::gesture::Swipe;
use crate::overlay;
use crate::overview;
use crate::settings::Settings;
use crate::strip::{Id, PRESETS, Rect, Strip, snap_width};
use crate::tabbar;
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
/// Pushing this far (fraction of the screen width) past the end of the strip, then
/// lifting, wraps around to the other end.
const WRAP_OVERSCROLL: f32 = 0.25;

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
    /// Turn the focused stack into tabs (one window at a time, full height) or back.
    ToggleTabs,
    /// Send the focused window to the next monitor's strip.
    SendToNextMonitor,
}

struct Anim {
    from: f32,
    to: f32,
    start: Instant,
}

/// A monitor and its strip. The active one lives in `App`'s own fields; the rest wait in
/// `App::others` (each screen keeps its scroll, focus and windows while inactive).
struct Screen {
    monitor: isize,
    device: String,
    viewport: Rect,
    strip: Strip,
}

pub struct App {
    own: isize,
    pub enabled: bool,
    // ---- the active screen ----
    strip: Strip,
    monitor: isize,
    device: String,
    viewport: Rect,
    // ---- every other screen ----
    others: Vec<Screen>,
    /// Full rectangles of all monitors, to keep windows from spilling onto a neighbour.
    monitor_rects: Vec<Rect>,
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
    last_maximize: Option<(Id, Instant)>,
    /// During a swipe: how far past the ends of the strip the fingers have pushed.
    overscroll: f32,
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
            device: String::new(),
            viewport: Rect::default(),
            others: Vec::new(),
            monitor_rects: Vec::new(),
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
            last_maximize: None,
            overscroll: 0.0,
        }
    }

    fn new_window_width(&self) -> f32 {
        if self.settings.full_screen_mode { 1.0 } else { NEW_WINDOW_WIDTH }
    }

    fn should_manage(&self, id: Id) -> bool {
        !self.floating.contains(&id) && win::is_manageable(id) && win::monitor_of(id) == self.monitor
    }

    fn new_strip(&self, monitor: isize) -> Strip {
        Strip { tab_bar_h: (30.0 * win::scale_of(monitor)) as i32, ..Strip::new(self.settings.gap) }
    }

    fn new_screen(&self, m: &win::Monitor) -> Screen {
        Screen { monitor: m.handle, device: m.device.clone(), viewport: m.work, strip: self.new_strip(m.handle) }
    }

    /// Adopt every existing window, each onto the strip of the monitor it's on,
    /// ordered by where it sits now.
    pub fn start(&mut self) {
        self.enabled = true;
        // Re-read settings so Pause + Resume picks up edits to the settings file.
        self.settings = Settings::load();
        let monitors = win::monitors();
        self.monitor_rects = monitors.iter().map(|m| m.full).collect();
        let mut screens: Vec<Screen> = monitors.iter().map(|m| self.new_screen(m)).collect();
        if screens.is_empty() {
            return;
        }

        let candidates: Vec<Id> = win::top_level_windows()
            .into_iter()
            .filter(|&id| !self.floating.contains(&id) && win::is_app_window(id))
            .collect();
        let fg = win::foreground();
        for screen in &mut screens {
            let mine = candidates.iter().copied().filter(|&id| win::monitor_of(id) == screen.monitor);
            let (minimized, open): (Vec<Id>, Vec<Id>) = mine.partition(|&id| win::is_minimized(id));
            let vw = screen.viewport.w.max(1) as f32;
            let mut found: Vec<(Id, i32, f32)> = open
                .into_iter()
                .filter_map(|id| {
                    let f = win::frame_rect(id)?;
                    Some((id, f.x, f.w as f32 / vw))
                })
                .collect();
            found.sort_by_key(|&(_, x, _)| x);
            // Already-minimized windows join at the end, so swiping can still reach them.
            found.extend(minimized.into_iter().map(|id| (id, i32::MAX, NEW_WINDOW_WIDTH)));
            for (id, _, frac) in found {
                win::remember_original(id);
                let width = if self.settings.full_screen_mode { 1.0 } else { snap_width(frac) };
                screen.strip.push(id, width);
                if win::is_minimized(id) {
                    screen.strip.set_minimized(id, true);
                }
                log!("adopt  {:>10x} {} [{}]", id, win::title(id), screen.device);
            }
            screen.strip.focus_window(fg);
        }
        // Start on the screen with the active window, else the primary one.
        let primary = monitors.iter().position(|m| m.primary).unwrap_or(0);
        let active = screens.iter().position(|s| s.strip.contains(fg)).unwrap_or(primary);
        let screen = screens.remove(active);
        self.load_screen(screen);
        self.others = screens;
        self.relayout_all();
    }

    // ---- screens ----

    fn take_screen(&mut self) -> Screen {
        Screen {
            monitor: self.monitor,
            device: std::mem::take(&mut self.device),
            viewport: self.viewport,
            strip: std::mem::take(&mut self.strip),
        }
    }

    fn load_screen(&mut self, s: Screen) {
        self.monitor = s.monitor;
        self.device = s.device;
        self.viewport = s.viewport;
        self.strip = s.strip;
        self.last_snapshot = None;
    }

    /// Finish any motion on the active screen before switching away from it.
    fn settle(&mut self) {
        if self.swiping {
            self.end_swipe();
        }
        if let Some(a) = self.anim.take() {
            self.strip.scroll = a.to;
            self.apply();
        }
        self.stop_anim();
    }

    /// Make `monitor`'s screen the active one. False if SwipeDesk doesn't know that monitor.
    fn activate_monitor(&mut self, monitor: isize) -> bool {
        if monitor == self.monitor {
            return true;
        }
        let Some(i) = self.others.iter().position(|s| s.monitor == monitor) else { return false };
        self.settle();
        let next = self.others.swap_remove(i);
        let current = self.take_screen();
        self.others.push(current);
        self.load_screen(next);
        log!("screen {}", self.device);
        true
    }

    /// Make the screen whose strip holds `id` active. False if no strip has it.
    fn activate_window(&mut self, id: Id) -> bool {
        if self.strip.contains(id) {
            return true;
        }
        match self.others.iter().find(|s| s.strip.contains(id)).map(|s| s.monitor) {
            Some(m) => self.activate_monitor(m),
            None => false,
        }
    }

    fn relayout_all(&mut self) {
        let home = self.monitor;
        let monitors: Vec<isize> = self.others.iter().map(|s| s.monitor).collect();
        for m in monitors {
            self.activate_monitor(m);
            self.relayout(false);
        }
        self.activate_monitor(home);
        self.relayout(false);
    }

    fn send_to_next_monitor(&mut self) {
        let Some(id) = self.strip.focused_window() else { return };
        if self.others.is_empty() {
            return;
        }
        // Next screen to the right (wrapping), by position on the desktop.
        let mut order: Vec<(i32, i32, isize)> =
            self.others.iter().map(|s| (s.viewport.x, s.viewport.y, s.monitor)).collect();
        order.push((self.viewport.x, self.viewport.y, self.monitor));
        order.sort();
        let here = order.iter().position(|o| o.2 == self.monitor).unwrap_or(0);
        let next = order[(here + 1) % order.len()].2;
        let minimized = self.strip.is_minimized(id);
        self.strip.remove(id);
        self.placed.remove(&id);
        self.relayout(true);
        self.activate_monitor(next);
        self.strip.insert_after_focused(id, self.new_window_width());
        if minimized {
            self.strip.set_minimized(id, true);
        }
        log!("send   {:>10x} -> {}", id, self.device);
        self.relayout(true);
        self.focus_current();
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
        self.others.clear();
        self.last_snapshot = None;
        overlay::hide();
        overview::close();
        tabbar::hide_all();
        win::restore_all_originals();
    }

    pub fn toggle(&mut self) {
        if self.enabled { self.stop() } else { self.start() }
    }

    pub fn command(&mut self, cmd: Cmd) {
        if !self.enabled {
            log!("key    {cmd:?} ignored: SwipeDesk is paused (Ctrl+Alt+P to resume)");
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
        if let Cmd::SendToNextMonitor = cmd {
            self.send_to_next_monitor();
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
        let wrap = self.settings.wrap_around;
        let s = &mut self.strip;
        let changed = match cmd {
            Cmd::FocusLeft if wrap => s.focus_column_wrapping(-1),
            Cmd::FocusRight if wrap => s.focus_column_wrapping(1),
            Cmd::Layout(_)
            | Cmd::ToggleFullScreenMode
            | Cmd::ToggleFloat
            | Cmd::ToggleIndicator
            | Cmd::SendToNextMonitor => false,
            Cmd::ToggleTabs => s.toggle_tabs(),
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
        // Work on the screen the window is on (it may not be the active one).
        if !self.activate_window(id) {
            self.activate_monitor(win::monitor_of(id));
        }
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
            // Fires for every window move, so bail out cheaply unless a strip window just
            // got maximized (maximize button or double-click on the title bar).
            EVENT_OBJECT_LOCATIONCHANGE => {
                if !win::is_maximized(id) || win::is_fullscreen(id) || !self.activate_window(id) {
                    return;
                }
                // One maximize sends several of these; act once.
                if self.last_maximize.is_some_and(|(w, t)| w == id && t.elapsed() < Duration::from_millis(500)) {
                    return;
                }
                self.last_maximize = Some((id, Instant::now()));
                let changed = self.strip.toggle_full_width(id);
                log!("max    {:>10x} -> full width: {changed}", id);
                self.strip.focus_window(id);
                // Re-laying out un-maximizes it into its (now wider) column spot.
                self.placed.remove(&id);
                self.relayout(true);
            }
            EVENT_SYSTEM_MINIMIZESTART if self.activate_window(id) => {
                // Keep its spot on the strip (an empty gap); reaching it again restores it.
                log!("min    {:>10x}", id);
                self.strip.set_minimized(id, true);
                self.relayout(true);
            }
            EVENT_SYSTEM_MINIMIZEEND if self.activate_window(id) => {
                log!("restore {:>9x}", id);
                self.strip.set_minimized(id, false);
                self.sync_minimized(); // "restore all" may skip events for other windows
                self.strip.focus_window(id);
                self.relayout(true);
            }
            // Switching virtual desktops cloaks/uncloaks windows. Keep their place on the strip
            // (taking no space) instead of treating them as closed, so switching back restores
            // order, stacks, tabs and widths.
            EVENT_OBJECT_CLOAKED if self.activate_window(id) => {
                if self.strip.set_hidden(id, true) {
                    log!("cloak  {:>10x}", id);
                    self.relayout(false);
                }
            }
            EVENT_OBJECT_UNCLOAKED if self.activate_window(id) => {
                if self.strip.set_hidden(id, false) {
                    log!("uncloak {:>9x}", id);
                    self.placed.remove(&id);
                    self.relayout(false);
                }
            }
            EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_MINIMIZEEND => {
                let known = self.strip.contains(id) || self.others.iter().any(|s| s.strip.contains(id));
                if !known && !self.pending.iter().any(|&(p, _)| p == id) {
                    self.pending.push((id, Instant::now()));
                    unsafe {
                        SetTimer(Some(win::hwnd(self.own)), TIMER_PENDING, 40, None);
                    }
                }
            }
            EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => {
                self.pending.retain(|&(p, _)| p != id);
                if event == EVENT_OBJECT_DESTROY {
                    self.floating.remove(&id);
                }
                if !self.activate_window(id) {
                    return;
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
                // Follow focus to its screen. A parked window sits off every monitor, so
                // find it by strip first and only fall back to where the window is.
                if !self.activate_window(id) {
                    self.activate_monitor(win::monitor_of(id));
                }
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
                if self.activate_window(id) {
                    self.dragging = Some(id);
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                self.dragging = None;
                if !self.activate_window(id) {
                    return;
                }
                let landed = win::monitor_of(id);
                if landed != self.monitor {
                    // Dragged to another screen: it joins that screen's strip.
                    self.strip.remove(id);
                    self.placed.remove(&id);
                    self.relayout(true);
                    if self.activate_monitor(landed) {
                        self.strip.insert_after_focused(id, self.new_window_width());
                        self.relayout(true);
                    } else {
                        win::forget_original(id);
                    }
                    return;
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
        for (id, _) in ready {
            let known = self.strip.contains(id) || self.others.iter().any(|s| s.strip.contains(id));
            // New windows join the strip of the screen they opened on.
            if !known && self.activate_monitor(win::monitor_of(id)) && self.should_manage(id) {
                self.adopt_new(id);
                self.relayout(true);
                self.focus_current();
            }
        }
        if self.pending.is_empty() {
            unsafe {
                let _ = KillTimer(Some(win::hwnd(self.own)), TIMER_PENDING);
            }
        }
    }

    /// Monitors were added, removed, mirrored or changed resolution.
    pub fn on_display_change(&mut self) {
        if !self.enabled {
            return;
        }
        let monitors = win::monitors();
        if monitors.is_empty() {
            return;
        }
        self.settle();
        let active_device = self.device.clone();
        let mut screens = std::mem::take(&mut self.others);
        screens.push(self.take_screen());

        // Keep screens whose monitor is still there (matched by name; handles can change).
        let mut kept: Vec<Screen> = Vec::new();
        let mut orphans: Vec<(Id, bool)> = Vec::new();
        for mut s in screens {
            match monitors.iter().find(|m| m.device == s.device) {
                Some(m) => {
                    s.monitor = m.handle;
                    s.viewport = m.work;
                    s.strip.tab_bar_h = (30.0 * win::scale_of(m.handle)) as i32;
                    kept.push(s);
                }
                None => {
                    // Monitor unplugged (or now mirrored): its windows move to the main screen.
                    let ids: Vec<Id> = s.strip.columns.iter().flat_map(|c| c.windows.clone()).collect();
                    orphans.extend(ids.into_iter().map(|id| (id, s.strip.is_minimized(id))));
                }
            }
        }
        for m in &monitors {
            if !kept.iter().any(|s| s.device == m.device) {
                kept.push(self.new_screen(m));
            }
        }
        let primary = monitors.iter().find(|m| m.primary).map_or(&monitors[0].device, |m| &m.device);
        let home = kept.iter().position(|s| &s.device == primary).unwrap_or(0);
        let width = self.new_window_width();
        for (id, minimized) in orphans {
            kept[home].strip.push(id, width);
            if minimized {
                kept[home].strip.set_minimized(id, true);
            }
        }
        log!("displays changed: {} screen(s)", kept.len());

        let active = kept.iter().position(|s| s.device == active_device).unwrap_or(home);
        let screen = kept.remove(active);
        self.load_screen(screen);
        self.others = kept;
        self.monitor_rects = monitors.iter().map(|m| m.full).collect();
        self.placed.clear();
        self.relayout_all();
    }

    pub fn swipe(&mut self, ev: Swipe) {
        if !self.enabled {
            return;
        }
        // A swipe works on the screen the mouse pointer is on.
        if matches!(ev, Swipe::Begin | Swipe::Up) && !overview::is_open() {
            self.activate_monitor(win::cursor_monitor());
        }
        if self.strip.columns.is_empty() {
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
                self.overscroll = 0.0;
                // Touchpads report >100x/s; apps can't repaint that fast. Move windows once per frame.
                unsafe {
                    SetTimer(Some(win::hwnd(self.own)), TIMER_SWIPE, FRAME_MS, None);
                }
            }
            Swipe::Move(d) if self.swiping => {
                let max = self.strip.max_scroll(self.viewport.w);
                let mut delta = to_scroll(d);
                // Moving back from past the end first undoes the overshoot.
                if self.overscroll != 0.0 && delta.signum() != self.overscroll.signum() {
                    let undo = delta.abs().min(self.overscroll.abs()) * delta.signum();
                    self.overscroll += undo;
                    delta -= undo;
                }
                let wanted = self.strip.scroll + delta;
                let clamped = wanted.clamp(0.0, max);
                // How far the fingers push past either end (used to wrap around on release).
                self.overscroll += wanted - clamped;
                self.strip.scroll = clamped;
                self.swipe_dirty = true;
            }
            Swipe::End(_) if self.swiping && self.wrap_after_swipe() => {
                self.end_swipe();
                let target = self.strip.column_left(self.strip.focused, self.viewport.w);
                log!("wrap   to column {}", self.strip.focused + 1);
                self.scroll_to(target, true);
                self.focus_current();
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
            .filter(|id| !self.strip.hidden.contains(id)) // not windows on other desktops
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
        if !self.activate_window(id) {
            return;
        }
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
        self.activate_monitor(win::cursor_monitor());
        self.wheel_acc += delta;
        while self.wheel_acc.abs() >= 120 {
            let step = self.wheel_acc.signum();
            self.wheel_acc -= step * 120;
            self.command(if step < 0 { Cmd::FocusRight } else { Cmd::FocusLeft });
        }
    }

    /// Swiped well past the last (or first) column: move focus around to the other end.
    fn wrap_after_swipe(&mut self) -> bool {
        let threshold = self.viewport.w as f32 * WRAP_OVERSCROLL;
        let n = self.strip.columns.len();
        if !self.settings.wrap_around || n < 2 || self.overscroll.abs() < threshold {
            return false;
        }
        self.strip.focused = if self.overscroll > 0.0 { 0 } else { n - 1 };
        true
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
            // A movie, game or slideshow in full screen: leave it exactly as it is.
            if win::is_fullscreen(p.id) {
                self.placed.remove(&p.id);
                continue;
            }
            let rect = if p.visible && !self.spills_onto_other_monitor(p.rect) {
                p.rect
            } else if p.rect.x >= self.viewport.right() || (p.visible && p.rect.right() > self.viewport.right()) {
                Rect { x: vs.right() + PARK_MARGIN, ..p.rect }
            } else {
                Rect { x: vs.x - p.rect.w - PARK_MARGIN, ..p.rect }
            };
            if self.placed.get(&p.id) != Some(&rect) {
                win::place(p.id, rect);
                self.placed.insert(p.id, rect);
            }
        }
        self.sync_tab_bars();
        // Only pop the indicator up when something visibly changed.
        let snap = self.snapshot();
        if self.settings.show_indicator
            && self.last_snapshot.as_ref() != Some(&snap)
            && !win::is_fullscreen(win::foreground()) // never pop up over a movie
        {
            self.show_indicator();
        }
    }

    /// A column half off its screen would show its overflow on a neighbouring monitor;
    /// such columns are parked instead. (With one screen this is never true.)
    fn spills_onto_other_monitor(&self, r: Rect) -> bool {
        let vp = self.viewport;
        if r.x >= vp.x && r.right() <= vp.right() {
            return false;
        }
        self.monitor_rects.iter().any(|m| {
            let inside_own = m.x <= vp.x && m.right() >= vp.right() && m.y <= vp.y && m.y + m.h >= vp.y + vp.h;
            !inside_own && r.x < m.right() && r.right() > m.x && r.y < m.y + m.h && r.y + r.h > m.y
        })
    }

    /// Tab bars for every screen's tabbed columns (inactive screens keep theirs too).
    fn sync_tab_bars(&self) {
        let to_bars = |strip: &Strip, vp: Rect| -> Vec<tabbar::Bar> {
            strip
                .tab_bars(vp)
                .into_iter()
                .filter(|b| b.visible)
                .map(|b| tabbar::Bar {
                    rect: b.rect,
                    tabs: b.windows.iter().map(|&id| (id, win::title(id), strip.is_minimized(id))).collect(),
                    active: b.active,
                })
                .collect()
        };
        let mut bars = to_bars(&self.strip, self.viewport);
        for s in &self.others {
            bars.extend(to_bars(&s.strip, s.viewport));
        }
        tabbar::sync(&bars);
    }

    fn snapshot(&self) -> overlay::Snapshot {
        let vw = self.viewport.w;
        // Columns on another virtual desktop take no space and aren't counted ("2 / 4").
        let visible: Vec<usize> = (0..self.strip.columns.len()).filter(|&i| !self.strip.is_collapsed(i)).collect();
        let focused = visible.iter().position(|&i| i == self.strip.focused).unwrap_or(0);
        let spans = self.strip.spans(vw);
        overlay::Snapshot {
            columns: visible
                .iter()
                .map(|&i| (&self.strip.columns[i], spans[i]))
                .map(|(c, (x, w))| overlay::Column {
                    x: x as f32,
                    w: w as f32,
                    // A tab group shows one window at a time, so it's one block, not a stack.
                    windows: if c.shows_tabs() {
                        vec![false]
                    } else {
                        c.windows.iter().map(|&id| self.strip.is_minimized(id)).collect()
                    },
                })
                .collect(),
            focused,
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
