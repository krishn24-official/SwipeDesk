# Reel

A scrolling window manager for Windows. All your app windows sit side by side on one
horizontal strip that can run past the edge of the screen. Move along the strip with
shortcuts; the strip scrolls so the focused window is always fully visible.

Free and open source (MIT). Windows 10/11.

## Download

1. Get **Reel-…-windows-x64.zip** from the
   [latest release](https://github.com/krishn24-official/Window-Slider/releases/latest) and unzip it.
2. Double-click **reel.exe**. The Reel icon appears in the tray (under the **^** by the clock).
3. Optional: right-click the tray icon → **Start with Windows**.

Windows may say **"Windows protected your PC"** because Reel isn't code-signed yet: click
**More info → Run anyway**. Quitting (tray menu or Ctrl+Alt+Q) puts every window back where it was.
Reel never connects to the internet; see [PRIVACY.md](PRIVACY.md).

## Build from source

    cargo run               # debug build, console shows logs and shortcuts
    cargo build --release   # target\release\reel.exe, standalone, tray icon only
    cargo test
    node tools/test_extension.js chrome-extension/background.js

Releases: push a tag like `v0.1.0`; `.github/workflows/release.yml` builds, tests and publishes
the zips. `store/` holds the Chrome Web Store listing text and icon.

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl+Alt+Left / Right | Focus column on the left / right |
| Ctrl+Alt+Up / Down | Focus window above / below in a stack |
| Ctrl+Alt+Shift+Left / Right | Move column left / right |
| Ctrl+Alt+R | Cycle width: 1/3, 1/2, 2/3, full |
| Ctrl+Alt+K | Stack window into the column on its left |
| Ctrl+Alt+T | Turn a stack into tabs (one window at a time, full height, tab bar on top) / back |
| Ctrl+Alt+N | Send the window to the next monitor |
| Ctrl+Alt+U | Unstack window into its own column |
| Ctrl+Alt+1 ... 8 | Layouts (below) |
| Ctrl+Alt+O | Overview: every window as a live thumbnail (click, or arrows + Enter; Esc closes) |
| Ctrl+Alt+Space | Float the active window (off the strip, centred) / put it back |
| Ctrl+Alt+F | Full-screen mode on/off |
| Ctrl+Alt+P | Pause / resume (pausing restores windows) |
| Ctrl+Alt+Q | Quit (restores windows) |

**3-finger swipe left/right** on a Precision Touchpad slides the strip with your fingers. Lift to settle on the nearest column; a quick flick goes further. First set Windows' own swipe to off: Settings > Bluetooth & devices > Touchpad > Three-finger gestures > Swipes: **Nothing**.

## Layouts

Arrange the focused window and the ones after it to fill the screen. The rest stay on the strip.
Also in the tray icon menu under **Layouts**.

| Keys | Layout |
|---|---|
| Ctrl+Alt+1 | Full screen |
| Ctrl+Alt+2 | 2 side by side |
| Ctrl+Alt+3 | 3 side by side |
| Ctrl+Alt+4 | Grid of 4 (2 x 2) |
| Ctrl+Alt+5 | Grid of 5 (2 + 1 + 2) |
| Ctrl+Alt+6 | Grid of 6 (3 x 2) |
| Ctrl+Alt+7 | 2 stacked + 1 |
| Ctrl+Alt+8 | 1 + 2 stacked |

**3-finger swipe up** opens the overview, **down** closes it. **Alt + mouse wheel** moves one window left/right.

The strip **wraps around**: after the last window comes the first. With keys and the wheel it's one step; when swiping, push a little past the end and lift. Turn off with `wrap_around=false` in Edit settings.

Clicking a window, Alt+Tab, or the taskbar also scrolls the strip to that window.
Resizing a window with the mouse keeps the new width for its column.

## Tray menu

Right-click the tray icon for: Full-screen mode, Layouts, **Show position indicator** (the mini-map that appears at the bottom while the strip moves: blue = focused, hollow = minimized, white frame = what's on screen), **Start with Windows** (release build only), **Edit settings...** (swipe speed and direction, gap between windows, Alt + wheel; save, then Pause + Resume), Pause, Quit.

Settings are saved in `%APPDATA%\Reel\settings.txt`.

## Chrome tabs side by side (Reel Tabs extension)

Reel moves windows, and Chrome tabs live inside one window, so the companion extension in
`chrome-extension/` pops tabs out into their own windows for Reel to lay out:

| Keys (in Chrome) | Action |
|---|---|
| Alt+Shift+D | Pop the current tab (or every Ctrl+clicked tab) out into its own window |
| Alt+Shift+G | Gather popped-out tabs back into this window |
| (set your own) | Pop every tab in this window out |

Install: open `chrome://extensions`, turn on **Developer mode**, click **Load unpacked**, pick the
`chrome-extension` folder. Change keys at `chrome://extensions/shortcuts`. It needs no access to
your pages or URLs.

## Multiple monitors and full screen

With displays **extended**, every monitor has its own strip. Swipes and Alt + wheel act on the
monitor under the mouse pointer; shortcuts act on the monitor with the active window. Dragging a
window to another monitor moves it to that monitor's strip. Unplugging a monitor moves its windows
to the main screen. **Mirrored** displays count as one screen.

Apps in full screen (movies, games, slideshows: anything covering the whole monitor including the
taskbar) are left alone, and the position indicator never pops up over them.

## Current limits (v0.1)

- Skips dialogs, non-resizable windows, always-on-top windows, and apps running as administrator
  (unless Reel itself runs as administrator).
- Swipe needs a Windows Precision Touchpad (most laptops since 2016).
- No tab bar for stacks yet, no settings file yet.








