'use strict';
// Guard & contract tests for the Helm mini-window bundle, CSP, slim size budget, and Tauri IPC parity.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { pathToFileURL } = require('node:url');
const { layerBody } = require('../../scripts/m1/ui-layer-boundary');

const ROOT = path.resolve(__dirname, '../..');
const DESIGN = path.join(ROOT, 'design/desktop-reference');
const TRAY = path.join(DESIGN, 'tray');

test('committed mini-ui.js and mini-ui.css match ui/vite.mini.config.ts output byte-for-byte', { timeout: 120000 }, () => {
  const out = fs.mkdtempSync(path.join(os.tmpdir(), 'helm-mini-ui-build-'));
  try {
    const vite = path.join(path.dirname(require.resolve('vite/package.json', { paths: [ROOT] })), 'bin/vite.js');
    const run = spawnSync(process.execPath, [vite, 'build', '--config', 'ui/vite.mini.config.ts', '--logLevel', 'error'], {
      cwd: ROOT,
      env: { ...process.env, MINI_UI_OUT: out },
      encoding: 'utf8',
    });
    assert.equal(run.status, 0, run.stderr || run.stdout);
    for (const file of ['mini-ui.js', 'mini-ui.css']) {
      assert.ok(fs.existsSync(path.join(TRAY, file)), file + ' missing in design/desktop-reference/tray/');
      assert.ok(
        fs.readFileSync(path.join(out, file)).equals(fs.readFileSync(path.join(TRAY, file))),
        file + ' is stale: run npm run build:mini and commit the result',
      );
    }
  } finally {
    fs.rmSync(out, { recursive: true, force: true });
  }
});

test('mini-ui bundle stays strictly leaner than full app bundle and scopes every utility', async () => {
  const sumJs = dir => {
    let total = 0;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) total += sumJs(full);
      else if (entry.name.endsWith('.js')) total += fs.statSync(full).size;
    }
    return total;
  };
  const fullJs = sumJs(path.join(DESIGN, 'ui'));
  const miniJs = fs.statSync(path.join(TRAY, 'mini-ui.js')).size;
  const fullCss = fs.statSync(path.join(DESIGN, 'ui/agent-ui.css')).size;
  const miniCss = fs.statSync(path.join(TRAY, 'mini-ui.css')).size;
  const miniJsText = fs.readFileSync(path.join(TRAY, 'mini-ui.js'), 'utf8');
  assert.ok(miniJs < 560 * 1024, `mini-ui.js (${miniJs}) must stay under 560 KiB after tree-shaking unused icons & Dialog`);
  for (const forbidden of ['pipette', 'chevrons-up-down', 'sliders-horizontal', 'corner-down-right', 'DialogContent', 'DialogOverlay']) {
    assert.ok(!miniJsText.includes(forbidden), `mini-ui.js must not bundle unused main-app symbol: ${forbidden}`);
  }
  assert.ok(miniJs < fullJs * 0.75, `mini-ui.js (${miniJs}) should stay strictly leaner than full app JS (${fullJs})`);
  assert.ok(miniCss < fullCss * 0.75, `mini-ui.css (${miniCss}) should stay strictly leaner than agent-ui.css (${fullCss})`);

  const { SCOPE_AT_RULE } = await import(pathToFileURL(path.join(ROOT, 'ui/scripts/scope-utilities.mjs')).href);
  const utilities = layerBody(fs.readFileSync(path.join(TRAY, 'mini-ui.css'), 'utf8'), 'utilities');
  const scopeAt = utilities.indexOf(SCOPE_AT_RULE + '{');
  assert.ok(scopeAt >= 0, 'mini-ui.css utilities layer must wrap rules inside ' + SCOPE_AT_RULE);
  let depth = 0, end = utilities.indexOf('{', scopeAt);
  for (; end < utilities.length; end++) {
    if (utilities[end] === '{') depth++;
    else if (utilities[end] === '}' && --depth === 0) break;
  }
  assert.equal(utilities.slice(end + 1).trim(), '', 'unexpected unscoped utility rule after @scope in mini-ui.css');
  assert.ok(utilities.slice(scopeAt, end).length > 1000);
});

