'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const ROOT = path.resolve(__dirname, '../..');
const BRIDGES_TS = path.join(ROOT, 'ui/src/data/bridges.ts');

function extractInstallTauriReader() {
  const source = fs.readFileSync(BRIDGES_TS, 'utf8');
  const start = source.indexOf('function installTauriReader(');
  const end = source.indexOf('\nif (import.meta.env.VITE_QUOTADOCK_TAURI_READER');
  assert.ok(start >= 0 && end > start, 'installTauriReader block must exist in bridges.ts');
  const snippet = source.slice(start, end) + '\nglobalThis.installTauriReader = installTauriReader;\n';
  return ts.transpileModule(snippet, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
    },
  }).outputText;
}

function createHarness({ invokeImpl, listenImpl } = {}) {
  const code = extractInstallTauriReader();
  const docListeners = new Map();
  const winListeners = new Map();
  const toasts = [];
  let titlebar = null;

  const makeElement = tag => {
    const el = {
      tagName: tag.toUpperCase(),
      className: '',
      type: '',
      dataset: {},
      attributes: new Map(),
      children: [],
      listeners: new Map(),
      setAttribute(k, v) { this.attributes.set(k, String(v)); },
      getAttribute(k) { return this.attributes.get(k) ?? null; },
      addEventListener(type, fn) {
        const list = this.listeners.get(type) || [];
        list.push(fn);
        this.listeners.set(type, list);
      },
      append(...nodes) { this.children.push(...nodes); },
      closest() { return null; },
      click() {
        for (const fn of this.listeners.get('click') || []) fn({ button: 0, detail: 1 });
      },
    };
    return el;
  };
  titlebar = makeElement('div');

  const windowObj = {
    addEventListener(type, fn) {
      const list = winListeners.get(type) || [];
      list.push(fn);
      winListeners.set(type, list);
    },
    appShell: {
      toast(msg) { toasts.push(msg); },
    },
  };
  const documentObj = {
    addEventListener(type, fn) {
      const list = docListeners.get(type) || [];
      list.push(fn);
      docListeners.set(type, list);
    },
    querySelector(sel) {
      return sel === '#appTitlebar' ? titlebar : null;
    },
    createElement: makeElement,
  };

  class MockElement {}
  const context = vm.createContext({
    window: windowObj,
    document: documentObj,
    Element: MockElement,
    Intl,
    Object,
    Promise,
    Error,
    String,
    Number,
    Boolean,
    Array,
    Map,
    Set,
    setTimeout,
    clearTimeout,
  });
  vm.runInContext(code, context);

  const api = {
    core: {
      invoke: invokeImpl || (async () => ({})),
    },
    event: {
      listen: listenImpl || (async () => () => {}),
    },
  };
  context.installTauriReader(api);
  return {
    window: windowObj,
    document: documentObj,
    titlebar,
    toasts,
    fireDOMContentLoaded() {
      for (const fn of docListeners.get('DOMContentLoaded') || []) fn();
    },
  };
}

