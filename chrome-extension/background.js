// Reel Tabs: moves tabs into their own windows (Reel lays each window out on its strip)
// and gathers them back. Needs no access to page content or URLs.

// Window ids created by "pop out", so "gather" only touches those and never your
// other Chrome windows. Session storage survives the service worker sleeping.
async function poppedWindows() {
  const { popped = [] } = await chrome.storage.session.get("popped");
  return new Set(popped);
}

async function savePopped(set) {
  await chrome.storage.session.set({ popped: [...set] });
}

async function popOut(tabs, sourceTabCount) {
  // Keep at least one tab behind so the original window stays open.
  const movable = tabs.length >= sourceTabCount ? tabs.slice(1) : tabs;
  const popped = await poppedWindows();
  for (const tab of movable) {
    // Each new window is focused, so Reel inserts it right after the previous one,
    // keeping the tabs in their original order on the strip.
    const win = await chrome.windows.create({ tabId: tab.id, focused: true, state: "normal" });
    popped.add(win.id);
  }
  await savePopped(popped);
}

async function popOutSelected() {
  const win = await chrome.windows.getLastFocused({ populate: true });
  if (!win || win.type !== "normal") return;
  const selected = win.tabs.filter((t) => t.highlighted);
  const tabs = selected.length > 1 ? selected : win.tabs.filter((t) => t.active);
  await popOut(tabs, win.tabs.length);
}

async function popOutAll() {
  const win = await chrome.windows.getLastFocused({ populate: true });
  if (!win || win.type !== "normal") return;
  await popOut(win.tabs, win.tabs.length);
}

async function gather() {
  const target = await chrome.windows.getLastFocused();
  if (!target || target.type !== "normal") return;
  const popped = await poppedWindows();
  const windows = await chrome.windows.getAll({ populate: true, windowTypes: ["normal"] });
  for (const win of windows) {
    if (win.id === target.id || !popped.has(win.id) || win.incognito !== target.incognito) continue;
    // Moving the last tab out closes the window; Reel closes the gap on its strip.
    await chrome.tabs.move(win.tabs.map((t) => t.id), { windowId: target.id, index: -1 });
    popped.delete(win.id);
  }
  // Forget windows that were closed some other way.
  const alive = new Set(windows.map((w) => w.id));
  for (const id of popped) if (!alive.has(id)) popped.delete(id);
  await savePopped(popped);
  await chrome.windows.update(target.id, { focused: true });
}

chrome.commands.onCommand.addListener((command) => {
  if (command === "pop-out") popOutSelected();
  else if (command === "gather") gather();
  else if (command === "pop-out-all") popOutAll();
});

// Clicking the toolbar button pops the current tab out.
chrome.action.onClicked.addListener(() => popOutSelected());

chrome.windows.onRemoved.addListener(async (id) => {
  const popped = await poppedWindows();
  if (popped.delete(id)) await savePopped(popped);
});