test('tray/card.html enforces strict CSP and loads only shared pure models + mini-ui bundle', () => {
  const html = fs.readFileSync(path.join(TRAY, 'card.html'), 'utf8');
  assert.match(html, /script-src 'self'/);
  assert.match(html, /object-src 'none'/);
  assert.match(html, /base-uri 'none'/);
  assert.deepEqual(
    [...html.matchAll(/<link rel="stylesheet" href="([^"]+)">/g)].map(m => m[1]),
    ['../fonts.css', '../tokens.css', 'mini-ui.css'],
  );
  const scripts = [...html.matchAll(/<script src="([^"]+)"><\/script>/g)].map(m => m[1]);
  assert.equal(scripts.at(-1), 'mini-ui.js');
  assert.ok(
    scripts.indexOf('../../../src/m1/pricing-labels.js') !== -1
      && scripts.indexOf('../../../src/m1/pricing-labels.js') < scripts.indexOf('../../../src/m1/cost-table.js'),
    'pricing-labels.js must load before cost-table.js in tray/card.html',
  );
  assert.ok(!scripts.includes('card.js'), 'legacy card.js must stay retired');
  assert.equal(fs.existsSync(path.join(TRAY, 'card.js')), false);
  assert.equal(fs.existsSync(path.join(TRAY, 'card.css')), false);
});

test('every tray_open show-* command in Rust is handled by ui/src/app-shell.ts and src/quota/desktop-shell.js', () => {
  const trayCard = fs.readFileSync(path.join(ROOT, 'src-tauri/src/tray_card.rs'), 'utf8');
  const appShell = fs.readFileSync(path.join(ROOT, 'ui/src/app-shell.ts'), 'utf8');
  const desktopShell = fs.readFileSync(path.join(ROOT, 'src/quota/desktop-shell.js'), 'utf8');
  const commands = [...new Set([...trayCard.matchAll(/"(show-[a-z-]+)"/g)].map(m => m[1]))].sort();
  assert.ok(commands.length >= 8, 'Expected all 8 show-* commands in tray_card.rs');
  for (const cmd of commands) {
    assert.ok(appShell.includes(`"${cmd}"`), `ui/src/app-shell.ts must handle tray_open command "${cmd}"`);
    assert.ok(desktopShell.includes(`'${cmd}'`), `src/quota/desktop-shell.js must allow tray:open command '${cmd}'`);
  }
});

test('Tauri tray-bridge.js invokes only registered tray_* commands in src-tauri/src/reader.rs', () => {
  const bridge = fs.readFileSync(path.join(ROOT, 'src-tauri/ui/tray-bridge.js'), 'utf8');
  const reader = fs.readFileSync(path.join(ROOT, 'src-tauri/src/reader.rs'), 'utf8');
  const invoked = [...new Set([...bridge.matchAll(/trayInvoke\(\s*'([a-z0-9_]+)'/g)].map(m => m[1]))].sort();
  assert.ok(invoked.length >= 10, 'Expected full mini-window IPC surface in tray-bridge.js');
  for (const cmd of invoked) {
    assert.ok(reader.includes(`crate::tray_card::${cmd}`), `Missing handler for ${cmd} in reader.rs`);
  }
});

test('mini widget defaults live in single source mini-widget-defaults.ts and theme sync reaches pinned mini-window', () => {
  const miniMain = fs.readFileSync(path.join(ROOT, 'ui/src/mini-main.tsx'), 'utf8');
  const miniHost = fs.readFileSync(path.join(ROOT, 'ui/src/data/mini-host.ts'), 'utf8');
  const defaults = fs.readFileSync(path.join(ROOT, 'ui/src/data/mini-widget-defaults.ts'), 'utf8');
  assert.match(defaults, /export function miniDefaultWidgets/);
  assert.match(defaults, /export function patchMiniWidgetModel/);
  assert.ok(!miniMain.includes('cost.month'), 'mini-main.tsx must import mini widget defaults from mini-widget-defaults.ts');
  assert.ok(!miniHost.includes('cost.month'), 'mini-host.ts must import mini widget defaults from mini-widget-defaults.ts');

  const windowShell = fs.readFileSync(path.join(ROOT, 'src-tauri/src/window_shell.rs'), 'utf8');
  const reader = fs.readFileSync(path.join(ROOT, 'src-tauri/src/reader.rs'), 'utf8');
  assert.match(windowShell, /crate::tray_card::sync_theme/, 'desktop_theme must sync theme to an open pinned mini-window');
  assert.match(reader, /crate::tray_card::sync_theme/, 'WM_SETTINGCHANGE theme callback must sync theme to an open pinned mini-window');
});
