//! Three-finger horizontal swipes from Windows Precision Touchpads, read via Raw Input.
//!
//! Touchpads report fingers as HID "digitizer" data. Each report carries one or more finger
//! collections (tip switch, contact id, x, y) and, in the first report of a frame, a contact
//! count. We assemble full frames, then watch the average x of exactly three fingers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Instant;

use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, HidP_GetCaps, HidP_GetUsageValue,
    HidP_GetUsages, HidP_GetValueCaps, HidP_Input, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDI_PREPARSEDDATA, RIM_TYPEHID,
    RegisterRawInputDevices,
};

const PAGE_GENERIC: u16 = 0x01;
const PAGE_DIGITIZER: u16 = 0x0D;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;
const USAGE_TOUCHPAD: u16 = 0x05;
const USAGE_TIP_SWITCH: u16 = 0x42;
const USAGE_CONTACT_COUNT: u16 = 0x54;

/// Fingers must travel this far (fraction of pad width) before we decide it's a swipe.
const START_THRESHOLD: f32 = 0.025;
/// Vertical swipes need a more deliberate move (fraction of pad height).
const VERTICAL_THRESHOLD: f32 = 0.08;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Swipe {
    Begin,
    /// Horizontal movement since the last event, as a fraction of the touchpad width.
    Move(f32),
    /// Fingers lifted. Velocity in touchpad widths per second.
    End(f32),
    /// Three fingers moved up (open overview) or down (close it). Sent once per gesture.
    Up,
    Down,
}

pub fn register(hwnd: HWND) -> bool {
    let dev = RAWINPUTDEVICE {
        usUsagePage: PAGE_DIGITIZER,
        usUsage: USAGE_TOUCHPAD,
        dwFlags: RIDEV_INPUTSINK, // receive input even when SwipeDesk isn't focused (it never is)
        hwndTarget: hwnd,
    };
    unsafe { RegisterRawInputDevices(&[dev], size_of::<RAWINPUTDEVICE>() as u32) }.is_ok()
}

struct Range {
    min: i32,
    max: i32,
}

impl Range {
    fn norm(&self, v: u32) -> f32 {
        let span = (self.max - self.min).max(1) as f32;
        (v as i32 - self.min) as f32 / span
    }
}

struct Finger {
    link: u16,
    x: Range,
    y: Range,
}

struct Device {
    preparsed: Vec<u8>,
    has_contact_count: bool,
    fingers: Vec<Finger>,
}

impl Device {
    fn load(handle: HANDLE) -> Option<Self> {
        let mut size = 0u32;
        unsafe {
            GetRawInputDeviceInfoW(Some(handle), RIDI_PREPARSEDDATA, None, &mut size);
        }
        if size == 0 {
            return None;
        }
        let mut preparsed = vec![0u8; size as usize];
        let got = unsafe {
            GetRawInputDeviceInfoW(
                Some(handle),
                RIDI_PREPARSEDDATA,
                Some(preparsed.as_mut_ptr() as *mut c_void),
                &mut size,
            )
        };
        if got == u32::MAX {
            return None;
        }
        let pp = PHIDP_PREPARSED_DATA(preparsed.as_ptr() as isize);

        let mut caps = HIDP_CAPS::default();
        if unsafe { HidP_GetCaps(pp, &mut caps) } != HIDP_STATUS_SUCCESS {
            return None;
        }
        let mut n = caps.NumberInputValueCaps;
        let mut vcaps = vec![HIDP_VALUE_CAPS::default(); n as usize];
        if unsafe { HidP_GetValueCaps(HidP_Input, vcaps.as_mut_ptr(), &mut n, pp) } != HIDP_STATUS_SUCCESS {
            return None;
        }
        vcaps.truncate(n as usize);

        let usage = |c: &HIDP_VALUE_CAPS| unsafe {
            if c.IsRange { c.Anonymous.Range.UsageMin } else { c.Anonymous.NotRange.Usage }
        };
        let has_contact_count = vcaps
            .iter()
            .any(|c| c.UsagePage == PAGE_DIGITIZER && usage(c) == USAGE_CONTACT_COUNT);

        let mut fingers: Vec<Finger> = Vec::new();
        for c in vcaps.iter().filter(|c| c.UsagePage == PAGE_GENERIC && usage(c) == USAGE_X) {
            let y = vcaps.iter().find(|v| {
                v.UsagePage == PAGE_GENERIC && usage(v) == USAGE_Y && v.LinkCollection == c.LinkCollection
            });
            if let Some(y) = y {
                fingers.push(Finger {
                    link: c.LinkCollection,
                    x: Range { min: c.LogicalMin, max: c.LogicalMax },
                    y: Range { min: y.LogicalMin, max: y.LogicalMax },
                });
            }
        }
        fingers.sort_by_key(|f| f.link);
        if fingers.is_empty() {
            return None;
        }
        Some(Self { preparsed, has_contact_count, fingers })
    }

