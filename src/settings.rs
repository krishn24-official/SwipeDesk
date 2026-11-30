//! Persistent settings in %APPDATA%\Reel\settings.txt as simple `key=value` lines.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// Every window full screen; swiping flips between them like pages.
    pub full_screen_mode: bool,
    /// Show the strip mini-map at the bottom of the screen while it moves.
    pub show_indicator: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { full_screen_mode: false, show_indicator: true }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Reel").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else { return s };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let on = value.trim() == "true";
            match key.trim() {
                "full_screen_mode" => s.full_screen_mode = on,
                "show_indicator" => s.show_indicator = on,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            p,
            format!(
                "full_screen_mode={}\nshow_indicator={}\n",
                self.full_screen_mode, self.show_indicator
            ),
        );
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
    const VALUE: windows::core::PCWSTR = w!("Reel");

    pub fn is_enabled() -> bool {
        unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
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
