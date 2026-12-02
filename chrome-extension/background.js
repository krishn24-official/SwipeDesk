// SwipeDesk Tabs: moves tabs into their own windows (SwipeDesk lays each window out on its strip)
// and sends them back. Needs no access to page content or URLs.

// { poppedWindowId: windowItCameFrom } for windows created by "pop out", so "gather"
// only touches those and knows where each belongs. Session storage survives the
// service worker sleeping (it is cleared when Chrome or the extension restarts).
async function poppedMap() {
  const { popped = {} } = await chrome.storage.session.get("popped");
  // Version 1.0.0 stored a plain list of ids with no origin.
  if (Array.isArray(popped)) return Object.fromEntries(popped.map((id) => [id, null]));
  return popped;
}

async function saveMap(map) {
  await chrome.storage.session.set({ popped: map });
}

async function popOut(tabs, source) {
  // Keep at least one tab behind so the original window stays open.
  const movable = tabs.length >= source.tabs.length ? tabs.slice(1) : tabs;
  const map = await poppedMap();
  for (const tab of movable) {
    // Each new window is focused, so SwipeDesk inserts it right after the previous one,
    // keeping the tabs in their original order on the strip.
    const win = await chrome.windows.create({ tabId: tab.id, focused: true, state: "normal" });
    map[win.id] = source.id;
  }
  await saveMap(map);
}

async function focusedNormalWindow() {
  const win = await chrome.windows.getLastFocused({ populate: true });
  return win && win.type === "normal" ? win : null;
}

async function popOutSelected() {
  const win = await focusedNormalWindow();
  if (!win) return;
  const selected = win.tabs.filter((t) => t.highlighted);
  await popOut(selected.length > 1 ? selected : win.tabs.filter((t) => t.active), win);
}

async function popOutAll() {
  const win = await focusedNormalWindow();
  if (win) await popOut(win.tabs, win);
}

// Send every popped-out tab back to the window it came from. Works from any window,
// including a popped-out one.
async function gather() {
  const current = await focusedNormalWindow();
  if (!current) return;
  const map = await poppedMap();
  const windows = await chrome.windows.getAll({ populate: true, windowTypes: ["normal"] });
  const byId = new Map(windows.map((w) => [w.id, w]));

  // Follow origins back to a window that still exists and wasn't popped out itself.
  const home = (id) => {
    const seen = new Set();
    while (id in map && !seen.has(id)) {
      seen.add(id);
      id = map[id];
    }
    return byId.has(id) ? id : null;
  };
  // If the origin is gone: the current window if it's a "home" window, else any non-popped one.
  const fallback =
    (!(current.id in map) && current.id) ||
    (windows.find((w) => !(w.id in map) && w.incognito === current.incognito) || {}).id ||
    null;

  let focusTarget = home(current.id) ?? current.id;
  // Keep showing the page you were looking at when you pressed gather.
  const keepActive = (current.tabs.find((t) => t.active) || {}).id;
  for (const win of windows) {
    if (!(win.id in map)) continue;
    const dest = home(win.id) ?? fallback;
    if (dest == null || dest === win.id || byId.get(dest).incognito !== win.incognito) continue;
    // Moving the last tab out closes the window; SwipeDesk closes the gap on its strip.
    await chrome.tabs.move(win.tabs.map((t) => t.id), { windowId: dest, index: -1 });
    if (win.id === current.id) focusTarget = dest;
    delete map[win.id];
  }
  // Forget windows that were closed some other way.
  for (const id of Object.keys(map)) if (!byId.has(Number(id))) delete map[id];
  await saveMap(map);
  if (byId.has(focusTarget)) {
    if (keepActive != null) await chrome.tabs.update(keepActive, { active: true });
    await chrome.windows.update(focusTarget, { focused: true });
  }
}

chrome.commands.onCommand.addListener((command) => {
  if (command === "pop-out") popOutSelected();
  else if (command === "gather") gather();
  else if (command === "pop-out-all") popOutAll();
});

// Clicking the toolbar button pops the current tab out.
chrome.action.onClicked.addListener(() => popOutSelected());

chrome.windows.onRemoved.addListener(async (id) => {
  const map = await poppedMap();
  if (id in map) {
    delete map[id];
    await saveMap(map);
  }
});