    fn pp(&self) -> PHIDP_PREPARSED_DATA {
        PHIDP_PREPARSED_DATA(self.preparsed.as_ptr() as isize)
    }

    fn value(&self, report: &[u8], page: u16, link: u16, usage: u16) -> Option<u32> {
        let mut v = 0u32;
        let st = unsafe { HidP_GetUsageValue(HidP_Input, page, Some(link), usage, &mut v, self.pp(), report) };
        (st == HIDP_STATUS_SUCCESS).then_some(v)
    }

    fn tip_down(&self, report: &mut [u8], link: u16) -> bool {
        let mut usages = [0u16; 16];
        let mut len = usages.len() as u32;
        let st = unsafe {
            HidP_GetUsages(HidP_Input, PAGE_DIGITIZER, Some(link), usages.as_mut_ptr(), &mut len, self.pp(), report)
        };
        st == HIDP_STATUS_SUCCESS && usages[..len as usize].contains(&USAGE_TIP_SWITCH)
    }

    /// The contact count usually lives in the top-level collection; try that, then any collection.
    fn contact_count(&self, report: &[u8]) -> Option<u32> {
        if !self.has_contact_count {
            return None;
        }
        self.value(report, PAGE_DIGITIZER, 0, USAGE_CONTACT_COUNT)
            .or_else(|| {
                let mut v = 0u32;
                let st = unsafe {
                    HidP_GetUsageValue(HidP_Input, PAGE_DIGITIZER, None, USAGE_CONTACT_COUNT, &mut v, self.pp(), report)
                };
                (st == HIDP_STATUS_SUCCESS).then_some(v)
            })
    }
}

/// Turns a stream of finger frames into swipe events. Independent of Win32, so it's testable.
#[derive(Default)]
pub struct Tracker {
    tracking: bool,
    decided: bool,
    horizontal: bool,
    start: (f32, f32),
    last_x: f32,
    last_t: Option<Instant>,
    velocity: f32,
}

impl Tracker {
    /// `down` holds normalised (x, y) of every finger currently touching the pad.
    pub fn frame(&mut self, down: &[(f32, f32)], now: Instant) -> Option<Swipe> {
        if down.len() != 3 {
            let was_swiping = self.tracking && self.decided && self.horizontal;
            let velocity = self.velocity;
            *self = Self::default();
            return was_swiping.then_some(Swipe::End(velocity));
        }
        let x = down.iter().map(|p| p.0).sum::<f32>() / 3.0;
        let y = down.iter().map(|p| p.1).sum::<f32>() / 3.0;
        if !self.tracking {
            *self = Self { tracking: true, start: (x, y), last_x: x, last_t: Some(now), ..Self::default() };
            return None;
        }
        if !self.decided {
            let (dx, dy) = (x - self.start.0, y - self.start.1);
            if dx.abs() > START_THRESHOLD && dx.abs() > dy.abs() {
                self.decided = true;
                self.horizontal = true;
                self.last_x = x;
                self.last_t = Some(now);
                return Some(Swipe::Begin);
            }
            if dy.abs() > VERTICAL_THRESHOLD && dy.abs() > dx.abs() {
                self.decided = true;
                self.horizontal = false;
                return Some(if dy < 0.0 { Swipe::Up } else { Swipe::Down });
            }
            return None;
        }
        if !self.horizontal {
            return None;
        }
        let d = x - self.last_x;
        if let Some(t) = self.last_t {
            let dt = (now - t).as_secs_f32();
            if dt > 0.0 {
                self.velocity = 0.6 * self.velocity + 0.4 * (d / dt);
            }
        }
        self.last_x = x;
        self.last_t = Some(now);
        (d != 0.0).then_some(Swipe::Move(d))
    }
}

/// Collects partial reports into frames and feeds the tracker.
#[derive(Default)]
pub struct Touchpad {
    devices: HashMap<isize, Option<Device>>,
    /// Contacts in the frame being assembled, and how many finger slots we've read so far.
    expected: u32,
    consumed: u32,
    frame: Vec<(f32, f32)>,
    tracker: Tracker,
    last_count: usize,
}

