'use strict';
const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');
const test = require('node:test');
const assert = require('node:assert/strict');

const ROOT = path.resolve(__dirname, '../..');

function read(rel) {
  return fs.readFileSync(path.join(ROOT, rel), 'utf8');
}

function decodePngCornerAlphas(svgText) {
  const match = svgText.match(/data:image\/png;base64,([A-Za-z0-9+/=]+)/);
  assert.ok(match, 'antigravity.svg must contain an embedded PNG data URI');
  const buf = Buffer.from(match[1], 'base64');
  assert.equal(buf.slice(0, 8).toString('hex'), '89504e470d0a1a0a', 'valid PNG signature');
  const w = buf.readUInt32BE(16);
  const h = buf.readUInt32BE(20);
  const colorType = buf[25];
  assert.equal(colorType, 6, 'antigravity PNG must be RGBA (colorType 6)');
  let off = 8;
  const chunks = [];
  while (off < buf.length) {
    const len = buf.readUInt32BE(off);
    const type = buf.slice(off + 4, off + 8).toString('ascii');
    if (type === 'IDAT') chunks.push(buf.slice(off + 8, off + 8 + len));
    off += 12 + len;
  }
  const raw = zlib.inflateSync(Buffer.concat(chunks));
  const bpp = 4;
  const stride = w * bpp;
  const rgba = Buffer.alloc(w * h * 4);
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a);
    const pb = Math.abs(p - b);
    const pc = Math.abs(p - c);
    return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
  };
  for (let y = 0; y < h; y++) {
    const f = raw[y * (stride + 1)];
    const row = y * stride;
    const src = y * (stride + 1) + 1;
    for (let i = 0; i < stride; i++) {
      const x = raw[src + i];
      const a = i >= bpp ? rgba[row + i - bpp] : 0;
      const b = y > 0 ? rgba[row - stride + i] : 0;
      const c = i >= bpp && y > 0 ? rgba[row - stride + i - bpp] : 0;
      rgba[row + i] = (f === 0 ? x : f === 1 ? x + a : f === 2 ? x + b : f === 3 ? x + ((a + b) >> 1) : x + paeth(a, b, c)) & 255;
    }
  }
  const alphaAt = (x, y) => rgba[(y * w + x) * 4 + 3];
  return [alphaAt(0, 0), alphaAt(w - 1, 0), alphaAt(0, h - 1), alphaAt(w - 1, h - 1)];
}

test('Antigravity icon asset has transparent corners (no opaque white sticker box)', () => {
  const svg = read('design/desktop-reference/assets/agents/antigravity.svg');
  const corners = decodePngCornerAlphas(svg);
  assert.deepEqual(corners, [0, 0, 0, 0], `expected transparent corners, got alphas ${JSON.stringify(corners)}`);
});

test('Fluid controls do not apply CJK-clipping [text-box:trim-both_cap_alphabetic]', () => {
  const dir = path.join(ROOT, 'ui/src/vendor/fluid/components');
  const hits = [];
  for (const name of fs.readdirSync(dir)) {
    if (!name.endsWith('.tsx') && !name.endsWith('.ts')) continue;
    const content = fs.readFileSync(path.join(dir, name), 'utf8');
    if (content.includes('text-box:trim-both')) hits.push(name);
  }
  assert.deepEqual(hits, [], `CJK-clipping text-box:trim-both found in: ${hits.join(', ')}`);
});

