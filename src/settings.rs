//! Persistent settings in %APPDATA%\SwipeDesk\settings.txt as simple `key=value` lines.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Every window full screen; swiping flips between them like pages.
    pub full_screen_mode: bool,
    /// Show the strip mini-map at the bottom of the screen while it moves.
    pub show_indicator: bool,
    /// Screen widths scrolled by a swipe across the whole touchpad.
    pub swipe_speed: f32,
    /// false: the strip moves with your fingers. true: the opposite way.
    pub reverse_swipe: bool,
    /// Pixels between windows and around the screen edge.
    pub gap: i32,
    /// Alt + mouse wheel moves along the strip.
    pub alt_wheel: bool,
    /// Past the last window comes the first again (and the other way round).
    pub wrap_around: bool,
    /// The first-run welcome message has been shown.
    pub welcome_shown: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            full_screen_mode: false,
            show_indicator: true,
            swipe_speed: 1.5,
            reverse_swipe: false,
            gap: 8,
            alt_wheel: true,
            wrap_around: true,
            welcome_shown: false,
        }
    }
}

pub fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("SwipeDesk").join("settings.txt"))
}

/// Where versions before the rename (when the app was called Reel) kept settings.
fn legacy_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Reel").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        // Fall back to the pre-rename file once; the next save writes the new location.
        let text = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .or_else(|| legacy_path().and_then(|p| std::fs::read_to_string(p).ok()));
        text.map_or_else(Self::default, |t| Self::parse(&t))
    }

    /// Unknown keys and bad values are ignored, keeping the default for that setting.
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            let flag = |v: &str, old: bool| v.parse().unwrap_or(old);
            match key.trim() {
                "full_screen_mode" => s.full_screen_mode = flag(value, s.full_screen_mode),
                "show_indicator" => s.show_indicator = flag(value, s.show_indicator),
                "reverse_swipe" => s.reverse_swipe = flag(value, s.reverse_swipe),
                "alt_wheel" => s.alt_wheel = flag(value, s.alt_wheel),
                "wrap_around" => s.wrap_around = flag(value, s.wrap_around),
                "welcome_shown" => s.welcome_shown = flag(value, s.welcome_shown),
                "swipe_speed" => {
                    if let Ok(v) = value.parse::<f32>() {
                        s.swipe_speed = v.clamp(0.2, 6.0);
                    }
                }
                "gap" => {
                    if let Ok(v) = value.parse::<i32>() {
                        s.gap = v.clamp(0, 64);
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_text(self) -> String {
        format!(
            "# SwipeDesk settings. Edit, save, then Pause + Resume SwipeDesk (or restart it).\n\
             \n\
             # Every window full screen; swiping flips between them like pages.\n\
             full_screen_mode={}\n\
             # Mini-map at the bottom of the screen while the strip moves.\n\
             show_indicator={}\n\
             # Screen widths scrolled by one swipe across the whole touchpad (0.2 - 6).\n\
             swipe_speed={}\n\
             # true = strip moves opposite to your fingers.\n\
             reverse_swipe={}\n\
             # Pixels between windows (0 - 64).\n\
             gap={}\n\
             # Alt + mouse wheel moves along the strip.\n\
             alt_wheel={}\n\
             # After the last window comes the first again (keys, wheel, and swiping past the end).\n\
             wrap_around={}\n\
             # Set to false to see the welcome message again on next start.\n\
             welcome_shown={}\n",
            self.full_screen_mode,
            self.show_indicator,
            self.swipe_speed,
            self.reverse_swipe,
            self.gap,
            self.alt_wheel,
            self.wrap_around,
            self.welcome_shown
        )
    }

    pub fn save(self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, self.to_text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text() {
        let s = Settings {
            full_screen_mode: true,
            swipe_speed: 2.5,
            gap: 0,
            reverse_swipe: true,
            wrap_around: false,
            welcome_shown: true,
            ..Default::default()
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn old_files_and_bad_values_fall_back_to_defaults() {
        let s = Settings::parse("full_screen_mode=true\nswipe_speed=fast\ngap=999\nnonsense\n");
        assert!(s.full_screen_mode);
        assert_eq!(s.swipe_speed, Settings::default().swipe_speed);
        assert_eq!(s.gap, 64);
        assert!(s.show_indicator);
    }
}

/// "Start with Windows": a value under HKCU\...\Run pointing at this exe.
pub mod autostart {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows::core::{HSTRING, w};

    const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const VALUE: windows::core::PCWSTR = w!("SwipeDesk");
    /// The entry written before the rename; it points at the old reel.exe.
    const LEGACY_VALUE: windows::core::PCWSTR = w!("Reel");

    fn exists(value: windows::core::PCWSTR) -> bool {
        unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, value, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
    }

    pub fn is_enabled() -> bool {
        exists(VALUE)
    }

    /// If "Start with Windows" was on under the old name, move it to this exe and drop the
    /// old entry, so login doesn't start a stale reel.exe (or two copies).
    pub fn migrate_legacy() {
        if exists(LEGACY_VALUE) {
            let moved = set(true);
            if moved {
                unsafe {
                    let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, LEGACY_VALUE);
                }
            }
        }
    }

    pub fn set(enabled: bool) -> bool {
        unsafe {
            if !enabled {
                let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE);
                return r == ERROR_SUCCESS;
            }
            let Ok(exe) = std::env::current_exe() else { return false };
            let command = HSTRING::from(format!("\"{}\"", exe.display()));
            let bytes = (command.len() + 1) * 2; // include the terminating NUL
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE,
                REG_SZ.0,
                Some(command.as_ptr() as *const _),
                bytes as u32,
            ) == ERROR_SUCCESS
        }
    }
}
