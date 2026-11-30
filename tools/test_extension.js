// Runs chrome-extension/background.js against a fake Chrome to test pop-out / gather.
// Usage: node tools/test_extension.js chrome-extension/background.js
const fs = require("fs");
const vm = require("vm");
const assert = require("assert");

function makeChrome(layout) {
  let nextId = 100;
  let focused = layout.focused;
  const windows = layout.windows.map((w) => ({ id: w.id, type: "normal", incognito: false, tabs: w.tabs.map((t) => ({ ...t })) }));
  const store = {};
  const removedListeners = [];
  const find = (id) => windows.find((w) => w.id === id);
  const dropEmpty = () => {
    for (const w of [...windows]) {
      if (w.tabs.length === 0) {
        windows.splice(windows.indexOf(w), 1);
        removedListeners.forEach((f) => f(w.id));
      }
    }
  };
  const takeTab = (tabId) => {
    for (const w of windows) {
      const i = w.tabs.findIndex((t) => t.id === tabId);
      if (i >= 0) return w.tabs.splice(i, 1)[0];
    }
    throw new Error("no tab " + tabId);
  };
  const chrome = {
    storage: { session: { get: async (k) => (k in store ? { [k]: store[k] } : {}), set: async (o) => Object.assign(store, o) } },
    windows: {
      getLastFocused: async () => find(focused),
      // Real Chrome returns a snapshot, not a live list.
      getAll: async () => windows.map((w) => ({ ...w, tabs: [...w.tabs] })),
      create: async ({ tabId }) => {
        const tab = takeTab(tabId);
        const w = { id: nextId++, type: "normal", incognito: false, tabs: [tab] };
        windows.push(w);
        focused = w.id;
        dropEmpty();
        return w;
      },
      update: async (id) => { focused = id; },
      onRemoved: { addListener: (f) => removedListeners.push(f) },
    },
    tabs: {
      update: async (id, { active }) => {
        for (const w of windows) {
          if (w.tabs.some((t) => t.id === id)) w.tabs.forEach((t) => (t.active = active && t.id === id));
        }
      },
      move: async (ids, { windowId }) => {
        for (const id of ids) find(windowId).tabs.push(takeTab(id));
        dropEmpty();
      },
    },
    commands: { onCommand: { addListener: () => {} } },
    action: { onClicked: { addListener: () => {} } },
  };
  return { chrome, windows, store, focus: (id) => (focused = id), focusedId: () => focused };
}

function load(src, sim) {
  const ctx = vm.createContext({ chrome: sim.chrome, Object, Array, Set, Map, Number });
  vm.runInContext(src, ctx);
  return ctx;
}

const tabIds = (sim) => sim.windows.map((w) => w.tabs.map((t) => t.id));

(async () => {
  const src = fs.readFileSync(process.argv[2], "utf8");

  // 1. Pop out the active tab, then gather while standing in the popped-out window.
  let sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11 }, { id: 12 }, { id: 13, active: true, highlighted: true }] }] });
  let ext = load(src, sim);
  await ext.popOutSelected();
  assert.deepStrictEqual(tabIds(sim), [[11, 12], [13]]);
  await ext.gather(); // focused = the popped window
  assert.deepStrictEqual(tabIds(sim), [[11, 12, 13]]);
  assert.strictEqual(sim.focusedId(), 1);
  assert.strictEqual(sim.windows[0].tabs.find((t) => t.active).id, 13); // still on the same page
  console.log("ok 1: gather from inside the popped-out window, same page stays in view");

  // 2. Ctrl+click two tabs, pop both out, gather from the original window.
  sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11, active: true, highlighted: true }, { id: 12, highlighted: true }, { id: 13, highlighted: true }, { id: 14 }] }] });
  ext = load(src, sim);
  await ext.popOutSelected();
  assert.deepStrictEqual(tabIds(sim), [[14], [11], [12], [13]]);
  sim.focus(1);
  await ext.gather();
  assert.deepStrictEqual(tabIds(sim), [[14, 11, 12, 13]]);
  console.log("ok 2: several selected tabs out and back");

  // 3. Other Chrome windows that weren't popped out are never touched.
  sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11 }, { id: 12, active: true, highlighted: true }] }, { id: 2, tabs: [{ id: 21 }] }] });
  ext = load(src, sim);
  await ext.popOutSelected();
  await ext.gather();
  assert.deepStrictEqual(tabIds(sim), [[11, 12], [21]]);
  console.log("ok 3: unrelated windows left alone");

  // 4. A single-tab window can't be emptied.
  sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11, active: true, highlighted: true }] }] });
  ext = load(src, sim);
  await ext.popOutSelected();
  assert.deepStrictEqual(tabIds(sim), [[11]]);
  console.log("ok 4: last tab stays");

  // 5. Origin closed meanwhile: tabs go to another normal window instead of being lost.
  sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11 }, { id: 12, active: true, highlighted: true }] }, { id: 2, tabs: [{ id: 21 }] }] });
  ext = load(src, sim);
  await ext.popOutSelected();
  await sim.chrome.tabs.move([11], { windowId: 2 }); // window 1 closes
  sim.focus(sim.windows.find((w) => w.tabs.some((t) => t.id === 12)).id);
  await ext.gather();
  assert.deepStrictEqual(tabIds(sim), [[21, 11, 12]]);
  console.log("ok 5: origin gone, falls back to another window");

  // 6. Data stored by v1.0.0 (plain list) still gathers.
  sim = makeChrome({ focused: 1, windows: [{ id: 1, tabs: [{ id: 11 }] }, { id: 7, tabs: [{ id: 71 }] }] });
  sim.store.popped = [7];
  ext = load(src, sim);
  await ext.gather();
  assert.deepStrictEqual(tabIds(sim), [[11, 71]]);
  console.log("ok 6: old storage format");
})().catch((e) => {
  console.error("FAIL", e.message);
  process.exit(1);
});
