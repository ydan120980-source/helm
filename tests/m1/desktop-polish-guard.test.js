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
  assert.ok(/:root:has\(body\.dark\)[^}]*--bg:\s*#08080a;/.test(tokens), 'dark root html must inherit obsidian dark --bg to prevent white resize flash');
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
  assert.ok(!miniEntry.includes('./widgets.css'), 'mini-entry.css must not import removed widgets.css');

  const miniCss = read('ui/src/theme/mini.css');
  assert.ok(miniCss.includes('font-weight: 440') && miniCss.includes('-webkit-font-smoothing: auto'), 'mini.css must use crisp Windows ClearType base typography');
  assert.ok(!miniCss.includes('optimizeLegibility'), 'mini.css must not force text-rendering: optimizeLegibility');
  assert.ok(!miniCss.includes('.mini-status-pill'), 'mini.css must not retain removed .mini-status-pill badge');
  assert.ok(!miniCss.includes('border: 1px solid var(--panel-edge)'), '.mini-panel must remain borderless');
  assert.ok(!/\.mini-frame\s+\[role="tablist"\]/.test(miniCss), 'mini.css must scope [role="tablist"] to segmented wrappers so .mini-agent-bar never gets grey track padding');
  assert.ok(miniCss.includes('aspect-ratio: 1 / 1;'), 'mini.css heatmap cells must enforce true 1:1 square aspect ratio');
  assert.ok(miniCss.includes('--mini-seg-track: var(--ff-track);') && miniCss.includes('--mini-seg-thumb: var(--ff-thumb);'), 'mini.css segmented controls must consume unified --ff-track/--ff-thumb tokens');
  assert.ok(miniCss.includes('body[data-motion="off"] *'), 'mini.css must disable all transitions under body[data-motion="off"]');
  assert.ok(miniCss.includes('.mini-scroll {\n  scrollbar-width: none;'), 'mini.css .mini-scroll must hide native Windows arrow scrollbars');
  assert.ok(miniCss.includes('background: var(--category-input);') && !miniCss.includes('var(--input)'), 'mini.css composition bar must use --category-input (never shadowed form border --input)');
  assert.ok(!miniCss.includes('will-change: transform;'), 'mini.css must not keep idle will-change: transform layers on static chart bars');
  const fluidCss = read('ui/src/theme/fluid-helpers.css');
  assert.ok(!/\.kit-bar-active\s*\{[^}]*transition:/.test(fluidCss), '.kit-bar-active must not override .kit-column-bar transition shorthand');
  const miniCacheRs = read('src-tauri/src/mini_cache.rs');
  assert.ok(miniCacheRs.includes('"records": b.records'), 'mini_cache.rs daily projection must emit records count for 7d/30d mini stats');
  const readerRsBg = read('src-tauri/src/reader.rs');
  const windowShellRs = read('src-tauri/src/window_shell.rs');
  assert.ok(readerRsBg.includes('.background_color(crate::tray_card::theme_background('), 'reader.rs must set obsidian/light native background_color on main window creation');
  assert.ok(windowShellRs.includes('set_background_color(Some(crate::tray_card::theme_background('), 'window_shell.rs must sync native background_color on theme switch');
  const reqLogs = read('ui/src/pages/stats/request-logs.tsx');
  assert.ok(reqLogs.includes('min-w-0 items-center justify-end gap-1 overflow-hidden'), 'request-logs cost cell must clip safely within its column without colliding with speed column');
  assert.ok(
    reqLogs.includes('request-logs-grid px-2 pb-2') && reqLogs.includes('request-logs-speed justify-end text-right'),
    'request-logs header row must share px-2 horizontal padding with data rows and right-align the flex 速度 / 耗时 header'
  );
  const shellCssReq = read('ui/src/theme/shell.css');
  assert.ok(shellCssReq.includes('minmax(136px, 1.15fr)') && shellCssReq.includes('justify-content: flex-end;'), 'request-logs-grid must reserve >=136px for cost range and right-align .request-logs-speed flex column');
  const fluidTaskCss = read('ui/src/theme/fluid-helpers.css');
  const tokensCssTask = read('design/desktop-reference/tokens.css');
  assert.ok(
    tokensCssTask.includes('--task-heat-0:') &&
      fluidTaskCss.includes('.ff-tour-card') &&
      fluidTaskCss.includes('color: var(--muted-foreground);') &&
      !fluidTaskCss.includes('var(--muted)') &&
      !tokensCssTask.includes('#6d5bd0') &&
      !tokensCssTask.includes('#8b82d6') &&
      !tokensCssTask.includes('#9b6dff'),
    'TaskStageCard and ProductTour tokens must stay monochrome/calm-blue without AI purple tints or shadowed --muted foregrounds'
  );

  const miniShell = read('ui/src/kit/mini-shell.tsx');
  assert.ok(!miniShell.includes('offset.jump('), 'MiniOdometerDigit must never jump on cleanup (preserve Apple interruptible spring physics)');
  assert.ok(miniShell.includes('if (isPinnedActive)') && miniShell.includes('left: 0'), 'MiniAgentPillBar must reset horizontal scroll cleanly when returning to pinned overview/stats tabs');
  assert.ok(miniShell.includes('export function MiniCompositionBar') && miniShell.includes('export function MiniStackedBars'), 'mini-shell.tsx must export MiniCompositionBar and MiniStackedBars for mini stats tab');
  const miniMain = read('ui/src/mini-main.tsx');
  assert.ok(miniMain.includes('agentusage.motion.v1'), 'mini-main.tsx must sync Helm in-app motion preference into mini window');

  const surfaces = read('ui/src/kit/surfaces.tsx');
  assert.ok(surfaces.includes('column.align === "right" ? "text-right tabular-nums" : ""'), 'DataTable must align both header and body cells for right-aligned columns');
  assert.ok(surfaces.includes('surface?: "card" | "plain"') && surfaces.includes('ff-plain-divider'), 'Card must support plain surface for Usage Hero while preserving default card surface');
  const usageOverview = read('ui/src/pages/usage/overview.tsx');
  assert.ok(usageOverview.includes('data-usage-hero-cache-hit') && usageOverview.includes('<Card surface="plain">') && usageOverview.includes('<section data-usage-today>\n      <Card>'), 'Usage Hero must be borderless with inline cacheHit + cost CTA while Today preserves its Card');
  for (const guardedPage of [
    'ui/src/pages/quota/details.tsx',
    'ui/src/pages/usage/activity.tsx',
    'ui/src/pages/usage/trend.tsx',
    'ui/src/pages/cost/hero.tsx',
    'ui/src/pages/cost/table.tsx',
    'ui/src/pages/stats/request-logs.tsx',
    'ui/src/pages/sessions/index.tsx',
    'ui/src/pages/sources/index.tsx',
    'ui/src/pages/settings/general.tsx',
  ]) {
    assert.ok(!read(guardedPage).includes('surface="plain"'), `${guardedPage} must preserve its original Card layout`);
  }
  const usageActivity = read('ui/src/pages/usage/activity.tsx');
  assert.ok(usageActivity.includes('<h2 className="text-title font-semibold text-foreground">{"Token 活动"}</h2>') && !usageActivity.includes('{"每天"}'), 'Token 活动 must use unified single-row header without redundant 每天 subtitle');
  const heatmapTsx = read('ui/src/kit/charts/heatmap.tsx');
  assert.ok(heatmapTsx.includes('data-heat-edge-fade') && heatmapTsx.includes('stopOpacity="0.16"'), 'Calendar Heatmap must feather left edge cleanly via SVG mask');
  const barChartTsx = read('ui/src/kit/charts/bar-chart.tsx');
  assert.ok(barChartTsx.includes('isRefinedDaily') && !barChartTsx.includes('data-day-today') && barChartTsx.includes('data-mark={item.mark}'), 'Usage 30-day strip and 7-day summary bars must share refined rounded-top dailyBarPath with luminance ramp and zero clunky double-outline today box');
  assert.ok(!barChartTsx.includes('const dimmed =') && barChartTsx.includes('data-daily-slot') && barChartTsx.includes('kit-daily-bar'), 'Refined daily 30d/7d bar charts must avoid AI-like sibling dimming, filter glow, and ghost vertical sticks; use quiet single-slot wash and crisp tonal focus');
  assert.ok(usageOverview.includes('data-usage-strip-readout') && !usageOverview.includes('tooltip={key => hero.bars'), 'Usage 30-day bar chart must update header readout inline on hover without popping a header-covering tooltip');
  const summaryTsx = read('ui/src/pages/summary/index.tsx');
  assert.ok(summaryTsx.includes('data-summary-days-readout') && !summaryTsx.includes('tooltip={key => bars.find'), 'Summary 7-day bar chart must update header title inline on hover without covering the header or metric segmented control');
  const appShellTs = read('ui/src/app-shell.ts');
  assert.ok(
    !appShellTs.includes('!viewChanged && geometryChanged') &&
      appShellTs.includes('const geometryChanged = prev !== null && (sidebarChanged || dockChanged);') &&
      appShellTs.includes('glideShellTransition(beforeRect, sidebarChanged, { viewChanged, afterGeom: nextGeom })') &&
      !appShellTs.includes('uiMotion?.indicators()'),
    'Switching to/from Projects or Settings must trigger GPU shell glide with { viewChanged, afterGeom } and zero synchronous uiMotion.indicators() forced reflow'
  );
  const shellTransitionTs = read('ui/src/kit/shell-transition.ts');
  assert.ok(
    shellTransitionTs.includes('computeShellRect') &&
      shellTransitionTs.includes('frameStyle.setProperty("--glide-top"') &&
      !shellTransitionTs.includes('root.setProperty("--glide-top"') &&
      shellTransitionTs.includes('sidebar-collapsing') &&
      shellTransitionTs.includes('sidebar-expanding') &&
      shellTransitionTs.includes('clipPath: `inset(0px ${clipStart}px 0px 0px)`') &&
      !shellTransitionTs.includes('width: `${startW}px`') &&
      shellTransitionTs.includes('fill: "forwards"') &&
      shellTransitionTs.includes('transitioning = !viewChanged;') &&
      shellTransitionTs.includes('const shiftX = viewChanged ? 0 : dxLeft;'),
    'shell-transition.ts must scope --glide-* to #panelFrame (never documentElement), compute rects via O(1) computeShellRect, animate .topbar via pure GPU clipPath, keep incoming view-switched pages anchored (shiftX=0), and never defer chart ResizeObservers across view switches'
  );
  const shellCssCheck = read('ui/src/theme/shell.css');
  assert.ok(shellCssCheck.includes('.ff-plain-divider-bottom::after') && shellCssCheck.includes('linear-gradient(90deg, transparent'), 'Usage Hero bottom divider must use feathered gradient, never crude solid lines');
  assert.ok(
    shellCssCheck.includes('.sidebar-collapsed:not(.sidebar-collapsing) .topbar .sidebar-workspace { display: none; }') &&
      shellCssCheck.includes("body[data-motion='full'].integrated-titlebar.sidebar-expanding .topbar nav button .nav-label") &&
      !shellCssCheck.includes("body[data-motion='full']:not(.sidebar-collapsed):not(.sidebar-resizing) .topbar nav button .nav-label"),
    'shell.css must hide collapsed .sidebar-workspace immediately when glide ends and scope sidebar-label-in strictly to .sidebar-expanding to prevent double-replay flash'
  );
  const appNavTsx = read('ui/src/app-navigation.tsx');
  assert.ok(appNavTsx.includes('window.addEventListener("ui-shell-layout", schedule)'), 'SelectionIndicator must re-measure via ResizeObserver and scheduled ui-shell-layout without forcing synchronous layout');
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
  assert.ok(miniIndex.includes('MiniAgentPillBar') && miniIndex.includes('AgentCockpit'), 'mini window must render Scheme A1 Agent pill switcher and single-agent cockpit');
  const miniQuota = read('ui/src/pages/mini/quota-tab.tsx');
  assert.ok(miniQuota.includes('CreditBalanceRowView'), 'mini quota-tab must render credit/balance agents cleanly without progress bars');
  const miniCockpit = read('ui/src/pages/mini/agent-cockpit.tsx');
  assert.ok(miniCockpit.includes('MiniQuotaBar') && miniCockpit.includes('MiniCostBars') && miniCockpit.includes('MiniActivityHeatmap'), 'single-agent cockpit must delegate all motion bars and heatmap to @ui/kit');
  const miniCss = read('ui/src/theme/mini.css');
  assert.ok(miniCss.includes('mask-image: linear-gradient(90deg') && miniCss.includes('--mini-quota-ok'), 'mini.css must enforce left-feathered activity heatmap and restrained quota color tokens');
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
  assert.ok(appTsx.includes('state.ready ? { [state.view]: true } : {}') && appTsx.includes('state.ready && mountedStats') && appTsx.includes('if (scrolledRef.current && scrollRef.current)'), 'App must gate visitedViews and StatsPage behind state.ready so cold quota boot never eagerly mounts StatsPage, keep visited views warm, and guard SummaryAside scrollTop reset with scrolledRef');
  assert.ok(appTsx.includes('if (state.ready) startPricing();') && appTsx.includes('<PricingOverlay />'), 'App must initialize startPricing and mount lazy PricingOverlay on state.ready so uiPricingEditor works before visiting Settings');

  // High-FPS motion guards: forbid layout-thrashing width animations, 365-cell CPU SVG sweeps, and sidebar localeCompare sorts
  const widgetsTsx = read('ui/src/kit/widgets.tsx');
  assert.ok(!widgetsTsx.includes('animate={{ width:') && widgetsTsx.includes('animate={{ x: shiftPct }}'), 'WidgetCells must animate GPU translate3d x instead of layout-thrashing CSS width');
  const dataDisplayTsx = read('ui/src/kit/data-display.tsx');
  assert.ok(!dataDisplayTsx.includes('initial={{ width: 0 }}') && dataDisplayTsx.includes('animate={{ scaleX: 1 }}'), 'Meter must animate GPU scaleX instead of layout-thrashing CSS width');
  const fluidHelpersCss = read('ui/src/theme/fluid-helpers.css');
  assert.ok(fluidHelpersCss.includes('[data-heat-sweep] .kit-heat-cell') && fluidHelpersCss.includes('animation-delay: calc(var(--c, 0) * 5ms)'), 'Heatmap entry/range toggle must animate the original column-by-column left-to-right wave sweep');
  assert.ok(!shellExtras.includes('.localeCompare(a.end)'), 'SidebarWorkspace must use O(N) plain string comparison instead of O(N log N) localeCompare sorting');
  const appNavTsx = read('ui/src/app-navigation.tsx');
  assert.ok(!appNavTsx.includes('<motion.span') && appNavTsx.includes('translate3d('), 'SelectionIndicator must run on GPU CSS transform instead of per-frame JS style mutations');
  assert.ok(shellCss.includes('main > section[hidden]') && shellCss.includes('contain: strict'), 'Hidden top-level sections must enforce strict containment to skip style invalidation across inactive pages');
  const chartsCommonTsx = read('ui/src/kit/charts/common.tsx');
  assert.ok(!chartsCommonTsx.includes('root.getBoundingClientRect()'), 'usePlot must rely on IntersectionObserver instead of synchronous root.getBoundingClientRect() forced reflow');
  const stackBarTsx = read('ui/src/kit/charts/stack-bar.tsx');
  assert.ok(!stackBarTsx.includes('root.current.getBoundingClientRect()'), 'StackBar must rely on ResizeObserver instead of synchronous getBoundingClientRect() forced reflow');
  const usageIndexTsx = read('ui/src/pages/usage/index.tsx');
  const costIndexTsx = read('ui/src/pages/cost/index.tsx');
  assert.ok(!usageIndexTsx.includes('ReactActivity') && !costIndexTsx.includes('ReactActivity'), 'UsagePage and CostPage must stay warm inside CSS-contained hidden panes without ReactActivity effect teardown/remount flashes');
  const heatmapCheck = read('ui/src/kit/charts/heatmap.tsx');
  const fluidCssCheck = read('ui/src/theme/fluid-helpers.css');
  assert.ok(heatmapCheck.includes('["--c" as string]') && heatmapCheck.includes('key={dataKey ?? "heatmap"}') && fluidCssCheck.includes('[data-heat-sweep] .kit-heat-cell'), 'Heatmap must preserve original per-column left-to-right wave sweep on dataKey toggles (e.g. 最近一年 <-> 2026 年)');
  const extControlsTsx = read('ui/src/kit/extended-controls.tsx');
  assert.ok(extControlsTsx.includes('chosen.offsetWidth === 0 && chosen.offsetHeight === 0'), 'AgentFilter must ignore 0x0 hidden ResizeObserver boxes so revisiting a page never collapses or re-springs the active pill');
  // Round-1 review-loop-frontend guards (R1-01..R1-10)
  assert.ok(shellCss.includes('@media (max-width: 800px)') && shellCss.includes('box-shadow: inset 0 -1px 0 var(--hairline)'), 'Narrow <=800px .topbar must keep opaque var(--bg) surface and hairline edge');
  assert.ok(shellCss.includes('.sidebar-collapsed:not(.sidebar-collapsing) .topbar nav .nav-caption { height: 18px;') && shellCss.includes('.sidebar-collapsed:not(.sidebar-collapsing) .topbar nav button { justify-content: flex-start; padding: 6px 14px; }'), 'Collapsed 60px rail must preserve 18px nav-caption slot (0px vertical jump) and 14px optical icon centering');
  const shellTransCheck = read('ui/src/kit/shell-transition.ts');
  assert.ok(shellTransCheck.includes('cachedSidebarDefault') && shellTransCheck.includes('function readSidebarWidth()'), 'shell-transition.ts must resolve default --sidebar-width lazily only when no inline custom drag width is active');
  const gitTabCheck = read('ui/src/pages/projects/git-tab.tsx');
  assert.ok(gitTabCheck.includes('loadedDiffRef.current?.git === git') && gitTabCheck.includes('setFileDiffLoading(false)'), 'GitTab diff cache must key on git snapshot identity so Refresh updates diffs even with unchanged changes.length');
  const sourcesPageCheck = read('ui/src/pages/sources/index.tsx');
  assert.ok(sourcesPageCheck.includes('dirtyRef.current.connections = true'), 'SourcesPage must retain background connection/catalog invalidations while hidden and reload dirty slices on return');
  const insightsUiJs = read('design/desktop-reference/insights-ui.js');
  assert.ok(insightsUiJs.includes('markBackgroundStale') && insightsUiJs.includes('projectsDirty'), 'insights-ui.js must mark projects/sources dirty on background updates and reload fresh slices on revisit');
  const sessionsPageCheck = read('ui/src/pages/sessions/index.tsx');
  assert.ok(!sessionsPageCheck.includes('<ViewContent active>') && sessionsPageCheck.includes('<ViewContent active={active}>'), 'SessionsPage must pass active={active} to ViewContent so SettledContext settles on leave');
  const agentMarkCheck = read('ui/src/kit/agent-mark.tsx');
  assert.ok(agentMarkCheck.includes('object-contain'), 'AgentMark must apply object-contain so non-square vendor SVGs never stretch');
  const pkgPs1 = read('scripts/m1/package-tauri-release-windows.ps1');
  assert.ok(pkgPs1.includes('Low Mandatory Level') && pkgPs1.includes('RELEASE_DELIVERY_LOW_INTEGRITY'), 'package-tauri-release-windows.ps1 must fail fast if delivered NSIS installer inherits Low Mandatory Level');

  // Release-gate guards: prevent regressions caught in review-loop-release Round 1
  const markdownTsx = read('ui/src/kit/markdown.tsx');
  assert.ok(markdownTsx.includes('portalRoot()') && !markdownTsx.includes('document.body'), 'Markdown lightbox MUST mount into portalRoot() so native @scope utilities apply');
  const tokensCss = read('design/desktop-reference/tokens.css');
  assert.ok(tokensCss.includes('body[data-scroll-locked]') && tokensCss.includes('margin-right: 0 !important'), 'tokens.css must neutralize react-remove-scroll margin-right when scrollbar-gutter: stable is active');
  const fieldTsx = read('ui/src/kit/field.tsx');
  assert.ok(fieldTsx.includes('"aria-describedby": ariaDescribedBy') && fieldTsx.includes('mergedDescribedBy'), 'Field.Control must merge custom aria-describedby with ctx.errorId instead of overwriting');
  const projectWsJs = read('src/m1/project-workspace.js');
  assert.ok(!projectWsJs.includes('for-each-ref\', \'--sort=-committerdate\', \'--format=%(refname)%x1f') && projectWsJs.includes('SAFE_GIT_PREFIX'), 'Electron project-workspace.js must use literal \\x1f for for-each-ref and enforce SAFE_GIT_PREFIX on git calls');
  const govTabTsx = read('ui/src/pages/projects/governance-tab.tsx');
  assert.equal((govTabTsx.match(/data-gov-trusted/g) || []).length, 1, 'governance-tab.tsx must render Workspace Trust badge in header only (never duplicated in history toolbar)');
  assert.ok(
    tokensCss.includes('.quota-segments .quota-fill i')
    && tokensCss.includes('[data-widget-cells]')
    && tokensCss.includes('[data-widget-shares]')
    && tokensCss.includes('[data-meter-segment]')
    && tokensCss.includes('.pj-lang-seg')
    && tokensCss.includes('.mini-qbar-fill'),
    'tokens.css forced-colors must keep Quota card segments, WidgetCells, WidgetShares, Meter, lang & mini-window bars visible'
  );

  // Desktop polish & video-defect regression guards (2026-12-14)
  const windowShellCheck = read('src-tauri/src/window_shell.rs');
  assert.ok(
    !windowShellCheck.includes('client.bottom = client.bottom.saturating_sub(top_inset)')
    && windowShellCheck.includes('WM_ERASEBKGND')
    && windowShellCheck.includes('DWMWA_BORDER_COLOR'),
    'window_shell.rs must not shrink client.bottom in WM_NCCALCSIZE (prevents dark bottom white line) and must sync WM_ERASEBKGND + DWMWA_BORDER_COLOR'
  );
  assert.ok(
    !shellCss.includes('main > section,\n[data-stats-pane] {\n  contain: layout'),
    'Visible main > section must not set contain: layout (traps position: fixed drag overlays and tooltips inside <section>)'
  );
  const appLayoutCss = read('ui/src/theme/app-layout.css');
  assert.ok(
    appLayoutCss.includes('user-select: none;')
    && appLayoutCss.includes('input, textarea, [contenteditable="true"]'),
    'app-layout.css must disable page text selection globally while keeping inputs editable'
  );
  const sortableTsx = read('ui/src/kit/sortable.tsx');
  const quotaGridJs = read('design/desktop-reference/quota-card-grid.js');
  assert.ok(
    sortableTsx.includes('createPortal(') && sortableTsx.includes('ForceSettled')
    && quotaGridJs.includes('quota-drag-portal') && quotaGridJs.includes('not([data-sort-placeholder])'),
    'Sortable and quota-card-grid must portal lifted cards to document.body, suppress remount flashes, and exclude placeholders from neighbor FLIP springs'
  );
  const tabsTsx = read('ui/src/vendor/fluid/components/tabs.tsx');
  assert.ok(
    tabsTsx.includes('inline-flex flex-col align-middle'),
    'TabsPrimitive.Root must use inline-flex flex-col so inline-flex TabsList has zero baseline descender vertical offset'
  );
  const miniShellCheck = read('ui/src/kit/mini-shell.tsx');
  const miniCssCheck = read('ui/src/theme/mini.css');
  assert.ok(
    !miniShellCheck.includes('data-dimmed') && !miniCssCheck.includes('data-dimmed'),
    'Mini trend and cost bar charts must highlight hovered bars without dimming sibling bars'
  );
  const motionCheck = read('ui/src/design/motion.ts');
  const summaryCheck = read('ui/src/pages/summary/index.tsx');
  assert.ok(
    motionCheck.includes('export const pageTransition')
    && shellTransCheck.includes('export function playSurfaceReveal')
    && summaryCheck.includes('data-summary-pane={bucket}'),
    'Main views and right summary panel must use GPU playSurfaceReveal transitions from design/motion.ts without retaining hidden summary DOM panes'
  );

  // Round-1 review-loop-frontend regression guards (2026-12-15: R1-01..R1-09)
  assert.ok(
    miniShellCheck.includes('mini-eye-portal-tip')
    && miniShellCheck.includes('createPortal(')
    && miniShellCheck.includes('[data-mini-account-card]')
    && miniCssCheck.includes('.mini-eye-portal-tip')
    && !miniCssCheck.includes('.mini-eye-toggle::after'),
    'MiniEyeToggle tooltip must render in a viewport/account-card-clamped document.body portal instead of clipped ::after'
  );
  assert.ok(
    miniIndex.includes('data-fade-top') && miniIndex.includes('data-fade-bottom')
    && miniCssCheck.includes('.mini-body.mini-scroll[data-fade-top="true"]')
    && !miniCssCheck.includes('animation-timeline: scroll()'),
    'Mini .mini-body scroll fades must be driven by real scrollTop/scrollHeight state so non-scrollable tabs never clip the top header'
  );
  const miniFormatCheck = read('ui/src/pages/mini/format.ts');
  assert.ok(
    miniFormatCheck.includes('export function pickAccountPercentRows')
    && miniCockpit.includes('pickAccountPercentRows(')
    && miniQuota.includes('pickAccountPercentRows('),
    'Mini overview and agent cockpit must share pickAccountPercentRows so stale duplicate windows never leak into either tab'
  );
  assert.ok(
    quotaGridJs.includes("window.addEventListener('ui-view-leave', cancelActiveDrag)")
    && quotaGridJs.includes("window.addEventListener('blur', cancelActiveDrag)")
    && quotaGridJs.includes('initialKeys: [...initialKeys]')
    && quotaGridJs.includes('drag || landing ||'),
    'quota-card-grid.js must restore initialKeys on Escape/cancel, guard pointerdown during landing, and abort portalled drags on view-leave/blur/hidden'
  );
  assert.ok(
    sortableTsx.includes('window.addEventListener("ui-view-leave", onAbort)')
    && sortableTsx.includes('window.addEventListener("blur", onAbort)')
    && !sortableTsx.includes('data-sort-placeholder=""\n              role="listitem"\n              layout={full}'),
    'Sortable must abort portalled drags on view-leave/blur/hidden and render a static non-layout placeholder so drop measurement is never poisoned'
  );
  assert.ok(
    summaryCheck.includes('function StatsSummary({ active = true }: { active?: boolean })')
    && summaryCheck.includes('enabled: active && Boolean(bridge)')
    && summaryCheck.includes('<Page active />'),
    'PageSummary mounts only the active summary pane and StatsSummary gates pricingCoverage/requestLogs IPC fetches by active'
  );
  assert.ok(
    windowShellCheck.includes('0x00e7_e5e5') && !windowShellCheck.includes('0x00e2_e2e5')
    && trayCard.includes('0x00e7_e5e5') && !trayCard.includes('0x00e2_e2e5'),
    'Win32 DWM light border_color COLORREF must match tokens.css --line #e5e5e7 (0x00e7_e5e5 in 0x00BBGGRR)'
  );

  // Round-1 review-loop-frontend guards (2026-12-21: R1-01..R1-09)
  const productTourTsx = read('ui/src/kit/product-tour.tsx');
  const helmTourTsx = read('ui/src/pages/tour/helm-tour.tsx');
  const quotaModelJs = read('design/desktop-reference/quota-model.js');
  const demoPricingTs = read('ui/src/pages/settings/pricing/demo-pricing.ts');
  assert.ok(
    productTourTsx.includes('x: pos.left, y: pos.top')
    && !productTourTsx.includes('left: pos.left, top: pos.top')
    && productTourTsx.includes('isVerticalRail')
    && helmTourTsx.includes('window.sessionsHost?.read(null)')
    && helmTourTsx.includes('代码检查')
    && !helmTourTsx.includes('切到「治理」和「存储」'),
    'ProductTour must animate GPU x/y (not layout left/top), highlight vertical rails full-height, exit Session Reader on Step 6, and use live Projects tab names'
  );
  assert.ok(
    shellCss.includes('.right-rail-credit-btn.is-busy svg')
    && shellCss.includes('.right-rail-hub-refresh-spin svg')
    && !shellCss.includes('.right-rail-pop-ctrl'),
    'Right-rail busy icons must honor reduced/off/prefers-reduced-motion rules with zero obsolete .right-rail-pop-ctrl selectors'
  );
  assert.ok(
    quotaGridJs.includes('document.elementFromPoint(event.clientX, event.clientY)')
    && !quotaGridJs.includes('void placeholder.offsetWidth')
    && quotaGridJs.includes('const title = entry.detail || entry.label;')
    && quotaModelJs.includes('period !== prefix')
    && sortableTsx.includes('layout={full ? "position" : false}')
    && sortableTsx.includes('committedOrder.length === items.length')
    && appLayoutCss.includes('--drag-radius: var(--panel-radius)')
    && appLayoutCss.includes('.quota-subrow-top')
    && !demoPricingTs.includes('origin: "catalog"'),
    'Drag interruptibility, zero-reflow WAAPI slot pulse, 16px widget drag radius, 2-column quota telemetry tiles, named Qoder tickets, and localized demo pricing origins must stay guarded'
  );

  // Phase P1 300Hz zero-drop scroll & GPU/idle hygiene guards
  const windowedListTsx = read('ui/src/kit/windowed-list.tsx');
  const readerTsx = read('ui/src/pages/sessions/reader.tsx');
  const codeTokensTs = read('ui/src/kit/code-tokens.ts');
  const foldListTsx = read('ui/src/kit/fold-list.tsx');
  const lineChartTsx = read('ui/src/kit/charts/line-chart.tsx');
  const previewJs = read('design/desktop-reference/preview.js');
  const surfacesTsx = read('ui/src/kit/surfaces.tsx');
  assert.ok(
    windowedListTsx.includes('startTransition(')
    && windowedListTsx.includes('FLING_SPEED_PX_PER_MS')
    && readerTsx.includes('createReaderActiveStore')
    && readerTsx.includes('useSyncExternalStore')
    && !readerTsx.includes('question.getBoundingClientRect()')
    && !surfacesTsx.includes('<motion.nav')
    && surfacesTsx.includes('OUTLINE_FOLLOW_MS')
    && fluidHelpersCss.includes('.ff-reader-outline { height: 100%; overflow-y: auto; contain: layout style; }')
    && markdownTsx.includes('MD_LRU_MAX')
    && codeTokensTs.includes('TOKEN_LRU_MAX')
    && foldListTsx.includes('VirtualizedFoldRows')
    && lineChartTsx.includes('lineChartViewportEpoch')
    && chartsCommonTsx.includes('const tipActive = Boolean(tip)')
    && !shellCss.includes('blur(24px)')
    && !fluidHelpersCss.includes('blur(28px)')
    && shellCss.includes('content-visibility: auto')
    && fluidHelpersCss.includes('.ff-fold-row')
    && previewJs.includes('stopCalendarTimer')
    && quotaGridJs.includes('stopQuotaTimer'),
    'Phase P1 scroll pipeline (ReaderActiveStore, startTransition WindowedList, bounded Markdown/code LRU, VirtualizedFoldRows, shared LineChart viewport epoch, conditional WindowTooltip listeners, <=16px blur cap, content-visibility rows, visibility-aware timers) must stay guarded'
  );

  // Phase P2 idle LRU view eviction & transient cache trimming guards
  const costPageJs = read('design/desktop-reference/cost-page.js');
  const sessionsHostJs = read('design/desktop-reference/sessions-host.js');
  assert.ok(
    appTsx.includes('IDLE_VIEW_EVICT_MS')
    && appTsx.includes('HIDDEN_PARK_MS')
    && appTsx.includes('clearMarkdownCache()')
    && appTsx.includes('clearCodeTokenCache()')
    && previewJs.includes('trimMemory()')
    && costPageJs.includes('trimMemory:')
    && sessionsHostJs.includes('function trimMemory()')
    && sourcesPageCheck.includes('delete window.agentSetupUi;'),
    'Phase P2 idle LRU view eviction, hidden-window parking, and transient cache trimMemory hooks must stay guarded'
  );

  // Phase P3 Rust transcript pre-screen, SIMD in-place scratch, parallel sweep & zero-alloc ASCII search guards
  const transcriptLinesRs = read('crates/usage-engine/src/transcript_lines.rs');
  const transcriptRs = read('crates/usage-engine/src/transcript.rs');
  const transcriptSweepRs = read('crates/usage-engine/src/transcript_sweep.rs');
  const sessionsModelJs = read('design/desktop-reference/sessions-model.js');
  assert.ok(
    transcriptLinesRs.includes('PREFILTER_SCRATCH')
    && transcriptLinesRs.includes('make_ascii_lowercase()')
    && transcriptLinesRs.includes('memchr::memmem::Finder::new')
    && transcriptLinesRs.includes('self.offset = self.offset.saturating_add(read as u64)')
    && transcriptRs.includes('Two-phase streaming byte pre-screen')
    && transcriptRs.includes('if text.is_ascii()')
    && transcriptSweepRs.includes('std::thread::scope')
    && transcriptSweepRs.includes('roots_by_format')
    && readerTsx.includes('rootMargin: "-32px 0px 0px 0px"')
    && readerTsx.includes('if (landing.current || !visible.current.size) return;')
    && readerTsx.includes('mountObserver = new MutationObserver')
    && readerTsx.includes('useEffect(() => () => {\n    clearMarkdownCache();')
    && windowedListTsx.includes('flush(!fastScrolling)')
    && windowedListTsx.includes('if (deferred && settleTimer === undefined) armSettle();')
    && foldListTsx.includes('data-fold-virtual="true"')
    && foldListTsx.includes('const renderedRows: FoldRow[] = []')
    && fluidHelpersCss.includes('body:not([data-motion="full"]) .ff-reader-strip { transform: none; }')
    && sessionsHostJs.includes('bridge?.sessionSummary&&!visible()')
    && sessionsModelJs.includes('Number.isFinite(session.totals.priced)')
    && !sourcesPageCheck.includes('delete window.agentSetupUi; delete window.agentSetupUi;'),
    'Phase P3 Rust zero-alloc thread-local SIMD prefilter, offset coherence, single-pool parallel sweep, and Round-1/2 release fixes must stay guarded'
  );

  // Acceptance Wave 1-3 regression guards (2026-12-22: real-machine feedback & full-app audit)
  const taskStageTsx = read('ui/src/kit/task-stage-card.tsx');
  const miniCacheCheck = read('src-tauri/src/mini_cache.rs');
  const priceSyncRs = read('src-tauri/src/price_sync.rs');
  const githubHostRs = read('src-tauri/src/github_host.rs');
  const updateHostRs = read('src-tauri/src/update_host.rs');
  const govHostRs = read('src-tauri/src/governance_host.rs');
  const boardStateRs = read('crates/project-workspace/src/board_state.rs');
  const projectsIdxTsx = read('ui/src/pages/projects/index.tsx');
  const actionBoardTsx = read('ui/src/pages/projects/action-board.tsx');
  const shellExtrasTsx = read('ui/src/shell-extras.tsx');
  const costChartsTsx = read('ui/src/pages/cost/charts.tsx');
  const pricingSecTsx = read('ui/src/pages/settings/pricing/section.tsx');
  const appNavCheck = read('ui/src/app-navigation.tsx');
  assert.ok(
    trayCard.includes('WM_NCHITTEST')
    && trayCard.includes('.resizable(true)')
    && miniCacheCheck.includes('PrivateWorkingSetSize')
    && priceSyncRs.includes('stale_targets')
    && githubHostRs.includes('GH_PROMPT_DISABLED')
    && githubHostRs.includes('repositories_error')
    && updateHostRs.includes('Status::Verifying')
    && govHostRs.includes('"governance:progress"')
    && govHostRs.includes('"governance:done"')
    && boardStateRs.includes('WorktreePrimaryStatus::Idle'),
    'Wave 1 Rust core fixes (borderless tray popup, resident working-set memory, graceful price sync carry-forward, gh CLI timeout & separated sync/repo errors, verifying update stage, live governance events, idle board filtering) must stay guarded'
  );
  assert.ok(
    taskStageTsx.includes('LANE_DETOUR_X')
    && taskStageTsx.includes('export function AgentStageTimeline')
    && !taskStageTsx.includes('function ElasticSpine')
    && summaryCheck.includes('item.tokens / todayTokens')
    && quotaModelJs.includes('providerOrdinals')
    && shellExtrasTsx.includes('fullWidth')
    && costChartsTsx.includes('variant="grid"')
    && costChartsTsx.includes('min-h-7')
    && pricingSecTsx.includes('data-pricing-stale-targets')
    && projectsIdxTsx.includes('onGovernanceProgress')
    && govTabTsx.includes('data-gov-live-bar')
    && actionBoardTsx.includes('data-board-idle-bar')
    && sourcesPageCheck.includes('toggleRowSynced')
    && sourcesPageCheck.includes('items-start')
    && shellCss.includes('padding-inline: 2px;')
    && appNavCheck.includes('<Segmented'),
    'Wave 2-3 frontend fixes (AffectUI AgentStageTimeline + heat progress, normalized Today StackBar, canonical multi-account ordinals, Kit Segmented in Right Rail & QuotaFilter, zero-jump Cost monthly card, pricing stale-target banner, live governance progress, synced 2-col Sources expansion, unclipped collapsed H mark) must stay guarded'
  );

  // Wave 4-5 acceptance regression guards (crisp inline SVG logos, AffectUI TaskStageCard, Cost hero decision cards, interactive right drawers, models.dev SHA-256 sync & total-only floor)
  const agentSvgDir = path.join(ROOT, 'design/desktop-reference/assets/agents');
  const badSvgs = fs.readdirSync(agentSvgDir).filter(name => name.endsWith('.svg')).filter(name => {
    const text = fs.readFileSync(path.join(agentSvgDir, name), 'utf8');
    return text.includes('width="1em"') || text.includes('height="1em"') || text.includes('<feGaussianBlur');
  });
  assert.deepEqual(badSvgs, [], `Agent SVGs must not use 1em sizing or feGaussianBlur: ${badSvgs.join(', ')}`);
  const agentMarksDesign = read('ui/src/design/agent-marks.tsx');
  assert.ok(
    agentMarksDesign.includes('export const INLINE_AGENTS')
    && agentMarksDesign.includes('function escAttr')
    && agentMarkCheck.includes('__helmAgentMarkHtml')
    && agentMarkCheck.includes('function escAttr')
    && !agentMarkCheck.includes('`agents/${agent}`')
    && quotaGridJs.includes('__helmAgentMarkHtml')
    && fluidHelpersCss.includes(':where(.dark) img.ff-mark-mono')
    && !fluidHelpersCss.includes(':where(.dark) .ff-mark-mono'),
    'Primary vector agent marks must render crisp inline SVG, escape all HTML attributes, fall back to ui/layout-grid, and avoid dark-mode filter rasterization on inline SVGs'
  );
  assert.ok(
    taskStageTsx.includes('export function AgentHeatProgress')
    && taskStageTsx.includes('export function AgentConcentricSpinner')
    && taskStageTsx.includes('export function AgentAvatarStack')
    && taskStageTsx.includes('export function AgentShimmerText')
    && taskStageTsx.includes('export function AgentSubagentConnector')
    && taskStageTsx.includes('function DotMatrixCanvas')
    && taskStageTsx.includes('data-curved={node.x !== next.x ? "true" : undefined}')
    && taskStageTsx.includes('data-stage-retry')
    && fluidHelpersCss.includes('.ff-agent-heat-fill')
    && fluidHelpersCss.includes('.ff-agent-matrix-well')
    && fluidHelpersCss.includes('.ff-session-subagent-pill')
    && fluidHelpersCss.includes('body.window-hidden')
    && fluidHelpersCss.includes('ff-agent-shimmer-sweep')
    && fluidHelpersCss.includes('ff-agent-spin'),
    'TaskStageCard and Agent runtime UI must provide AffectUI heat progress, left morphing dot-matrix, GPU concentric spinner, Bézier S-detour branch, retry badge, shimmer text, avatar stack, Sessions subagent connector, and window-hidden animation pause'
  );
  const controlsGuard = read('ui/src/kit/controls.tsx');
  const sessionsHostGuard = read('design/desktop-reference/sessions-host.js');
  const quotaDetailsGuard = read('ui/src/pages/quota/details.tsx');
  const storageTabGuard = read('ui/src/pages/projects/storage-tab.tsx');
  const projectsIdxGuard = read('ui/src/pages/projects/index.tsx');
  const projectsCssGuard = read('ui/src/theme/projects.css');
  const tokensCssGuard = read('design/desktop-reference/tokens.css');
  const govDoctorGuard = read('crates/helm-governance/src/doctor.rs');
  const govAdaptersGuard = read('crates/helm-governance/src/adapters.rs');
  assert.ok(
    controlsGuard.includes('min-h-9 w-full min-w-0 shrink-0')
    && fluidHelpersCss.includes('[data-summary-card] > *')
    && sessionsHostGuard.includes('listRange:')
    && !sessionsHostGuard.includes('if(version!==epoch&&visible())void load()')
    && summaryCheck.includes('sessionsHost.holdAll()')
    && tokensCssGuard.includes("--mono-font: 'Geist Mono', 'Noto Sans SC'")
    && !projectsIdxGuard.includes('pj-nav-tail shrink-0 font-mono')
    && storageTabGuard.includes('pj-storage-caches-panel')
    && projectsCssGuard.includes('flex: 1 1 280px;')
    && !govDoctorGuard.includes('package_has_dep(&pkg, "playwright")')
    && govAdaptersGuard.includes('CARGO_PROFILE_TEST_DEBUG')
    && govAdaptersGuard.includes('fn extract_failure_headline')
    && quotaDetailsGuard.includes('placement="right"')
    && quotaDetailsGuard.includes('packIdenticalEntries')
    && quotaDetailsGuard.includes('cleanResourceMeta'),
    'Wave-5 fixes must guard non-crushed SearchField, sessions listRange/holdAll, unified Noto Sans SC mono fallback, storage cache panel, full-height log sheet, governance doctor/adapters, and rebuilt QuotaDetails sheet'
  );
  const costModelJs = read('design/desktop-reference/cost-model.js');
  const costHeroTsx = read('ui/src/pages/cost/hero.tsx');
  assert.ok(
    costModelJs.includes('burn,topModel,peak')
    && costHeroTsx.includes('burn ? burn.figure : facts.perDay')
    && costHeroTsx.includes('burn?.label')
    && costHeroTsx.includes('topModel')
    && costHeroTsx.includes('peak'),
    'Cost page right-side Hero cards must expose burn pace (without leaking prior-range daily average), top spending model, and peak day/hour decision facts'
  );
  assert.ok(
    summaryCheck.includes('data-stats-lens="usage"')
    && summaryCheck.includes('data-stats-lens="cost"')
    && summaryCheck.includes('data-stats-lens="logs"')
    && summaryCheck.includes('data-projects-summary-tiles')
    && summaryCheck.includes('data-sessions-summary-tiles')
    && summaryCheck.includes('data-sources-summary-tiles')
    && summaryCheck.includes('useSessionsHost(active)')
    && summaryCheck.includes('window.settingsUi?.openSection("pricing")')
    && !summaryCheck.includes('+ " tok"'),
    'Right summary drawers must switch content meaningfully across Stats tabs, reactively track SessionsHost, unify Token units, and expose interactive tiles/lists on Projects, Sessions, and Sources'
  );
  const publicCatalogRs = read('crates/quota-engine/src/public_catalog.rs');
  const pricingRs = read('crates/usage-engine/src/pricing.rs');
  const pricingJs = read('src/m1/pricing.js');
  assert.ok(
    priceSyncRs.includes('runtime_catalog::hash(&merged["models"])')
    && priceSyncRs.includes('install_candidate_in_directory')
    && publicCatalogRs.includes('builder.no_proxy()')
    && pricingRs.includes('pub total_tokens: Option<f64>')
    && pricingJs.includes('const tok = record.totalTokens;'),
    'Pricing sync must recompute catalog sha256 on carry-forward + fall back direct on proxy failure, and total-only lower bound must stay aligned between Rust and JS'
  );
});