impl Touchpad {
    pub fn handle(&mut self, lparam: isize) -> Option<Swipe> {
        let mut buf = read_raw(lparam)?;
        let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
        if raw.header.dwType != RIM_TYPEHID.0 {
            return None;
        }
        let handle = raw.header.hDevice;
        let (size, count) = unsafe { (raw.data.hid.dwSizeHid as usize, raw.data.hid.dwCount as usize) };
        let data_offset = size_of::<RAWINPUTHEADER>() + 2 * size_of::<u32>();

        let device = self
            .devices
            .entry(handle.0 as isize)
            .or_insert_with(|| {
                let d = Device::load(handle);
                if cfg!(debug_assertions) {
                    match &d {
                        Some(d) => eprintln!(
                            "touch  device {:x}: {} finger slots/report, contact count: {}",
                            handle.0 as isize, d.fingers.len(), d.has_contact_count
                        ),
                        None => eprintln!("touch  device {:x}: not a usable touchpad", handle.0 as isize),
                    }
                }
                d
            })
            .as_ref()?;

        let mut result = None;
        for i in 0..count {
            let start = data_offset + i * size;
            let Some(report) = buf.get_mut(start..start + size) else { break };

            // A frame may span several reports: the first carries the total contact
            // count, continuation reports carry 0. Without a count, each report is a frame.
            let starts = match device.contact_count(report) {
                Some(0) => None,
                Some(n) => Some(n),
                None => Some(device.fingers.len() as u32),
            };
            if let Some(n) = starts {
                self.expected = n;
                self.consumed = 0;
                self.frame.clear();
            }

            for f in &device.fingers {
                if self.consumed >= self.expected {
                    break; // remaining collections in this report are padding
                }
                self.consumed += 1;
                if !device.tip_down(report, f.link) {
                    continue;
                }
                if let (Some(x), Some(y)) = (
                    device.value(report, PAGE_GENERIC, f.link, USAGE_X),
                    device.value(report, PAGE_GENERIC, f.link, USAGE_Y),
                ) {
                    self.frame.push((f.x.norm(x), f.y.norm(y)));
                }
            }

            if self.expected > 0 && self.consumed >= self.expected {
                let down = std::mem::take(&mut self.frame);
                self.expected = 0;
                if cfg!(debug_assertions) && down.len() != self.last_count {
                    self.last_count = down.len();
                    eprintln!("touch  fingers: {}", down.len());
                }
                if let Some(ev) = self.tracker.frame(&down, Instant::now()) {
                    // A Begin/End must never be swallowed by a later Move in the same batch.
                    if !matches!(result, Some(Swipe::Begin | Swipe::End(_))) {
                        result = Some(ev);
                    }
                }
            }
        }
        result
    }
}

fn read_raw(lparam: isize) -> Option<Vec<u8>> {
    let h = HRAWINPUT(lparam as *mut c_void);
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let mut size = 0u32;
    unsafe {
        GetRawInputData(h, RID_INPUT, None, &mut size, header);
    }
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { GetRawInputData(h, RID_INPUT, Some(buf.as_mut_ptr() as *mut c_void), &mut size, header) };
    (got != u32::MAX && got as usize >= size_of::<RAWINPUTHEADER>()).then_some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn three(x: f32, y: f32) -> Vec<(f32, f32)> {
        vec![(x - 0.05, y), (x, y), (x + 0.05, y)]
    }

    #[test]
    fn horizontal_three_finger_swipe() {
        let mut t = Tracker::default();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        assert_eq!(t.frame(&three(0.5, 0.5), ms(0)), None);
        assert_eq!(t.frame(&three(0.51, 0.5), ms(8)), None); // under threshold
        assert_eq!(t.frame(&three(0.45, 0.5), ms(16)), Some(Swipe::Begin));
        assert!(matches!(t.frame(&three(0.40, 0.5), ms(24)), Some(Swipe::Move(d)) if d < 0.0));
        assert!(matches!(t.frame(&[], ms(32)), Some(Swipe::End(v)) if v < 0.0));
    }

    #[test]
    fn vertical_swipe_fires_once() {
        let mut t = Tracker::default();
        let now = Instant::now();
        t.frame(&three(0.5, 0.5), now);
        assert_eq!(t.frame(&three(0.5, 0.46), now), None); // small wobble: undecided
        assert_eq!(t.frame(&three(0.5, 0.38), now), Some(Swipe::Up));
        assert_eq!(t.frame(&three(0.5, 0.2), now), None); // only once
        assert_eq!(t.frame(&three(0.7, 0.2), now), None); // no sideways scroll after
        assert_eq!(t.frame(&[], now), None);
        t.frame(&three(0.5, 0.3), now);
        assert_eq!(t.frame(&three(0.5, 0.45), now), Some(Swipe::Down));
    }

    #[test]
    fn two_or_four_fingers_are_ignored() {
        let mut t = Tracker::default();
        let now = Instant::now();
        let two = vec![(0.5, 0.5), (0.6, 0.5)];
        assert_eq!(t.frame(&two, now), None);
        assert_eq!(t.frame(&[(0.3, 0.5), (0.4, 0.5)], now), None);
    }
}
