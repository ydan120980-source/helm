'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const root = fs.realpathSync(path.resolve(__dirname, '../..'));
const renderer = 'design/desktop-reference';
const artifacts = path.join(root, 'artifacts');
fs.mkdirSync(artifacts, { recursive: true });
if (fs.realpathSync(artifacts) !== artifacts) throw Error('TAURI_STAGE_PATH_INVALID');
const stage = fs.mkdtempSync(path.join(artifacts, '.tauri-reader-ui-'));
const target = path.join(artifacts, 'tauri-reader-ui');
const ui = path.join(stage, renderer, 'ui');

function copy(file) {
  const src = path.join(root, file);
  if (!fs.existsSync(src)) return;
  const dest = path.join(stage, file);
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.copyFileSync(src, dest);
}

try {
  function collectRendererFiles(absDir, relPrefix) {
    const out = [];
    for (const entry of fs.readdirSync(absDir, { withFileTypes: true })) {
      if (entry.name.startsWith('.')) continue;
      const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      const full = path.join(absDir, entry.name);
      if (entry.isDirectory()) {
        if (rel === 'ui') continue; // Freshly built into stage by Vite below.
        if (rel === 'assets' || rel === 'fonts' || rel === 'tray' || /^(?:assets|fonts|tray)\//.test(rel)) {
          out.push(...collectRendererFiles(full, rel));
        }
      } else if (entry.isFile()) {
        if (rel === 'serve.js' || rel.endsWith('.map')) continue;
        if (/^[^/]+\.(?:js|css)$/.test(rel) || /^(?:assets|fonts|tray)\//.test(rel)) {
          out.push(`${renderer}/${rel}`);
        }
      }
    }
    return out;
  }
  for (const file of collectRendererFiles(path.join(root, renderer), '')) copy(file);
  const html = fs.readFileSync(path.join(root, renderer, 'index.html'), 'utf8');
  for (const match of html.matchAll(/src="\.\.\/\.\.\/(src\/(?:m1|quota)\/[\w-]+\.js)"/g)) copy(match[1]);
  const stagedHtml = html
    .replace("connect-src 'none'", 'connect-src ipc: http://ipc.localhost')
    .replace('</head>', '  <link rel="stylesheet" href="desktop-window.css">\n</head>');
  if (!stagedHtml.includes('connect-src ipc: http://ipc.localhost') || !stagedHtml.includes("img-src 'self' data: blob: https:;") || !stagedHtml.includes("frame-src 'self' http://127.0.0.1:*")) {
    throw Error('TAURI_RENDERER_CSP_INVALID');
  }
  fs.writeFileSync(path.join(stage, renderer, 'index.html'), stagedHtml);
  fs.copyFileSync(path.join(root, 'src-tauri/ui/desktop-window.css'), path.join(stage, renderer, 'desktop-window.css'));
  const trayPath = path.join(stage, renderer, 'tray', 'card.html');
  const traySource = fs.readFileSync(trayPath, 'utf8');
  for (const match of traySource.matchAll(/src="\.\.\/\.\.\/\.\.\/(src\/(?:m1|quota)\/[\w-]+\.js)"/g)) copy(match[1]);
  const stagedTray = traySource
    .replace("connect-src 'none'", 'connect-src ipc: http://ipc.localhost')
    .replace('<script src="mini-ui.js"></script>', '<script src="tray-bridge.js"></script>\n  <script src="mini-ui.js"></script>');
  if (!stagedTray.includes('connect-src ipc: http://ipc.localhost') || !stagedTray.includes('<script src="tray-bridge.js"></script>')) {
    throw Error('TAURI_TRAY_RENDERER_INVALID');
  }
  fs.writeFileSync(trayPath, stagedTray);
  fs.copyFileSync(path.join(root, 'src-tauri/ui/tray-bridge.js'), path.join(stage, renderer, 'tray', 'tray-bridge.js'));
  const vite = path.join(root, 'node_modules', 'vite', 'bin', 'vite.js');
  const build = spawnSync(process.execPath, [vite, 'build', '--config', 'ui/vite.config.ts'], {
    cwd: root, stdio: 'inherit', env: { ...process.env, AGENT_UI_OUT: ui, VITE_QUOTADOCK_TAURI_READER: '1' }
  });
  if (build.status !== 0) throw Error('TAURI_RENDERER_BUILD_FAILED');
  const miniBuild = spawnSync(process.execPath, [vite, 'build', '--config', 'ui/vite.mini.config.ts'], {
    cwd: root, stdio: 'inherit', env: { ...process.env, MINI_UI_OUT: path.join(stage, renderer, 'tray'), VITE_QUOTADOCK_TAURI_READER: '1' }
  });
  if (miniBuild.status !== 0) throw Error('TAURI_MINI_RENDERER_BUILD_FAILED');
  if (fs.existsSync(target) && fs.realpathSync(target) !== target) throw Error('TAURI_STAGE_PATH_INVALID');
  fs.rmSync(target, { recursive: true, force: true });
  fs.renameSync(stage, target);
} finally {
  fs.rmSync(stage, { recursive: true, force: true });
}