test('Tokens and typography enforce Apple optical tracking, dark segmented track contrast, and root scrollbar tokens', () => {
  const tokens = read('design/desktop-reference/tokens.css');
  for (const token of ['--tracking-display:', '--tracking-title:', '--tracking-subtitle:', '--tracking-caption:', '--tracking-micro:', '--ff-track:', '--ff-thumb:', '--scrollbar-thumb:']) {
    assert.ok(tokens.includes(token), `missing token ${token} in tokens.css`);
  }
  assert.ok(tokens.includes(':root:has(body.dark)'), 'root dark scrollbar token scope must exist');
  const indexCss = read('ui/src/theme/index.css');
  assert.ok(indexCss.includes('font-weight: 440'), 'React roots must set crisp Windows/CJK base weight 440');
  assert.ok(indexCss.includes('font-synthesis-weight: none'), 'React roots must disable faux bold synthesis');
  assert.ok(indexCss.includes('-webkit-font-smoothing: auto'), 'Light mode must keep crisp ClearType subpixel rendering');
  assert.ok(indexCss.includes('--text-display--letter-spacing: var(--tracking-display)'), 'display tracking mapped');
  assert.ok(!/@theme\s*\{/.test(indexCss), 'index.css must use @theme inline so dark-mode overrides on body.dark resolve dynamically');
  assert.ok(indexCss.includes('[role="dialog"]') && indexCss.includes('--track: var(--ff-track);'), 'index.css must rebind --track/--thumb inside [role="dialog"] for dark dialog overrides');
  assert.ok(tokens.includes('--ff-track-edge: none;'), 'segmented track must stay borderless without double-outline clutter');
  assert.ok(tokens.includes('--panel-edge: transparent;'), 'main and mini panels must stay borderless without boxy perimeter lines');
  assert.ok(tokens.includes('--badge-warn-bg:') && tokens.includes('--badge-warn-text:'), 'warning badges must define crisp light/dark borderless tokens');
  assert.ok(/:root:has\(body\.dark\)[^}]*--bg:\s*#111112;/.test(tokens), 'dark root html must inherit dark --bg to prevent white resize flash');
  assert.ok(tokens.includes('--cost-muted: var(--muted);'), 'cost-muted must be defined on body/body.dark');
  assert.ok(tokens.includes('--switch-off-disabled:'), 'disabled switch track must have an explicit contrast token');
});

test('Fluid controls enforce unified dialog segmented thumbs, reduced motion, select error ring, borderless badges, and critical damping', () => {
  const tabs = read('ui/src/vendor/fluid/components/tabs.tsx');
  assert.ok(!tabs.includes('surfaceClasses(indicatorLevel)'), 'TabsList must not fall back to heavy surface-6/8 shadows inside dialogs');
  assert.ok(tabs.includes('MotionConfigContext'), 'TabsList must honor in-app reducedMotion from MotionConfigContext');
  assert.ok(tabs.includes('count?: string | number'), 'TabItem must support quiet trailing count badges for Kit Segmented');
  const badge = read('ui/src/vendor/fluid/components/badge.tsx');
  assert.ok(!badge.includes('boxShadow:'), 'solid Badge must stay borderless without boxy inset ring outlines');
  assert.ok(badge.includes('--badge-warn-bg') && badge.includes('--badge-warn-text'), 'amber Badge must consume dedicated borderless warning tokens');
  const select = read('ui/src/vendor/fluid/components/select.tsx');
  assert.ok(select.includes('ring-destructive'), 'borderless SelectTrigger must render error feedback via ring-destructive');
  const springs = read('ui/src/vendor/fluid/lib/springs.ts');
  const moderateBlock = springs.match(/moderate:\s*\{[^}]+\}/)?.[0] || '';
  assert.ok(/bounce:\s*0\b/.test(moderateBlock), 'spring.moderate must stay critically damped (bounce: 0) per Apple HIG spec');
});