function deferred() {
  let resolve, reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

test('A09: onUpdate registered before or after initial get() catches up once when listen promise resolves after initial read', async () => {
  // Case 1: onUpdate() called first (like preview.js & useBridge), then get() called while listen() is still pending.
  // Backend emits usage:update during the window before listen() finishes resolving.
  const listenGate = deferred();
  const harness1 = createHarness({
    invokeImpl: async cmd => ({ cmd, snapshotRevision: 1 }),
    listenImpl: (event) => {
      if (event === 'usage:update') return listenGate.promise;
      return Promise.resolve(() => {});
    },
  });

  let updates1 = 0;
  harness1.window.usageTransport.onUpdate(() => { updates1++; });
  await harness1.window.usageTransport.get(null);
  assert.equal(updates1, 0, 'before listen resolves, callback has not fired');

  listenGate.resolve(() => {});
  await new Promise(r => setImmediate(r));
  assert.equal(updates1, 1, 'once listen registration completes after an overlap with get(), callback must fire once to close the race window');

  // Case 2: get() called first while no listener exists yet, then onUpdate() registered and resolves later.
  const listenGate2 = deferred();
  const harness2 = createHarness({
    invokeImpl: async cmd => ({ cmd, snapshotRevision: 1 }),
    listenImpl: (event) => {
      if (event === 'usage:update') return listenGate2.promise;
      return Promise.resolve(() => {});
    },
  });

  let updates2 = 0;
  const getPromise = harness2.window.usageTransport.get(null);
  harness2.window.usageTransport.onUpdate(() => { updates2++; });
  await getPromise;
  listenGate2.resolve(() => {});
  await new Promise(r => setImmediate(r));
  assert.equal(updates2, 1, 'get-before-onUpdate overlap also triggers one catch-up notification when listen resolves');
});

test('A09: quotaBridge, githubBridge, updateBridge, windowBridge.onState, and onInstallUpdate close the listen/read race window', async () => {
  const gates = new Map();
  const getGate = event => {
    if (!gates.has(event)) gates.set(event, deferred());
    return gates.get(event);
  };
  const harness = createHarness({
    invokeImpl: async cmd => ({ ok: true, cmd, maximized: false }),
    listenImpl: event => getGate(event).promise,
  });

  const fired = {
    quota: 0,
    provider: 0,
    github: 0,
    update: 0,
    install: 0,
    winState: 0,
  };

  harness.window.quotaBridge.onUpdate(() => { fired.quota++; });
  await harness.window.quotaBridge.get();
  getGate('quota:update').resolve(() => {});

  harness.window.quotaBridge.onProviderUpdate(() => { fired.provider++; });
  await harness.window.quotaBridge.providers();
  getGate('quota:providerUpdate').resolve(() => {});

  harness.window.githubBridge.onUpdate(() => { fired.github++; });
  await harness.window.githubBridge.get();
  getGate('github:update').resolve(() => {});

  harness.window.updateBridge.onUpdate(() => { fired.update++; });
  await harness.window.updateBridge.get();
  getGate('update:state').resolve(() => {});

  harness.window.usageTransport.onInstallUpdate(() => { fired.install++; });
  await harness.window.usageTransport.installers();
  getGate('usage:installUpdate').resolve(() => {});

  harness.window.windowBridge.onState(() => { fired.winState++; });
  await harness.window.windowBridge.state();
  getGate('window:state').resolve(() => {});

  await new Promise(r => setImmediate(r));
  assert.deepEqual(fired, {
    quota: 1,
    provider: 1,
    github: 1,
    update: 1,
    install: 1,
    winState: 1,
  });
});

test('A09: windowBridge.onCommand does not duplicate action commands and early unsubscribe cancels pending listener cleanly', async () => {
  const cmdGate = deferred();
  const pendingGate = deferred();
  let pendingCommand = 'open-settings';

  const harness = createHarness({
    invokeImpl: async cmd => {
      if (cmd === 'desktop_take_open_command') {
        const out = pendingCommand;
        pendingCommand = null;
        return out;
      }
      return null;
    },
    listenImpl: event => {
      if (event === 'window:command') return cmdGate.promise;
      if (event === 'window:openCommandPending') return pendingGate.promise;
      return Promise.resolve(() => {});
    },
  });

  const received = [];
  const stopCmd = harness.window.windowBridge.onCommand(cmd => received.push(cmd));
  cmdGate.resolve(() => {});
  pendingGate.resolve(() => {});
  await new Promise(r => setImmediate(r));
  assert.deepEqual(received, ['open-settings'], 'pending open command must be consumed exactly once');
  stopCmd();

  // Early unsubscribe before listen resolves must not fire callback or leak registration
  const lateGate = deferred();
  const harnessLate = createHarness({
    invokeImpl: async () => ({}),
    listenImpl: () => lateGate.promise,
  });
  let lateFired = 0;
  let lateUnlistened = 0;
  const unsub = harnessLate.window.usageTransport.onUpdate(() => { lateFired++; });
  await harnessLate.window.usageTransport.get(null);
  unsub();
  lateGate.resolve(() => { lateUnlistened++; });
  await new Promise(r => setImmediate(r));
  assert.equal(lateFired, 0, 'unsubscribed listener must never fire catch-up');
  assert.equal(lateUnlistened, 1, 'late-resolved listen must immediately invoke its unlisten function');
});

test('A22: explicit caption and menu rejections surface user-perceivable toast feedback while drag stays quiet', async () => {
  const harness = createHarness({
    invokeImpl: async cmd => {
      if (cmd === 'desktop_caption') throw new Error('WINDOW_ACTION_REJECTED');
      if (cmd === 'desktop_menu') throw new Error('WINDOW_ACTION_REJECTED');
      if (cmd === 'desktop_state') return { focused: true, maximized: false };
      return {};
    },
  });

  harness.fireDOMContentLoaded();
  const controls = harness.titlebar.children[0];
  assert.ok(controls, 'tauri-caption controls mounted');
  const [minBtn, maxBtn, closeBtn] = controls.children;

  minBtn.click();
  await new Promise(r => setImmediate(r));
  assert.equal(harness.toasts.length, 1, 'minimize failure notifies user');

  maxBtn.click();
  await new Promise(r => setImmediate(r));
  assert.equal(harness.toasts.length, 2, 'toggleMaximize failure notifies user');

  closeBtn.click();
  await new Promise(r => setImmediate(r));
  assert.equal(harness.toasts.length, 3, 'close failure notifies user');

  await assert.rejects(() => harness.window.windowBridge.menu('app'), /WINDOW_ACTION_REJECTED/);
  assert.equal(harness.toasts.length, 4, 'menu rejection surfaces toast feedback and still rejects');
});

