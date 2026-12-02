# Chrome Web Store listing: SwipeDesk Tabs

Everything to paste into the Chrome Web Store developer dashboard
(https://chrome.google.com/webstore/devconsole). One-time developer registration fee: US $5.

## Upload

`SwipeDesk-Tabs-<version>-chrome.zip` from the GitHub release (or zip the *contents* of the
`chrome-extension` folder: `manifest.json` must be at the top level of the zip).

## Store listing tab

**Name:** SwipeDesk Tabs

**Summary** (max 132 characters):
> Pop Chrome tabs into their own windows with one key, and gather them back. Pairs with the free SwipeDesk window manager for Windows.

**Description:**
> Work with several Chrome tabs side by side.
>
> • Alt+Shift+D pops the current tab, or every tab you Ctrl+clicked, into its own window.
> • Alt+Shift+G sends every popped-out tab back to the window it came from, from any window.
> • Click the toolbar button to pop out the current tab.
>
> Only windows SwipeDesk Tabs created are gathered; your other Chrome windows are never touched.
>
> Best with SwipeDesk, a free scrolling window manager for Windows 10/11: each popped-out tab lands
> on SwipeDesk's strip next to the one you're on, so you can swipe between tabs with three fingers,
> put four of them in a grid, or see them all in an overview.
> Download SwipeDesk: https://github.com/krishn24-official/Window-Slider/releases/latest
>
> Private by design: SwipeDesk Tabs can't read your pages, URLs or tab titles, and collects nothing.
> Shortcuts can be changed at chrome://extensions/shortcuts.

**Category:** Productivity → Workflow & Planning (or Tools)

**Language:** English

**Store icon:** `store/store-icon-128.png`

**Screenshots** (1280×800 or 640×400, at least one): take them yourself with SwipeDesk running. For
example two or four popped-out tabs in a grid (Ctrl+Alt+4), and the overview (Ctrl+Alt+O). Use
pages without personal information (no email, CV or account pages).

## Privacy tab

**Single purpose:**
> Moves Chrome tabs into their own windows and back, so tabs can be arranged side by side.

**Permission justification, `storage`:**
> Remembers, for the current browsing session only, which windows the extension created and
> which window each came from, so "gather" returns tabs to the right place. Nothing else is stored.

**Remote code:** No, I am not using remote code.

**Data usage:** tick none of the data types. Certify that data is not sold, not used for
unrelated purposes, and not used for creditworthiness.

**Privacy policy URL:**
https://github.com/krishn24-official/Window-Slider/blob/main/PRIVACY.md
(this link works once the code is merged into `main`; until then use the `dev` branch link:
https://github.com/krishn24-official/Window-Slider/blob/dev/PRIVACY.md)

## Distribution tab

**Visibility:** Public · **Pricing:** Free · **Regions:** All regions
