# SwipeDesk

**Swipe through your windows.** A scrolling window manager for Windows 10 and 11: every app
window sits side by side on one long horizontal strip that runs past the edge of the screen.
Glide along it with three fingers on the touchpad, the keyboard, or Alt + mouse wheel.

Free and open source (MIT). Never connects to the internet ([PRIVACY.md](PRIVACY.md)).

## Download

1. Get **SwipeDesk-…-windows-x64.zip** from the
   [latest release](https://github.com/krishn24-official/Window-Slider/releases/latest) and unzip it.
2. Double-click **swipedesk.exe**. The SwipeDesk icon appears in the tray (under the **^** by the clock).
3. Optional: right-click the tray icon → **Start with Windows**.

Windows may say **"Windows protected your PC"** because SwipeDesk isn't code-signed yet: click
**More info → Run anyway**. Quitting (tray menu or Ctrl+Alt+Q) puts every window back where it was.

For 3-finger swipes, turn off Windows' own: Settings → Bluetooth & devices → Touchpad →
Three-finger gestures → Swipes: **Nothing**.

## All shortcuts

### Touchpad and mouse

| Gesture | What it does |
|---|---|
| 3-finger swipe left / right | Slide the strip with your fingers; lift to settle on a window (a quick flick goes further) |
| 3-finger swipe past the last (or first) window | Wrap around to the other end |
| 3-finger swipe up / down | Open / close the overview |
| Alt + mouse wheel | One window left / right (two-finger scroll with Alt held works too) |
| Click a window, Alt+Tab, or the taskbar | The strip scrolls to that window |
| Window's maximize button (or double-click its title bar) | Make its column full width; again = back to the old width |
| Drag a window's edge | Its column keeps the new width |

### Moving around

| Keys | What it does |
|---|---|
| Ctrl+Alt+← / → | Previous / next window (wraps around at the ends) |
| Ctrl+Alt+↑ / ↓ | Window above / below in a stack, or previous / next tab |
| Ctrl+Alt+O | Overview: every window as a live thumbnail |

### Arranging

| Keys | What it does |
|---|---|
| Ctrl+Alt+Shift+← / → | Move the window left / right along the strip |
| Ctrl+Alt+R | Cycle width: 1/3 → 1/2 → 2/3 → full |
| Ctrl+Alt+K | Stack the window under the one on its left (both visible, one above the other) |
| Ctrl+Alt+U | Take the window out of its stack into its own column |
| Ctrl+Alt+T | Turn a stack into tabs (one window at a time, full height, tab bar on top), and back |
| Ctrl+Alt+Space | Float the window: off the strip, centred, left alone; again = back on the strip. If another app owns Ctrl+Alt+Space (the Copilot app can), it's **Ctrl+Alt+Shift+Space** |
| Ctrl+Alt+N | Send the window to the next monitor |

### Layouts and grids

They take the focused window and the ones after it on the strip. Also in the tray menu → **Layouts**.

| Keys | Layout |
|---|---|
| Ctrl+Alt+1 | Full screen |
| Ctrl+Alt+2 | 2 side by side |
| Ctrl+Alt+3 | 3 side by side |
| Ctrl+Alt+4 | Grid of 4 (2 × 2) |
| Ctrl+Alt+5 | Grid of 5 (2 + 1 + 2) |
| Ctrl+Alt+6 | Grid of 6 (3 × 2) |
| Ctrl+Alt+7 | 2 stacked + 1 big |
| Ctrl+Alt+8 | 1 big + 2 stacked |

### Modes and app

| Keys | What it does |
|---|---|
| Ctrl+Alt+F | Full-screen mode: every window full screen, swipe flips between them. After a grid, puts everything back to full screen; pressed again, turns the mode off |
| Ctrl+Alt+P | Pause (puts every window back) / resume |
| Ctrl+Alt+Q | Quit (puts every window back) |

### In the overview

| Keys | What it does |
|---|---|
| Click, or arrow keys + Enter | Jump to that window |
| Esc, click the background, or 3-finger swipe down | Close |

### In Chrome (SwipeDesk Tabs extension)

| Keys | What it does |
|---|---|
| Alt+Shift+D | Pop the current tab, or every Ctrl+clicked tab, out into its own window |
| Alt+Shift+G | Send every popped-out tab back to the window it came from |
| Toolbar button | Pop the current tab out |
| (unassigned) | Pop every tab in this window out; set a key at `chrome://extensions/shortcuts` |

## Good to know

- **Minimized windows** keep their spot on the strip (an empty gap); swiping or pressing onto it brings the window back.
- **Virtual desktops**: windows on another desktop take no space, and come back in the same place, stack and width when you switch back.
- **Full-screen apps** (movies, games, slideshows) are left alone, and the position indicator never covers them.
- **Multiple monitors** (Extend mode): each monitor has its own strip. Swipes and Alt + wheel act on the monitor under the mouse pointer. Dragging a window to another monitor moves it to that strip; unplugging a monitor moves its windows to the main screen. Mirrored displays count as one screen.
- **Position indicator**: the mini-map at the bottom while the strip moves. Blue = focused, hollow = minimized, white frame = what's on screen.

## Tray menu

Right-click the tray icon: Full-screen mode · Layouts · Show position indicator · Start with Windows ·
**Edit settings...** · Pause · Quit.

**Edit settings** opens `%APPDATA%\SwipeDesk\settings.txt` in Notepad: swipe speed and direction,
gap between windows, Alt + wheel, wrap-around. Save, then Pause + Resume (Alt + wheel needs a restart).

## Chrome extension install

Until it's on the Chrome Web Store: open `chrome://extensions`, turn on **Developer mode**, click
**Load unpacked**, and pick the `chrome-extension` folder from the download. It can't read your
pages, URLs or tab titles.

## Current limits

- Skips dialogs, non-resizable windows, always-on-top windows, and apps running as administrator
  (unless SwipeDesk itself runs as administrator).
- 3-finger swipes need a Windows Precision Touchpad (most laptops since 2016).
- Chrome shows a blank preview in the overview while it's off screen (it stops drawing when hidden).

## Build from source

    cargo run               # debug build, console shows logs and shortcuts
    cargo build --release   # target\release\swipedesk.exe, standalone, tray icon only
    cargo test
    cargo clippy --all-targets
    node tools/test_extension.js chrome-extension/background.js

Releases: push a tag like `v0.2.0`; `.github/workflows/release.yml` tests, builds and publishes
the zips. `store/` holds the Chrome Web Store listing text and icon.
