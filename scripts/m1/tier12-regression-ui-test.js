'use strict';
/* global document, getComputedStyle */
// End-to-end real Chromium regression guard for Tier 1 (GPU shell glide, scroll-safe rounded clip,
// interruptible toggle, docked summary GPU transform, immediate BarChart hydration, motion modes)
// and Tier 2 (true lazy startup mount, global uiPricingEditor before Settings, hidden host freeze &
// re-activation revision snap, standalone mini-window render).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');
const { pack } = require('../../src/m1/snapshot-codec');
const { selectSnapshot } = require('../../src/m1/local-snapshot');

const ROOT = path.resolve(__dirname, '../..');
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
};

function startServer() {
  const server = http.createServer((req, res) => {
    const clean = (req.url || '/').split('?')[0];
    const safe = path.normalize(clean).replace(/^(\.\.[/\\])+/, '');
    const file = path.join(ROOT, safe);
    if (!file.startsWith(ROOT) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
      res.writeHead(404);
      res.end('Not found');
      return;
    }
    const ext = path.extname(file).toLowerCase();
    res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream' });
    fs.createReadStream(file).pipe(res);
  });
  return new Promise(resolve => {
    server.listen(0, '127.0.0.1', () => {
      resolve({ server, base: `http://127.0.0.1:${server.address().port}` });
    });
  });
}

async function launchBrowser() {
  for (const opts of [{ channel: 'msedge' }, { channel: 'chrome' }, {}]) {
    try { return await chromium.launch(opts); } catch { /* Try next installed browser. */ }
  }
  throw new Error('No Chromium/Edge/Chrome browser available');
}

function localDateStr(offsetDays = 0) {
  const dt = new Date(Date.now() - offsetDays * 86400000);
  const y = dt.getFullYear();
  const m = String(dt.getMonth() + 1).padStart(2, '0');
  const d = String(dt.getDate()).padStart(2, '0');
  return `${y}-${m}-${d}`;
}

function buildPackedFixture() {
  const today = localDateStr(0);
  const daily = [];
  for (let i = 0; i < 14; i++) {
    const d = localDateStr(i);
    daily.push({
      date: d,
      agent: 'codex',
      entry: 'cli',
      provider: 'openai',
      model: 'gpt-4.1',
      totalTokens: 12000 + i * 500,
      records: 4,
      pricedTokens: 12000 + i * 500,
      inputUncached: 8000,
      output: 4000 + i * 500,
      cacheRead: 0,
      cacheWrite: 0,
      reasoning: 0,
      estimatedCostUsd: 0.08 + i * 0.01,
      estimatedCostUpperUsd: 0.08 + i * 0.01,
      cacheSavingsUsd: 0,
    });
  }
  const raw = {
    schemaVersion: 'UsageSnapshotV1',
    sequence: 1,
    today,
    collectedAt: new Date().toISOString(),
    daily,
    hourly: [{ ...daily[0], hour: 10 }],
    sources: [{ agent: 'codex', status: 'ok', observedRecords: 56, errors: [], lastSuccess: new Date().toISOString() }],
  };
  return pack(selectSnapshot(raw));
}