test('Shell and layout styles prevent shadow clipping, perimeter borders, wispy quota weights, broken CSS vars, and motion=off leaks', () => {
  const shell = read('ui/src/theme/shell.css');
  const layout = read('ui/src/theme/app-layout.css');
  assert.ok(!shell.includes('--text-callout'), 'undefined --text-callout must not be referenced in shell.css');
  assert.ok(!shell.includes('inset 0 0 0 1px var(--panel-edge)'), 'main .panel-frame must stay borderless without boxy perimeter line');
  assert.ok(shell.includes('isolation: isolate;'), 'integrated-titlebar main must isolate its stacking context so internal z-10 controls never pierce .summary-panel');
  assert.ok(shell.includes("body[data-motion='off'] .sidebar-resizer::after"), 'sidebar-resizer::after must be outside :is() under motion=off');
  assert.ok(shell.includes("body[data-motion='off'] *"), 'shell.css must globally disable CSS transitions under body[data-motion=off]');
  assert.ok(shell.includes('[data-widget-bg]'), '[data-widget-bg] motion=off rule must live in unscoped shell.css');
  const quotaFilterBlock = layout.match(/#quota \.quota-cards-bar \.range-tabs \{[^}]+\}/)?.[0] || '';
  assert.ok(!quotaFilterBlock.includes('background: var(--soft)'), '#quotaFilter .range-tabs must inherit --ff-track instead of forcing --soft');
  const quotaCardBlock = layout.match(/#quotaCards \.quota-card \{[^}]+\}/)?.[0] || '';
  assert.ok(!quotaCardBlock.includes('contain: paint'), '#quotaCards .quota-card must use overflow: clip instead of shadow-clipping contain: paint');
  const figureBlock = layout.match(/\.quota-figure \{[^}]+\}/)?.[0] || '';
  assert.ok(!/font-weight:\s*300\b/.test(figureBlock), '.quota-figure must not use wispy font-weight: 300');
});

test('Widget SVG charts measure native width and quota bars render continuous rounded pills', () => {
  const widgets = read('ui/src/kit/widgets.tsx');
  assert.ok(!widgets.includes('preserveAspectRatio="none"'), 'widgets.tsx must not stretch SVGs with preserveAspectRatio="none"');
  assert.ok(widgets.includes('ff-quota-bar') && !widgets.includes('Array.from({ length: count }'), 'WidgetCells must render a sleek continuous rounded pill bar rather than chunky vertical ticks');
  const storageTab = read('ui/src/pages/projects/storage-tab.tsx');
  assert.ok(!storageTab.includes('pj-storage-tabs'), 'Projects storage-tab must reuse @ui/kit Segmented with spring motion');
});

test('Mini-window theme, unified Kit exports, and canonical UI standard doc stay synchronized', () => {
  const miniEntry = read('ui/src/theme/mini-entry.css');
  assert.ok(miniEntry.includes('font-weight: 440'), 'mini-entry.css must match base weight 440');
  assert.ok(miniEntry.includes('font-synthesis-weight: none'), 'mini-entry.css must disable faux bold synthesis');
  assert.ok(miniEntry.includes('-webkit-font-smoothing: auto'), 'mini-entry.css must keep ClearType light rendering');
  assert.ok(miniEntry.includes(':where(.dark [data-ui-root], .dark [data-ui-portal])'), 'mini-entry.css must enable antialiased dark rendering');
  assert.ok(miniEntry.includes('--track: var(--ff-track);') && miniEntry.includes('--thumb: var(--ff-thumb);'), 'mini-entry.css must map unified segmented track/thumb tokens');
  assert.ok(miniEntry.includes('--text-display--letter-spacing: var(--tracking-display)'), 'mini-entry.css must map optical tracking tokens');
  assert.ok(miniEntry.includes('[role="dialog"]') && miniEntry.includes('--track: var(--ff-track);'), 'mini-entry.css must rebind dialog segmented tokens');

  const miniCss = read('ui/src/theme/mini.css');
  assert.ok(miniCss.includes('font-weight: 440') && miniCss.includes('-webkit-font-smoothing: auto'), 'mini.css must use crisp Windows ClearType base typography');
  assert.ok(!miniCss.includes('optimizeLegibility'), 'mini.css must not force text-rendering: optimizeLegibility');
  assert.ok(!miniCss.includes('.mini-status-pill'), 'mini.css must not retain removed .mini-status-pill badge');
  assert.ok(!miniCss.includes('border: 1px solid var(--panel-edge)'), '.mini-panel must remain borderless');
  assert.ok(miniCss.includes('--mini-seg-track: var(--ff-track);') && miniCss.includes('--mini-seg-thumb: var(--ff-thumb);'), 'mini.css segmented controls must consume unified --ff-track/--ff-thumb tokens');
  assert.ok(miniCss.includes('body[data-motion="off"] *'), 'mini.css must disable all transitions under body[data-motion="off"]');

  const surfaces = read('ui/src/kit/surfaces.tsx');
  assert.ok(surfaces.includes('column.align === "right" ? "text-right tabular-nums" : ""'), 'DataTable must align both header and body cells for right-aligned columns');
  const controls = read('ui/src/kit/controls.tsx');
  assert.ok(controls.includes('error?: string') && controls.includes('error={error}'), 'Kit Select must forward error state to SelectTrigger');

  const uiDoc = read('docs/UI-SYSTEM.md');
  assert.ok(uiDoc.includes('tests/m1/ui-design-guard.test.js') && uiDoc.includes('tests/m1/desktop-polish-guard.test.js'), 'docs/UI-SYSTEM.md must reference active UI guard tests');
});

test('Mini chrome edge hygiene, summary drawer scroll, right-rail agent rings, and Projects polish stay guarded', () => {
  const trayCard = read('src-tauri/src/tray_card.rs');
  assert.ok(trayCard.includes('WM_NCCALCSIZE') && trayCard.includes('WM_ERASEBKGND') && trayCard.includes('SetForegroundWindow') && trayCard.includes('pub fn dismiss_if_unpinned'), 'tray_card.rs must strip non-client frame via WM_NCCALCSIZE, paint WM_ERASEBKGND, and call SetForegroundWindow + dismiss_if_unpinned for reliable blur auto-hide');
  const readerRs = read('src-tauri/src/reader.rs');
  assert.ok(readerRs.includes('dismiss_if_unpinned'), 'reader.rs must dismiss unpinned mini window when main window regains focus');
  assert.ok(!trayCard.includes('non_client_frame') && !trayCard.includes('outer_rect_for_inner'), 'tray_card.rs must stay unified fixed-size without non-client outer_rect compensation');
  const miniIndex = read('ui/src/pages/mini/index.tsx');
  assert.ok(!miniIndex.includes('WidgetsDrawer') && !miniIndex.includes('MiniDrawerPanel'), 'mini window must stay single-column fixed size without removed widgets drawer');
  const miniQuota = read('ui/src/pages/mini/quota-tab.tsx');
  assert.ok(miniQuota.includes('CreditBalanceRowView'), 'mini quota-tab must render credit/balance agents cleanly without progress bars');
  const shellCss = read('ui/src/theme/shell.css');
  const shellExtras = read('ui/src/shell-extras.tsx');
  assert.ok(!shellCss.includes('.right-rail-popover'), 'abrupt right-rail focus popover must stay removed');
  assert.ok(shellCss.includes('.right-rail-credit-btn') && shellCss.includes('.right-rail-credit-popover'), 'right-rail must render top overview ring with credit/balance popover');
  assert.ok(shellCss.includes('.right-rail-rings') && shellCss.includes('.right-rail-ring-arc-inner'), 'right-rail must style single and concentric double agent quota rings');
  assert.ok(!shellCss.includes('.right-rail-ring-badge') && !shellExtras.includes('right-rail-ring-badge'), 'multi-account rings MUST NOT overlay corner badges onto quota progress arcs (show account details in hover tooltip only)');
  assert.ok(shellCss.includes('.summary-panel-scroll') && shellCss.includes('min-height: 0;') && shellCss.includes('max-height: inherit;'), 'summary-panel-scroll must inherit max-height and scroll cleanly to prevent bottom button clipping');
  const openWith = read('ui/src/kit/open-with.tsx');
  assert.ok(!openWith.includes('variant="secondary"'), 'OpenWithMenu split trigger must use ghost surface inside unified .ff-open-with-split pill');
  assert.ok(!openWith.includes('ff-open-with-sep') && !openWith.includes('border-l') && !openWith.includes('border-r'), 'OpenWithMenu MUST NOT draw any crude vertical divider inside the split pill');
  const projectsCss = read('ui/src/theme/projects.css');
  const openWithBlock = projectsCss.match(/\.ff-open-with-split\s*\{[^}]+\}/)?.[0] || '';
  assert.ok(!projectsCss.includes('.ff-open-with-sep'), 'projects.css MUST NOT define .ff-open-with-sep vertical divider');
  assert.ok(!openWithBlock.includes('inset 0 0 0 1px') && !openWithBlock.includes('border:'), '.ff-open-with-split MUST stay borderless without outer inset outline (match Fetch button surface)');
  assert.ok(projectsCss.includes('.pj-doc-toc::before') && !projectsCss.includes('@keyframes pj-pop-in'), 'Projects TOC must use feathered hairline separator and delegate switcher motion to Kit UI');
  assert.ok(shellCss.includes('--shell-glide: 240ms cubic-bezier(0.22, 1, 0.36, 1);'), 'shell-glide CSS clock must match 240ms shellGlide WAAPI timing');
  assert.ok(!shellCss.includes('will-change: right'), 'docked summary-panel must animate GPU transform, never layout right with permanent will-change');
  assert.ok(!shellCss.includes('transition: right var(--shell-glide)'), 'docked summary-panel must transition transform, not layout right');
  assert.ok(shellCss.includes('.integrated-titlebar.summary-docked:not(.session-reading):not(.projects-workbench):not(.shell-gliding) .panel-frame'), 'docked .panel-frame rules must yield to .shell-gliding union box');
  const appTsx = read('ui/src/app.tsx');
  assert.ok(appTsx.includes('useState<Partial<Record<ViewName, boolean>>>({})') && appTsx.includes('if (state.ready && !mountedViews[state.view])'), 'lazy mountedViews must wait for state.ready so StatsPage is never eagerly mounted at startup');
  assert.ok(appTsx.includes('if (state.ready) startPricing();') && appTsx.includes('<PricingOverlay />'), 'App must initialize startPricing and mount lazy PricingOverlay on state.ready so uiPricingEditor works before visiting Settings');
});
