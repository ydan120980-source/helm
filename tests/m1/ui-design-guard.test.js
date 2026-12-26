'use strict';
// The React layer's design guard (docs/m2/UI-SPEC-20261025.md, "自动检查"). Every visual value comes
// from the spec: colours, sizes, radii and motion are tokens, never literals, and pages compose
// kit components instead of styling or animating anything themselves. Exceptions live in
// ui/design-guard-allow.json, each with a reason; only the spec owner (Claude) adds them.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const SRC = path.resolve(__dirname, '../../ui/src');
const ALLOW = require('../../ui/design-guard-allow.json');

// vendor: upstream fluid-functionalism; theme and design: the spec itself.
const EXEMPT = ['vendor', 'theme', 'design'];
// Folders whose files may only compose kit components.
const COMPOSE_ONLY = ['pages', 'islands', 'data'];

function files(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap(entry => {
    const full = path.join(dir, entry.name);
    return entry.isDirectory() ? files(full) : [full];
  });
}

const RULES = [
  { id: 'colour-literal', test: /#[0-9a-fA-F]{3,8}\b|\b(rgba?|hsla?|oklch|oklab|lab|lch|color-mix)\(/g, why: 'colours come from tokens (bg-surface-*, text-foreground, bg-agent-* …)' },
  { id: 'arbitrary-value', test: /\b[a-z][a-z0-9-]*-\[[^\]\s]+\]|(?<![\w-])\[[a-z-]+:[^\]\s]+\]/g, why: 'no Tailwind arbitrary values or properties; use a theme utility' },
  { id: 'default-type-size', test: /\btext-(xs|sm|base|lg|xl|[2-9]xl)\b/g, why: 'type sizes: text-display/title/subtitle/body/caption/micro and text-figure-xl/lg/md/sm' },
  { id: 'palette-colour', test: /\b(bg|text|border|ring|fill|stroke|outline|divide|from|via|to|shadow|accent|caret|decoration|placeholder)-(slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|black|white)\b/g, why: 'no Tailwind palette colours; use semantic or identity tokens' },
  { id: 'font-weight', test: /\bfont-(thin|extralight|light|bold|extrabold|black)\b/g, why: 'weights: font-normal, font-medium, font-semibold' },
  { id: 'radius', test: /\brounded(-[trbl]{1,2}|-[se]{1,2})?(-(xs|sm|md|3xl|4xl))?(?![\w-])/g, filter: (match, text, at) => !/-(lg|xl|2xl|full|none)$/.test(match) && !(text[at - 1] === '"' && text[at + match.length] === '"'), why: 'radii: rounded-lg (controls 8), rounded-xl (popups 12), rounded-2xl (cards 16), rounded-full' },
  { id: 'important', test: /(?<=["'`\s])![a-z]+-[\w:-]*/g, why: 'no !important utilities' },
  { id: 'motion-literal', test: /transition=\{\{|\b(duration|delay|stiffness|damping|mass|bounce|visualDuration)\s*:\s*\d/g, why: 'motion values come from ui/src/design/motion.ts (spring.fast/moderate/slow, data.enter/update)' },
  { id: 'css-motion-utility', test: /\b(duration|ease|delay)-(?!80\b|160\b|240\b)[a-z0-9-]+|\banimate-[a-z-]+/g, why: 'CSS transitions only at the spring tiers: duration-80 / duration-160 / duration-240' },
  { id: 'inner-html', test: /dangerouslySetInnerHTML|\.innerHTML\s*=/g, why: 'no HTML injection' },
];

const COMPOSE_RULES = [
  { id: 'kit-only-import', test: /from\s+["'](@\/(components|lib|hooks)\/[^"']+|motion(\/react)?|@radix-ui\/[^"']+|@base-ui\/[^"']+)["']/g, why: 'pages import @ui/kit (and @ui/data), never fluid, Motion or Radix directly' },
  { id: 'page-hover', test: /\b(group-)?hover:/g, why: 'hover behaviour lives in kit components' },
  { id: 'page-style', test: /\bstyle=\{/g, why: 'pages do not style elements inline' },
  { id: 'page-transition', test: /\btransition(-[a-z]+)?\b(?=[^"'`]*["'`])/g, why: 'pages do not declare transitions' },
  { id: 'opacity-dimmed-text', test: /\btext-(foreground|muted-foreground|background|card-foreground|accent-foreground)\/\d+\b/g, why: 'never dim body/caption text with alpha slashes; use text-foreground or text-muted-foreground' },
  { id: 'icon-size-explicit', test: /<Icon(?!Button\b)[A-Za-z0-9]+\b[^>]*>/g, filter: hit => !/\bsize=\{/.test(hit) || /\b(?:size|w|h)-\d/.test(hit), why: 'icons must specify an explicit numeric size={...} prop without Tailwind w-/h-/size- overrides' },
];

function violations() {
  const out = [];
  for (const file of files(SRC)) {
    const relative = path.relative(SRC, file).replace(/\\/g, '/'), top = relative.split('/')[0];
    if (EXEMPT.includes(top)) continue;
    if (file.endsWith('.css')) { out.push(relative + ': stylesheets live in ui/src/theme only'); continue; }
    if (!/\.(tsx?|mts)$/.test(file)) continue;
    const text = fs.readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, '');
    const rules = COMPOSE_ONLY.includes(top) ? [...RULES, ...COMPOSE_RULES] : RULES;
    for (const rule of rules) for (const match of text.matchAll(rule.test)) {
      const hit = match[0].trim();
      if (rule.filter && !rule.filter(hit, text, match.index + match[0].indexOf(hit))) continue;
      if (ALLOW.some(entry => entry.file === relative && entry.rule === rule.id && entry.match === hit)) continue;
      out.push(relative + ' [' + rule.id + '] ' + hit + ' — ' + rule.why);
    }
  }
  return out;
}

test('React layer code takes every visual value from the spec', () => {
  assert.deepEqual(violations(), []);
});

test('every guard exception names its file, rule, exact match and reason', () => {
  for (const entry of ALLOW) {
    assert.ok(fs.existsSync(path.join(SRC, entry.file)), 'allowlisted file exists: ' + entry.file);
    assert.ok(entry.rule && entry.match && entry.reason && entry.reason.length >= 12, 'complete entry: ' + JSON.stringify(entry));
  }
});

test('CSS borders never misuse box-shadow token --card-edge as a border color', () => {
  const themeDir = path.join(SRC, 'theme');
  const offenders = [];
  for (const file of files(themeDir)) {
    if (!file.endsWith('.css')) continue;
    const rel = path.relative(SRC, file).replace(/\\/g, '/');
    const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
    lines.forEach((line, idx) => {
      if (/\bborder(?:-[a-z]+)?\s*:[^;]*--card-edge\b/.test(line)) {
        offenders.push(`${rel}:${idx + 1}: ${line.trim()}`);
      }
    });
  }
  assert.deepEqual(offenders, [], 'use a color token (e.g. --pj-hairline) for border and keep --card-edge strictly for box-shadow');
});

test('CSS app-region rules stay excluded from Tauri WebView2 and spinners stay layout-contained', () => {
  const themeDir = path.join(SRC, 'theme');
  const unscoped = [];
  for (const file of files(themeDir)) {
    if (!file.endsWith('.css')) continue;
    const rel = path.relative(SRC, file).replace(/\\/g, '/');
    const text = fs.readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
    for (const block of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const selector = block[1].trim();
      const body = block[2];
      if (!/(?:^|[;\s])(?:-webkit-)?app-region\s*:/i.test(body)) continue;
      // Split top-level selector list commas (ignoring commas inside :is(...)/:not(...)).
      const parts = [];
      let depth = 0, start = 0;
      for (let i = 0; i < selector.length; i++) {
        const ch = selector[i];
        if (ch === '(') depth++;
        else if (ch === ')') depth = Math.max(0, depth - 1);
        else if (ch === ',' && depth === 0) {
          parts.push(selector.slice(start, i).trim());
          start = i + 1;
        }
      }
      parts.push(selector.slice(start).trim());
      const nonEmpty = parts.filter(Boolean);
      const everyScoped = nonEmpty.length > 0 && nonEmpty.every(s => s.startsWith('html:not(.tauri-reader)'));
      if (!everyScoped) {
        unscoped.push(`${rel}: ${selector}`);
      }
    }
  }
  assert.deepEqual(
    unscoped,
    [],
    'Scope every app-region rule under html:not(.tauri-reader) so WebView2 never spawns Chrome_WidgetWin_0 drag-region child HWNDs (which freeze the UI thread at 155 Hz during titlebar spinner animations).'
  );

  const fluidHelpers = fs.readFileSync(path.join(themeDir, 'fluid-helpers.css'), 'utf8');
  const spinnerBlock = fluidHelpers.match(/\.ff-agent-spinner\s*\{([^}]*)\}/);
  assert.ok(spinnerBlock, 'missing .ff-agent-spinner rule in fluid-helpers.css');
  assert.match(spinnerBlock[1], /contain\s*:\s*layout\s+paint/, '.ff-agent-spinner must set contain: layout paint');
  assert.match(spinnerBlock[1], /overflow\s*:\s*hidden/, '.ff-agent-spinner must set overflow: hidden');

  const rootDir = path.resolve(__dirname, '../..');
  const appBusRs = fs.readFileSync(path.join(rootDir, 'src-tauri/src/app_bus.rs'), 'utf8');
  assert.match(
    appBusRs,
    /SetIsNonClientRegionSupportEnabled\(\s*false\s*\)/,
    'app_bus.rs must disable WebView2 native non-client drag-region support'
  );
  const readerRs = fs.readFileSync(path.join(rootDir, 'src-tauri/src/reader.rs'), 'utf8');
  assert.match(readerRs, /disable_webview_non_client_region/, 'reader.rs must call disable_webview_non_client_region on main window');
  assert.match(readerRs, /tauri-reader/, 'reader.rs must inject tauri-reader class via initialization_script');
  const trayCardRs = fs.readFileSync(path.join(rootDir, 'src-tauri/src/tray_card.rs'), 'utf8');
  assert.match(trayCardRs, /disable_webview_non_client_region/, 'tray_card.rs must call disable_webview_non_client_region on mini window');
});

test('TaskStageCard keeps frameless dot-matrix well transparent in dark mode', () => {
  const rootDir = path.resolve(__dirname, '../..');
  const tokensCss = fs
    .readFileSync(path.join(rootDir, 'design/desktop-reference/tokens.css'), 'utf8')
    .replace(/@media\s*\(\s*forced-colors\s*:\s*active\s*\)\s*\{[\s\S]*?\n\}/g, '');
  const decls = [...tokensCss.matchAll(/--task-matrix-well\s*:\s*([^;]+);/g)].map(m => m[1].trim());
  assert.ok(decls.length >= 2, 'expected light and dark --task-matrix-well declarations in tokens.css');
  assert.ok(
    decls.every(v => v === 'transparent'),
    `Light & dark --task-matrix-well must stay transparent (got: ${decls.join(', ')}) so TaskStageCard never draws an inner grey box.`
  );
});

module.exports = { violations };