(async () => {
  const { server, base } = await startServer();
  const browser = await launchBrowser();
  const errors = [];
  try {
    const packedSnapshot = buildPackedFixture();
    const ctx = await browser.newContext({ viewport: { width: 1440, height: 960 } });
    const page = await ctx.newPage();
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    page.on('pageerror', err => errors.push('pageerror: ' + err.message));
    page.on('console', msg => { if (msg.type() === 'error') errors.push('console: ' + msg.text()); });

    await page.addInitScript(packed => {
      window.localStorage.setItem('agentusage.summary.v1', 'closed');
      window.localStorage.setItem('agentusage.motion.v1', 'full');
      window.localStorage.removeItem('agentusage.sidebar.v1');
      const localToday = (() => {
        const dt = new Date();
        return `${dt.getFullYear()}-${String(dt.getMonth() + 1).padStart(2, '0')}-${String(dt.getDate()).padStart(2, '0')}`;
      })();
      let sessionCount = 1;
      let sourceStatusCount = 56;
      window.__bumpMockBackends = () => {
        sessionCount += 1;
        sourceStatusCount += 44;
      };
      const emptyUnsub = () => () => {};
      window.windowBridge = Object.freeze({
        integratedTitlebar: true,
        state: async () => ({ focused: true, maximized: false }),
        theme: async () => {},
        menu: async () => {},
        onState: emptyUnsub,
        onCommand: emptyUnsub,
      });
      window.usageTransport = Object.freeze({
        get: async rev => ({
          snapshotRevision: 1,
          snapshotPacked: rev === 1 ? null : packed,
          checkedAt: new Date().toISOString(),
          enabled: true,
          refreshIntervalMs: 30000,
          subscriptions: {},
          collecting: false,
          error: null,
          diagnostic: null,
          audit: null,
        }),
        refresh: async rev => window.usageTransport.get(rev),
        onUpdate: emptyUnsub,
        onInstallUpdate: emptyUnsub,
        setPreferences: async () => window.usageTransport.get(null),
        pricing: async () => ({
          observed: [{ key: 'openai/gpt-4.1', provider: 'openai', model: 'gpt-4.1', totalTokens: 180000, records: 56, unpricedTokens: 0 }],
          models: [{ provider: 'openai', model: 'gpt-4.1', source: 'catalog', rates: { inputUncached: 2, output: 8, cacheRead: 0.5, cacheWrite: 0 } }],
          billing: { autoSync: true, defaults: {}, mappings: {} },
          suggestions: {},
        }),
        pricingCoverage: async () => null,
        probePrice: async () => ({ matchedRecords: 56, matchedTokens: 180000, estimatedCostUsd: 1.2 }),
        tryPrice: async () => ({ manual: false, results: [] }),
        pricePlan: async () => ({ before: { pricedTokens: 180000, totalTokens: 180000, lower: 1.2 }, after: { pricedTokens: 180000, totalTokens: 180000, lower: 1.2 }, matched: [], undecided: [], mappings: {}, fallback: null }),
        sessions: async () => ({
          schemaVersion: 'SessionListV1',
          sessions: Array.from({ length: sessionCount }, (_, idx) => ({
            key: 'codex:s-' + idx,
            id: 's-' + idx,
            agent: 'codex',
            title: 'Session #' + (idx + 1),
            project: 'helm',
            cwd: '/mock/helm',
            models: ['gpt-4.1'],
            start: new Date(Date.now() - 3600000).toISOString(),
            end: new Date().toISOString(),
            days: [{ date: localToday, totalTokens: 12000, inputUncached: 8000, output: 4000, cacheRead: 0, cacheWrite: 0, estimatedCostUsd: 0.08, estimatedCostUpperUsd: 0.08, pricedTokens: 12000 }],
          })),
        }),
        sessionLabels: async () => ({}),
        sources: async () => ({
          sources: [{ agent: 'codex', enabled: true, installed: true, files: 2, latest: new Date().toISOString(), paths: [{ path: '/mock/codex', display: '/mock/codex', origin: 'default', state: 'ok', exists: true, kind: 'dir', files: 2, issues: [] }] }],
          unsupported: [],
          statuses: [{ agent: 'codex', status: 'ok', observedRecords: sourceStatusCount, errors: [], lastSuccess: new Date().toISOString() }],
          checkedAt: new Date().toISOString(),
        }),
        installers: async () => ({ revision: '1', blocked: false, rows: [] }),
        connections: async () => ({ rows: [] }),
        config: async () => ({ selections: {}, busy: false }),
        agents: async () => ({ inventory: null, records: [] }),
        insights: async () => ({ schemaVersion: 'WorkbenchV1', period: 'all', items: [], budgets: [], projects: [] }),
        requestLogs: async () => ({ rows: [], total: 0, page: 1, pageSize: 50 }),
        subscriptions: async () => ({}),
      });
    }, packedSnapshot);

    await page.goto(base + '/design/desktop-reference/index.html', { waitUntil: 'networkidle' });
    await page.waitForSelector('#quota[data-motion-surface="page"]:not([hidden])');
    await page.waitForTimeout(260);

    // 1. [P0-2] Cold-boot on quota MUST NOT eagerly mount Stats, Projects, Sessions, Sources, or Settings.
    const coldMounts = await page.evaluate(() => ({
      view: window.appShell?.get()?.view,
      stats: document.querySelectorAll('[data-stats-page]').length,
      projects: document.querySelectorAll('[data-projects-page]').length,
      sessions: document.querySelectorAll('[data-sessions-page]').length,
      sources: document.querySelectorAll('[data-sources-page]').length,
      settings: document.querySelectorAll('[data-settings-page]').length,
      proxies: {
        pricing: typeof window.uiPricingEditor?.open,
        settings: typeof window.settingsUi?.openSection,
        sources: typeof window.sourcesUi?.focus,
        cost: typeof window.costUi?.locate,
        costPage: typeof window.costPage?.state,
        usage: typeof window.usageUi?.locate,
      },
    }));
    assert.equal(coldMounts.view, 'quota', 'Cold boot must land on quota');
    assert.equal(coldMounts.stats, 0, '[P0-2] StatsPage must stay lazily unmounted on cold quota boot');
    assert.equal(coldMounts.projects, 0, 'ProjectsPage must stay lazily unmounted on cold quota boot');
    assert.equal(coldMounts.sessions, 0, 'SessionsPage must stay lazily unmounted on cold quota boot');
    assert.equal(coldMounts.sources, 0, 'SourcesPage must stay lazily unmounted on cold quota boot');
    assert.equal(coldMounts.settings, 0, 'SettingsPage must stay lazily unmounted on cold quota boot');
    assert.deepEqual(coldMounts.proxies, {
      pricing: 'function',
      settings: 'function',
      sources: 'function',
      cost: 'function',
      costPage: 'function',
      usage: 'function',
    }, '[P0-1] All global UI proxies and uiPricingEditor must be available immediately at startup');

    // 2. [P0-1] Before visiting Settings, switch to Stats -> Cost and open pricing editor directly.
    await page.evaluate(() => { window.appShell.navigate('cost'); });
    await page.waitForSelector('[data-stats-page][data-stats-tab="cost"]');
    await page.waitForTimeout(160);
    assert.equal(await page.locator('[data-settings-page]').count(), 0, 'SettingsPage still unmounted when visiting Cost');
    await page.evaluate(() => window.uiPricingEditor.open('openai/gpt-4.1'));
    await page.waitForSelector('[data-ui-portal] [role="dialog"]', { timeout: 3000 });
    assert.equal(await page.locator('[data-ui-portal] [role="dialog"]').count(), 1, '[P0-1] uiPricingEditor.open must open sheet before SettingsPage ever mounts');
    await page.keyboard.press('Escape');
    await page.locator('[data-ui-portal] [role="dialog"]').waitFor({ state: 'detached', timeout: 3000 });

    // 2b. [P0-1] source-card.tsx:12 sequence: openSection('pricing') followed by rAF uiPricingEditor.open
    // while SettingsPage is still unmounted must NOT be cancelled by ui-view-change.
    await page.evaluate(() => {
      window.settingsUi.openSection('pricing');
      window.requestAnimationFrame(() => { void window.uiPricingEditor.open('openai/gpt-4.1'); });
    });
    await page.waitForSelector('[data-ui-portal] [role="dialog"]', { timeout: 3000 });
    assert.equal(await page.locator('[data-ui-portal] [role="dialog"]').count(), 1, '[P0-1] openSection + rAF openEditor must not race-cancel');
    await page.keyboard.press('Escape');
    await page.locator('[data-ui-portal] [role="dialog"]').waitFor({ state: 'detached', timeout: 3000 });

    // 3. [P0-3][P1-2][P1-3][P2-1] Scroll down on Stats -> Usage, then open docked Summary:
    // verify union #panelFrame (no double-clip), GPU transform 240ms on .summary-panel,
    // rounded viewport-aligned clip on #main while scrolled, and immediate BarChart hydration.
    await page.evaluate(() => { window.appShell.navigate('usage'); });
    await page.waitForSelector('[data-stats-page][data-stats-tab="usage"]');
    await page.waitForTimeout(200);
    await page.evaluate(() => {
      document.getElementById('main').style.minHeight = '2600px';
      window.scrollTo(0, 400);
    });
    await page.waitForTimeout(60);
    const midDock = await page.evaluate(() => new Promise(resolve => {
      const frame = document.getElementById('panelFrame');
      const beforeRight = Math.round(frame.getBoundingClientRect().right);
      document.getElementById('windowSummary').click();
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
        const main = document.getElementById('main');
        const summary = document.getElementById('summaryPanel');
        const sCs = getComputedStyle(summary);
        const mainAnims = main.getAnimations();
        const mainClip = getComputedStyle(main).clipPath;
        const summaryBars = summary.querySelectorAll('[data-chart="bar"] path, [data-chart="bar"] rect').length;
        resolve({
          beforeRight,
          gliding: document.body.classList.contains('shell-gliding'),
          frameRight: Math.round(frame.getBoundingClientRect().right),
          summaryTransitionProp: sCs.transitionProperty,
          summaryTransitionDur: sCs.transitionDuration,
          mainAnimCount: mainAnims.length,
          mainClip,
          summaryBars,
        });
      }));
    }));
    assert.equal(midDock.gliding, true, 'Docked summary open must activate GPU shell-gliding');
    assert.ok(Math.abs(midDock.frameRight - midDock.beforeRight) <= 1, `[P0-3] #panelFrame must stay at union right (${midDock.beforeRight}), got ${midDock.frameRight}`);
    assert.ok(midDock.summaryTransitionProp.includes('transform') && !midDock.summaryTransitionProp.includes('right'), `[P1-2] Docked summary must transition transform, got: ${midDock.summaryTransitionProp}`);
    assert.ok(midDock.summaryTransitionDur.startsWith('0.24s'), `[P1-2] Docked summary duration must align with 240ms shellGlide, got: ${midDock.summaryTransitionDur}`);
    assert.ok(midDock.mainAnimCount >= 1 && midDock.mainClip.includes('round 16px'), `[P1-3] Scrolled #main must keep viewport-aligned round 16px clip during glide, got: ${midDock.mainClip}`);
    assert.ok(midDock.summaryBars > 0, `[P2-1] Newly mounted summary BarChart must hydrate immediately during glide, got ${midDock.summaryBars} shapes`);

    // Close summary and verify idle zero will-change + clean unmount after 260ms.
    await page.waitForTimeout(260);
    await page.locator('#windowSummary').click();
    await page.waitForTimeout(320);
    const afterCloseSummary = await page.evaluate(() => ({
      willChange: getComputedStyle(document.getElementById('summaryPanel')).willChange,
      summaryRootChildren: document.querySelector('#summaryPanel [data-page-root="widgets"]')?.children.length ?? -1,
    }));
    assert.equal(afterCloseSummary.willChange, 'auto', '[P1-2] Closed summary panel must not pin idle will-change');
    assert.equal(afterCloseSummary.summaryRootChildren, 0, 'Closed summary panel must unmount inner Summary after exit');

    // 4. [P1-1] Rapid mid-flight double-toggle interrupt of sidebar must smoothly animate back (not skip!).
    await page.locator('#windowSidebar').click(); // collapse
    await page.waitForTimeout(320);
    const interruptState = await page.evaluate(() => new Promise(resolve => {
      const btn = document.getElementById('windowSidebar');
      btn.click(); // start expand
      setTimeout(() => {
        btn.click(); // interrupt mid-flight (~65ms) and reverse back to collapse
        window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
          resolve({
            gliding: document.body.classList.contains('shell-gliding'),
            mainAnims: document.getElementById('main').getAnimations().length,
            frameAnims: document.getElementById('panelFrame').getAnimations().length,
          });
        }));
      }, 65);
    }));
    assert.equal(interruptState.gliding, true, '[P1-1] Mid-flight reverse toggle must keep shell-gliding active');
    assert.ok(interruptState.mainAnims >= 1 && interruptState.frameAnims >= 1, `[P1-1] Mid-flight reverse toggle must animate smoothly instead of skipping (main=${interruptState.mainAnims}, frame=${interruptState.frameAnims})`);
    await page.waitForTimeout(300);

    // 5. [P1-4] Hidden sessions & sources pages must keep tracking revisions and snap on re-activation.
    await page.evaluate(() => { window.appShell.navigate('sessions'); });
    await page.waitForSelector('[data-sessions-page]');
    await page.waitForTimeout(160);
    await page.evaluate(() => { window.appShell.navigate('quota'); });
    await page.waitForTimeout(120);
    await page.evaluate(async () => {
      window.__bumpMockBackends();
      await window.sessionsHost.load('all');
      window.dispatchEvent(new Event('sessions-change'));
    });
    await page.waitForTimeout(80);
    await page.evaluate(() => { window.appShell.navigate('sessions'); });
    await page.waitForTimeout(160);
    const sessionsAfterReactivate = await page.evaluate(() => document.querySelector('[data-sessions-page]')?.textContent || '');
    assert.ok(sessionsAfterReactivate.includes('Session #2'), '[P1-4] Re-activating SessionsPage must render updates received while hidden');

    // 6. [P1-2] Motion=off unmounts summary immediately with zero glide.
    await page.evaluate(() => { document.body.dataset.motion = 'off'; });
    await page.locator('#windowSummary').click();
    await page.waitForTimeout(60);
    await page.locator('#windowSummary').click();
    await page.waitForTimeout(30);
    const offChildren = await page.evaluate(() => document.querySelector('#summaryPanel [data-page-root="widgets"]')?.children.length ?? -1);
    assert.equal(offChildren, 0, '[P1-2] data-motion=off must unmount closed summary immediately');

    // 6b. Smooth sidebar collapse/expand on Projects view switch + restrained inline hover on 30d/7d daily bars.
    await page.evaluate(() => { document.body.dataset.motion = 'full'; });
    await page.locator('#windowSidebar').click(); // expand sidebar back
    await page.waitForTimeout(300);
    await page.evaluate(() => { window.appShell.navigate('usage'); });
    await page.waitForSelector('[data-usage-strip] [data-chart-key]');
    await page.locator('#windowSummary').click(); // open docked summary for 7d bar check + full projects glide
    await page.waitForTimeout(320);

    const stripBefore = await page.evaluate(() => {
      const bars = [...document.querySelectorAll('[data-usage-strip] [data-bar-shape]')];
      const target = document.querySelectorAll('[data-usage-strip] [data-chart-key]')[5];
      return { beforeAlphas: bars.map(el => el.style.fillOpacity), targetKey: target.getAttribute('data-chart-key') };
    });
    await page.locator('[data-usage-strip] [data-chart-key]').nth(5).hover();
    await page.waitForTimeout(80);
    const stripAfter = await page.evaluate(({ beforeAlphas, targetKey }) => {
      const bars = [...document.querySelectorAll('[data-usage-strip] [data-bar-shape]')];
      const afterAlphas = bars.map(el => el.style.fillOpacity);
      const siblingUnchanged = beforeAlphas.every((v, idx) => idx === 5 || afterAlphas[idx] === v);
      const activeSlots = document.querySelectorAll('[data-usage-strip] [data-daily-slot][data-active="true"]').length;
      const rules = document.querySelectorAll('[data-usage-strip] [data-bar-rule]').length;
      const tip = document.querySelector('#kit-window-chart-tooltip');
      const readout = document.querySelector('[data-usage-strip-readout]')?.textContent || '';
      const activeBar = document.querySelector(`[data-usage-strip] [data-bar-key="${targetKey}"] [data-bar-shape]`);
      return { siblingUnchanged, activeSlots, rules, hasTip: Boolean(tip), readout, activeClass: activeBar?.getAttribute('class') || '' };
    }, stripBefore);
    assert.equal(stripAfter.siblingUnchanged, true, 'Hovering 30d bar must NOT dim sibling bars');
    assert.equal(stripAfter.activeSlots, 1, 'Hovering 30d bar must activate subtle single-slot wash');
    assert.equal(stripAfter.rules, 0, 'Refined 30d bar chart must NOT render floating vertical rule sticks');
    assert.equal(stripAfter.hasTip, false, 'Refined 30d bar chart must NOT pop a header-covering floating tooltip');
    assert.ok(!stripAfter.activeClass.includes('kit-bar-active'), 'Refined 30d bar chart must NOT apply filter glow class');
    assert.ok(stripAfter.readout.includes('月') && stripAfter.readout.includes('日'), `30d inline readout must show hovered date, got: ${stripAfter.readout}`);

    // Summary 7-day bar inline hover
    await page.locator('#summaryPanel [data-chart="bar"][data-height="days"] [data-chart-key]').nth(3).hover();
    await page.waitForTimeout(80);
    const daysAfter = await page.evaluate(() => ({
      readout: document.querySelector('[data-summary-days-readout]')?.textContent || '',
      hasTip: Boolean(document.querySelector('#kit-window-chart-tooltip')),
      rules: document.querySelectorAll('#summaryPanel [data-chart="bar"][data-height="days"] [data-bar-rule]').length,
    }));
    assert.ok(daysAfter.readout.includes('月') && daysAfter.readout.includes('日'), `7d inline readout must show hovered date, got: ${daysAfter.readout}`);
    assert.equal(daysAfter.hasTip, false, '7d bar chart must NOT cover header/segmented control with floating tooltip');
    assert.equal(daysAfter.rules, 0, '7d bar chart must NOT render floating vertical rule sticks');

    // Switching from stats -> projects must smoothly GPU-glide sidebar collapse while keeping #main anchored (zero horizontal shove/flash).
    const toProjects = await page.evaluate(() => new Promise(resolve => {
      const btn = document.querySelector('.topbar nav button[data-view="projects"]');
      btn.click();
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
        const topbar = document.querySelector('.topbar');
        const main = document.getElementById('main');
        const frame = document.getElementById('panelFrame');
        resolve({
          gliding: document.body.classList.contains('shell-gliding'),
          collapsing: document.body.classList.contains('sidebar-collapsing'),
          collapsed: document.body.classList.contains('sidebar-collapsed'),
          topbarAnims: topbar.getAnimations().length,
          mainAnims: main.getAnimations().length,
          mainTransform: getComputedStyle(main).transform,
          frameAnims: frame.getAnimations().length,
        });
      }));
    }));
    assert.equal(toProjects.gliding, true, 'Switching to Projects must activate GPU shell-gliding');
    assert.equal(toProjects.collapsing, true, 'Switching to Projects must activate sidebar-collapsing clip glide');
    assert.equal(toProjects.mainTransform, 'none', 'Switching to Projects must keep #main anchored without horizontal translate shove');
    assert.ok(toProjects.topbarAnims >= 1 && toProjects.mainAnims >= 1 && toProjects.frameAnims >= 1, `Switching to Projects must animate topbar/main/panelFrame smoothly (got ${JSON.stringify(toProjects)})`);
    await page.waitForTimeout(320);

    // Switching back projects -> stats must smoothly GPU-glide sidebar expand with #main anchored and zero post-glide label replay or chart width jump.
    const fromProjects = await page.evaluate(() => new Promise(resolve => {
      const btn = document.querySelector('.topbar nav button[data-view="stats"]');
      btn.click();
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
        const topbar = document.querySelector('.topbar');
        const main = document.getElementById('main');
        const svgMid = Math.round(document.querySelector('[data-usage-strip] svg')?.getBoundingClientRect().width || 0);
        const mid = {
          gliding: document.body.classList.contains('shell-gliding'),
          expanding: document.body.classList.contains('sidebar-expanding'),
          topbarAnims: topbar.getAnimations().length,
          mainTransform: getComputedStyle(main).transform,
          svgMid,
        };
        setTimeout(() => {
          const navLabel = document.querySelector('.topbar nav button[data-view="stats"] .nav-label');
          const svgAfter = Math.round(document.querySelector('[data-usage-strip] svg')?.getBoundingClientRect().width || 0);
          resolve({
            ...mid,
            settledGliding: document.body.classList.contains('shell-gliding'),
            settledLabelAnim: navLabel ? getComputedStyle(navLabel).animationName : null,
            settledLabelOpacity: navLabel ? Number(getComputedStyle(navLabel).opacity) : 0,
            svgAfter,
          });
        }, 320);
      }));
    }));
    assert.equal(fromProjects.gliding, true, 'Leaving Projects must activate GPU shell-gliding');
    assert.equal(fromProjects.expanding, true, 'Leaving Projects must activate sidebar-expanding clip unveil');
    assert.equal(fromProjects.mainTransform, 'none', 'Leaving Projects must keep #main anchored without shoving under expanding sidebar');
    assert.ok(fromProjects.topbarAnims >= 1, 'Leaving Projects must animate .topbar GPU clipPath smoothly');
    assert.equal(fromProjects.settledGliding, false, 'Shell glide must settle cleanly after leaving Projects');
    assert.equal(fromProjects.settledLabelAnim, 'none', 'Settled sidebar labels must not replay sidebar-label-in after glide ends');
    assert.equal(fromProjects.settledLabelOpacity, 1, 'Settled sidebar labels must remain fully visible');
    assert.ok(fromProjects.svgMid > 240 && fromProjects.svgMid === fromProjects.svgAfter, `Leaving Projects must render charts at final width immediately without 240ms deferred jump (mid=${fromProjects.svgMid}, after=${fromProjects.svgAfter})`);

    // 7. [P1-5] Standalone Scheme A1 mini-window render at fixed 520x560 (zero errors, zero broken images).
    const miniCtx = await browser.newContext({ viewport: { width: 520, height: 560 }, deviceScaleFactor: 2 });
    const miniPage = await miniCtx.newPage();
    miniPage.on('pageerror', err => errors.push('mini-pageerror: ' + err.message));
    miniPage.on('console', msg => { if (msg.type() === 'error') errors.push('mini-console: ' + msg.text()); });
    await miniPage.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=full', { waitUntil: 'networkidle' });
    await miniPage.waitForSelector('[data-mini-pill]');
    const miniAudit = await miniPage.evaluate(() => ({
      pills: document.querySelectorAll('[data-mini-pill]').length,
      brokenImgs: [...document.querySelectorAll('img')].filter(img => !img.complete || img.naturalWidth === 0).length,
      overflow: document.getElementById('card').scrollWidth - document.getElementById('card').clientWidth,
    }));
    assert.ok(miniAudit.pills >= 2, 'Mini window must render pinned and agent pill controls standalone');
    assert.equal(miniAudit.brokenImgs, 0, 'Mini window must have zero broken images');
    assert.ok(miniAudit.overflow <= 1, 'Mini window must not overflow horizontally at 520px');
    await miniCtx.close();

    assert.deepEqual(errors, [], 'Zero console/page errors across all Tier 1-2 regression checks: ' + errors.join('; '));
    console.log('PASS: Tier 1-2 real Chromium regression suite (8/8 groups passed, 0 errors)');
  } finally {
    await browser.close();
    server.close();
  }
})().catch(err => {
  console.error(err);
  process.exit(1);
});
