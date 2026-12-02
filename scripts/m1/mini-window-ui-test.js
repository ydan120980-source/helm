'use strict';
/* global document, getComputedStyle, requestAnimationFrame */
// Real-browser verification for Helm's redesigned Scheme 2 mini-window:
// - Strict two-layer surface model (Layer 1 --panel ground + Layer 2 --card surface, zero 3rd-layer card nesting)
// - Enterprise typography, tabular-nums, continuous superellipse(1.25) corners, light + dark contrast
// - Quota / Stats tab separation, Dock eye pinning (max 2 with smooth rotation), Disclosure expansion
// - Leftward expandable DIY widget drawer (reusing real @ui/kit 14 widgets, edit/resize/surface/add/remove)
// - Interruptible spring motion & reduced/off motion compliance
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');

const ROOT = path.resolve(__dirname, '../..');
const SCREENSHOT_DIR = process.env.MINI_SCREENSHOT_DIR || '';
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

async function settle(page, ms = 360) {
  await page.waitForTimeout(ms);
}

(async () => {
  const { server, base } = await startServer();
  const browser = await launchBrowser();
  const errors = [];
  const failedRequests = [];

  try {
    const ctx = await browser.newContext({ viewport: { width: 760, height: 820 }, deviceScaleFactor: 2 });
    const page = await ctx.newPage();
    page.on('pageerror', err => errors.push('pageerror: ' + err.message));
    page.on('console', msg => {
      if (msg.type() === 'error') errors.push('console: ' + msg.text());
    });
    page.on('response', res => {
      if (res.status() >= 400) failedRequests.push(res.status() + ' ' + res.url());
    });

    // 1. Light mode + Quota tab + two-layer geometry audit
    await page.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=full', { waitUntil: 'networkidle' });
    await page.evaluate(() => document.fonts.ready);
    await page.waitForSelector('[data-tray-row]');
    await settle(page);

    const lightAudit = await page.evaluate(() => {
      const card = document.getElementById('card');
      const bodyBg = getComputedStyle(document.body).backgroundColor;
      const frameBg = getComputedStyle(card).backgroundColor;
      const panelEl = document.querySelector('[data-mini-panel="main"]');
      const panelCs = panelEl ? getComputedStyle(panelEl) : null;
      const panelBg = panelCs ? panelCs.backgroundColor : '';
      const panelRadius = panelCs ? panelCs.borderRadius : '';
      const panelBorder = panelCs ? panelCs.borderTopWidth : '';
      const panelShadow = panelCs ? panelCs.boxShadow : '';
      const panelScrollOverflow = panelEl ? panelEl.scrollHeight - panelEl.clientHeight : 0;
      const brandBtn = document.querySelector('.mini-brand button');
      const rightBtn = document.querySelector('.mini-header-actions button:last-child');
      const surfaces = [...document.querySelectorAll('[data-mini-card]')].map(el => ({
        tag: el.getAttribute('data-mini-card'),
        bg: getComputedStyle(el).backgroundColor,
        radius: getComputedStyle(el).borderRadius,
        cornerShape: getComputedStyle(el).getPropertyValue('corner-shape') || '',
        nestedCards: el.querySelectorAll('[data-mini-card]').length,
      }));
      const rows = [...document.querySelectorAll('[data-tray-row]')].map(el => el.dataset.trayRow);
      const eyesActive = document.querySelectorAll('[data-dock-eye][data-active="true"]').length;
      const eyeXs = [...document.querySelectorAll('[data-mini-card="quota-primary"] [data-dock-eye]')].map(el => el.getBoundingClientRect().left);
      const eyeSpread = eyeXs.length ? Math.max(...eyeXs) - Math.min(...eyeXs) : 0;
      const panelRect = panelEl?.getBoundingClientRect();
      const panelLeft = panelRect?.left ?? 0;
      const panelRight = panelRect?.right ?? 0;
      const lastCard = document.querySelector('[data-mini-card="quota-more"]');
      const lastCardBottomGap = panelRect && lastCard ? panelRect.bottom - lastCard.getBoundingClientRect().bottom : 0;
      const switchLeft = document.querySelector('.mini-footer-lite [role="switch"]')?.getBoundingClientRect().left ?? 0;
      const imgsBroken = [...document.querySelectorAll('img')].filter(img => !img.complete || img.naturalWidth === 0).map(img => img.src);
      const overflow = card.scrollWidth - card.clientWidth;
      return {
        width: Math.round(card.getBoundingClientRect().width),
        height: Math.round(card.getBoundingClientRect().height),
        bodyBg,
        frameBg,
        panelBg,
        panelRadius,
        panelBorder,
        panelShadow,
        panelScrollOverflow,
        lastCardBottomGap,
        brandBtnWidth: brandBtn ? Math.round(brandBtn.getBoundingClientRect().width) : 0,
        brandLeftDelta: brandBtn ? Math.abs(brandBtn.getBoundingClientRect().left - panelLeft) : 99,
        rightBtnDelta: rightBtn ? Math.abs(rightBtn.getBoundingClientRect().right - panelRight) : 99,
        surfaces,
        rows,
        eyesActive,
        eyeSpread,
        switchInsetDelta: Math.abs(switchLeft - (panelLeft + 4)),
        imgsBroken,
        overflow,
        statusPillCount: document.querySelectorAll('.mini-status-pill').length,
        ramText: document.querySelector('[data-mini-ram]')?.textContent?.trim() || '',
      };
    });

    assert.equal(lightAudit.width, 368, 'Single-column mini-window width must be 368px');
    assert.equal(lightAudit.statusPillCount, 0, 'Mini-window header must not render redundant 轻量/双栏 status pill');
    assert.equal(lightAudit.bodyBg, lightAudit.frameBg, 'Window chrome ground (--bg) must match body directly');
    assert.notEqual(lightAudit.panelBg, lightAudit.frameBg, 'Layer 1 inset panel (--panel) must lift subtly from --bg chrome');
    assert.equal(lightAudit.panelRadius, '16px', 'Layer 1 inset panel must use unified 16px --panel-radius');
    assert.equal(lightAudit.panelBorder, '0px', 'Layer 1 panel must stay borderless via clean Apple tonal separation');
    assert.equal(lightAudit.panelShadow, 'none', 'Layer 1 panel must not rely on outward clippable box-shadow');
    assert.ok(lightAudit.panelScrollOverflow <= 1, 'Default single-column Quota must not overflow vertically: ' + lightAudit.panelScrollOverflow);
    assert.ok(lightAudit.lastCardBottomGap >= 12, 'Bottom card must keep >=12px clearance for full drop shadow: ' + lightAudit.lastCardBottomGap);
    assert.equal(lightAudit.brandBtnWidth, 28, 'Topbar icon buttons must be crisp 28px targets');
    assert.ok(lightAudit.brandLeftDelta <= 1, 'Topbar left button must align flush with panel outer grid (delta=' + lightAudit.brandLeftDelta + ')');
    assert.ok(lightAudit.rightBtnDelta <= 1, 'Topbar right button must align flush with panel outer grid (delta=' + lightAudit.rightBtnDelta + ')');
    assert.ok(lightAudit.surfaces.length >= 1, 'Expected at least 1 Layer-2 surface');
    for (const s of lightAudit.surfaces) {
      assert.equal(s.nestedCards, 0, 'Strictly two card layers: no nested cards inside ' + s.tag);
      assert.equal(s.radius, '12px', 'All Layer-2 cards inside 16px panel must share concentric 12px corners: ' + s.tag);
      assert.notEqual(s.bg, lightAudit.panelBg, 'Layer 2 card (--card) must elevate cleanly above Layer 1 panel (--panel)');
    }
    assert.equal(lightAudit.rows[0], 'antigravity', 'Tightest quota row (14%) must appear first');
    assert.equal(lightAudit.eyesActive, 2, 'Two default Dock pins active');
    assert.ok(lightAudit.eyeSpread <= 0.5, 'All quota Eye buttons must align vertically (spread=' + lightAudit.eyeSpread + ')');
    assert.ok(lightAudit.switchInsetDelta <= 2, 'Footer Switch must align with footer left edge (delta=' + lightAudit.switchInsetDelta + ')');
    assert.deepEqual(lightAudit.imgsBroken, [], 'Zero broken Agent SVG icons');
    assert.ok(lightAudit.overflow <= 1, 'Zero horizontal overflow in single column: ' + lightAudit.overflow);
    assert.match(lightAudit.ramText, /15\.6 MB/, 'Real RAM readout shown');

    if (SCREENSHOT_DIR) {
      await page.locator('#card').screenshot({ path: path.join(SCREENSHOT_DIR, 'mini-live-light-quota-v6.png') });
    }

    // 1b. Expand folded quota-more Disclosure: verify zero 3rd-layer grey box & exact alignment with primary rows
    await page.locator('[data-mini-card="quota-more"] button[aria-expanded]').click();
    await page.locator('[data-mini-card="quota-more"] [data-tray-row]').first().waitFor({ state: 'visible', timeout: 2000 });
    await page.mouse.move(2, 2, { steps: 3 });
    await page.locator('[data-mini-card="quota-more"] .bg-accent\\/20').waitFor({ state: 'detached', timeout: 2000 });
    const disclosureAudit = await page.evaluate(() => {
      const moreCard = document.querySelector('[data-mini-card="quota-more"]');
      const primaryRowLeft = document.querySelector('[data-mini-card="quota-primary"] [data-tray-row]')?.getBoundingClientRect().left ?? 0;
      const moreRowLeft = moreCard?.querySelector('[data-tray-row]')?.getBoundingClientRect().left ?? 0;
      const tintLayers = [...(moreCard?.querySelectorAll('.bg-accent\\/20') ?? [])].map(el => Math.round(el.getBoundingClientRect().height));
      const wbText = moreCard?.querySelector('[data-tray-row="workbuddy"]')?.textContent || '';
      return { rowLeftDelta: Math.abs(moreRowLeft - primaryRowLeft), tintLayers, wbText };
    });
    assert.deepEqual(disclosureAudit.tintLayers, [], 'Expanded quota-more Disclosure must not create a 3rd-layer grey box');
    assert.ok(disclosureAudit.rowLeftDelta <= 0.5, 'Expanded quota rows must align horizontally with primary rows (delta=' + disclosureAudit.rowLeftDelta + ')');
    assert.match(disclosureAudit.wbText, /1,056\s*\/\s*1,200\s*积分/, 'Credit-based WorkBuddy row must show concrete remaining/total credits');
    assert.match(disclosureAudit.wbText, /剩余\s*88%/, 'Credit-based WorkBuddy row must also show percentage in subline');
    await page.locator('[data-mini-card="quota-more"] button[aria-expanded]').click();
    await settle(page, 220);

    // 2. Test Dock eye pin rotation (3rd eye drops oldest -> stays <= 2) & measure toggle (剩余 <-> 已用)
    const inactiveEye = page.locator('[data-dock-eye][data-active="false"]').first();
    await inactiveEye.click();
    await settle(page, 180);
    assert.equal(await page.locator('[data-dock-eye][data-active="true"]').count(), 2, 'Dock pins cap cleanly at 2 via rotation');

    await page.getByRole('tab', { name: '已用' }).click();
    await settle(page, 180);
    assert.match(await page.locator('[data-tray-row]').first().innerText(), /已用\s*86%/, 'Switching to 已用 recalculates percentage live');
    await page.getByRole('tab', { name: '剩余' }).click();
    await settle(page, 180);

    // 3. Switch to Stats tab in Dark mode -> verify strict 2-layer KPI hairline grid & truthful 未报告
    await page.evaluate(() => document.body.classList.add('dark'));
    await page.getByRole('tab', { name: '统计' }).click();
    await settle(page);

    const statsAudit = await page.evaluate(() => {
      const kpiCard = document.querySelector('[data-mini-card="stats-kpi"]');
      const kpiCells = [...document.querySelectorAll('[data-mini-kpi]')];
      const cellStyles = kpiCells.map(c => {
        const st = getComputedStyle(c);
        return {
          bg: st.backgroundColor,
          shadow: st.boxShadow,
          borderTop: st.borderTopWidth,
          borderRight: st.borderRightWidth,
          radius: st.borderRadius,
          subClipped: (c.querySelector('.mini-kpi-sub')?.scrollWidth ?? 0) > (c.querySelector('.mini-kpi-sub')?.clientWidth ?? 0) + 1,
        };
      });
      const cacheText = document.querySelector('[data-mini-kpi="cache"]')?.textContent || '';
      const hasTrend = Boolean(document.querySelector('[data-mini-trend]'));
      const legendText = document.querySelector('[data-mini-share-legend]')?.textContent || '';
      const legendPcts = [...legendText.matchAll(/(\d+)%/g)].map(m => Number(m[1]));
      const hatchEls = [...document.querySelectorAll('.mini-trend-hatch')];
      const hatchTitles = hatchEls.map(el => (el.getAttribute('title') || '').trim());
      const mainPanel = document.querySelector('[data-mini-panel="main"]');
      const statsScrollOverflow = mainPanel ? mainPanel.scrollHeight - mainPanel.clientHeight : 0;
      return {
        cardBg: kpiCard ? getComputedStyle(kpiCard).backgroundColor : '',
        cellCount: kpiCells.length,
        cellStyles,
        cacheText,
        hasTrend,
        legendPcts,
        hatchCount: hatchEls.length,
        hatchTitles,
        statsScrollOverflow,
      };
    });
    assert.ok(statsAudit.statsScrollOverflow <= 1, 'Default dark Stats panel must not clip bottom shadow: ' + statsAudit.statsScrollOverflow);
    assert.equal(statsAudit.cellCount, 4, 'Stats KPI card has 4 precision metrics');
    for (const st of statsAudit.cellStyles) {
      assert.notEqual(st.bg, 'rgba(0, 0, 0, 0)', 'Original Scheme 2 Bento KPI tiles must use flat --soft fill');
      assert.notEqual(st.bg, statsAudit.cardBg, 'KPI tiles must subtly separate from --card via --soft tint');
      assert.equal(st.shadow, 'none', 'Strictly 2 card layers: flat --soft KPI tiles carry no 3rd-layer box-shadow');
      assert.equal(st.borderTop, '0px', 'Flat Bento KPI tiles must not draw spreadsheet borders');
      assert.equal(st.borderRight, '0px', 'Flat Bento KPI tiles must not draw spreadsheet borders');
      assert.equal(st.radius, '10px', 'KPI tiles must keep concentric 10px corners inside 12px card');
      assert.equal(st.subClipped, false, 'KPI tile subtext must not truncate in default 368px viewport');
    }
    assert.match(statsAudit.cacheText, /写入\s*未报告/, 'Null cacheWrite displays truthful 未报告, never 0');
    assert.equal(statsAudit.hasTrend, true, 'Stacked hourly trend chart rendered');
    assert.equal(
      statsAudit.legendPcts.reduce((a, b) => a + b, 0),
      100,
      'Token share legend percentages must sum strictly to 100%: ' + JSON.stringify(statsAudit.legendPcts),
    );
    assert.ok(statsAudit.hatchCount >= 1, 'Cost mode must show unpriced hatch when totalTokens > pricedTokens');
    for (const title of statsAudit.hatchTitles) {
      assert.ok(title.length > 0, 'Every unpriced cost hatch must carry a descriptive tooltip title');
    }

    if (SCREENSHOT_DIR) {
      await page.locator('#card').screenshot({ path: path.join(SCREENSHOT_DIR, 'mini-live-dark-stats-v6.png') });
    }

    // 4. Test Token/费用 hatch gating & period switch (全部 share <= 100%, never 229%)
    await page.getByRole('tab', { name: 'Token' }).click();
    await settle(page, 200);
    assert.equal(
      await page.locator('.mini-trend-hatch').count(),
      0,
      'Token trend mode must never display cost-pricing unpriced hatch marks',
    );
    await page.getByRole('tab', { name: '全部' }).click();
    await settle(page, 200);
    for (const metricName of ['Token', '费用']) {
      await page.getByRole('tab', { name: metricName }).click();
      await settle(page, 180);
      const shares = await page.evaluate(() => {
        const rows = [...document.querySelectorAll('[data-mini-card="stats-trend"] [data-widget-details] [data-widget-row]')];
        return rows.map(r => {
          const shareText = (r.lastElementChild?.textContent || '').trim();
          const m = shareText.match(/^(\d+)%$/);
          return m ? Number(m[1]) : 0;
        });
      });
      assert.ok(shares.length >= 1, 'All-time breakdown must render agent rows (' + metricName + ')');
      for (const pct of shares) {
        assert.ok(pct <= 100, 'Single agent share in 全部 (' + metricName + ') must never exceed 100%: ' + pct);
      }
      assert.ok(
        shares.reduce((a, b) => a + b, 0) <= 101,
        'All-time agent shares (' + metricName + ') must never exceed 100% total: ' + JSON.stringify(shares),
      );
    }
    await page.getByRole('tab', { name: '近 7 天' }).click();
    await settle(page, 180);

    // 5. Expand Leftward DIY Widget Drawer (方案二) with frame-by-frame zero-overshoot & zero-overlap check
    await page.evaluate(() => document.body.classList.remove('dark'));
    await page.getByRole('tab', { name: '额度' }).click();
    await settle(page, 220);
    const motionPromise = page.evaluate(() => new Promise(resolve => {
      let maxDrawerW = 0;
      let maxCardScrollW = 0;
      let maxOverlap = 0;
      const start = performance.now();
      function sample() {
        const card = document.getElementById('card');
        const drawer = document.querySelector('[data-mini-drawer]');
        const mainPane = document.querySelector('.mini-right-col');
        if (card) maxCardScrollW = Math.max(maxCardScrollW, card.scrollWidth);
        if (drawer) {
          const dr = drawer.getBoundingClientRect();
          maxDrawerW = Math.max(maxDrawerW, dr.width);
          if (mainPane) {
            const mr = mainPane.getBoundingClientRect();
            maxOverlap = Math.max(maxOverlap, dr.right - mr.left);
          }
        }
        if (performance.now() - start < 420) requestAnimationFrame(sample);
        else resolve({ maxDrawerW, maxCardScrollW, maxOverlap });
      }
      requestAnimationFrame(sample);
    }));
    await page.getByRole('button', { name: '展开小组件空间' }).click();
    const drawerMotion = await motionPromise;
    assert.ok(drawerMotion.maxDrawerW <= 304.5, 'spring.edge drawer must not overshoot 304px: ' + drawerMotion.maxDrawerW);
    assert.ok(drawerMotion.maxCardScrollW <= 673, 'Dual drawer must not overflow 672px frame: ' + drawerMotion.maxCardScrollW);
    assert.ok(drawerMotion.maxOverlap <= 0.5, 'Drawer must never overlap main pane during open: ' + drawerMotion.maxOverlap);
    await settle(page, 120);

    const dualAudit = await page.evaluate(() => {
      const card = document.getElementById('card');
      const drawer = document.querySelector('[data-mini-drawer]');
      const drawerPanel = document.querySelector('[data-mini-panel="widgets"]');
      const drawerScroll = document.querySelector('[data-mini-widget-board]');
      const mainPanel = document.querySelector('[data-mini-panel="main"]');
      const quotaMore = document.querySelector('[data-mini-card="quota-more"]');
      const widgets = [...document.querySelectorAll('[data-mini-widget-slot]')];
      const imgsBroken = [...document.querySelectorAll('img')].filter(img => !img.complete || img.naturalWidth === 0).map(img => img.src);
      const monthCard = document.querySelector('[data-widget="cost.month"]');
      const lastWidget = widgets.at(-1)?.querySelector('[data-widget-bg]');
      const monthBaselines = monthCard ? monthCard.querySelectorAll('[data-widget-month] line').length : 0;
      const monthDegeneratePaths = monthCard
        ? [...monthCard.querySelectorAll('[data-widget-month] path')].filter(p => !(p.getAttribute('d') || '').includes('L')).length
        : 0;
      const monthDetailRows = monthCard ? monthCard.querySelectorAll('[data-widget-details] [data-widget-row]').length : 0;
      const dsRect = drawerScroll?.getBoundingClientRect();
      const firstTopGap = dsRect && monthCard ? monthCard.getBoundingClientRect().top - dsRect.top : 0;
      const lastBottomGap = dsRect && lastWidget ? dsRect.bottom - lastWidget.getBoundingClientRect().bottom : 0;
      const rightEmptyTail = mainPanel && quotaMore ? mainPanel.getBoundingClientRect().bottom - quotaMore.getBoundingClientRect().bottom : 0;
      const dpCs = drawerPanel ? getComputedStyle(drawerPanel) : null;
      const svgDistortions = [...document.querySelectorAll('[data-widget-line], [data-widget-month]')].map(svg => {
        const vb = (svg.getAttribute('viewBox') || '').split(/\s+/).map(Number);
        return Math.abs(svg.getBoundingClientRect().height - (vb[3] || 0));
      });
      return {
        width: Math.round(card.getBoundingClientRect().width),
        drawerWidth: drawer ? Math.round(drawer.getBoundingClientRect().width) : 0,
        drawerPanelBorder: dpCs ? dpCs.borderTopWidth : '',
        drawerPanelRadius: dpCs ? dpCs.borderRadius : '',
        drawerScrollOverflow: drawerScroll ? drawerScroll.scrollHeight - drawerScroll.clientHeight : 0,
        firstTopGap,
        lastBottomGap,
        rightEmptyTail,
        svgMaxDistortion: svgDistortions.length ? Math.max(...svgDistortions) : 0,
        widgetCount: widgets.length,
        overflow: card.scrollWidth - card.clientWidth,
        imgsBroken,
        monthBaselines,
        monthDegeneratePaths,
        monthDetailRows,
      };
    });
    assert.equal(dualAudit.width, 672, 'Expanded dual-column width must be 672px');
    assert.ok(dualAudit.drawerWidth >= 300, 'Left DIY drawer opened cleanly: ' + dualAudit.drawerWidth);
    assert.equal(dualAudit.drawerPanelBorder, '0px', 'Left drawer panel must stay borderless matching right panel');
    assert.equal(dualAudit.drawerPanelRadius, '16px', 'Left drawer panel must match right panel 16px corners');
    assert.ok(dualAudit.drawerScrollOverflow <= 1, 'Default 3 DIY widgets must fit unclipped with zero scroll: ' + dualAudit.drawerScrollOverflow);
    assert.ok(dualAudit.firstTopGap >= 5, 'First widget card must clear scroll top edge cleanly: ' + dualAudit.firstTopGap);
    assert.ok(dualAudit.lastBottomGap >= 12, 'Bottom widget card must keep >=12px shadow clearance: ' + dualAudit.lastBottomGap);
    assert.ok(dualAudit.rightEmptyTail <= 64, 'Dual-column right panel must stay visually balanced without excessive dead tail: ' + dualAudit.rightEmptyTail);
    assert.ok(dualAudit.svgMaxDistortion <= 1, 'Compact SVG charts must match viewBox height 1:1 without vertical text squashing: ' + dualAudit.svgMaxDistortion);
    assert.equal(dualAudit.widgetCount, 3, 'Default 3 compact DIY widgets rendered');
    assert.ok(dualAudit.overflow <= 1, 'Zero horizontal overflow in dual-column mode');
    assert.deepEqual(dualAudit.imgsBroken, [], 'Zero broken icons inside DIY widgets');
    assert.ok(dualAudit.monthBaselines >= 1, 'cost.month must always render a horizontal baseline even on Day 1 of month');
    assert.equal(dualAudit.monthDegeneratePaths, 0, 'cost.month must never emit degenerate single-point SVG paths');
    assert.ok(dualAudit.monthDetailRows >= 1, 'cost.month must render comparison/projection detail rows even on Day 1 of month');

    if (SCREENSHOT_DIR) {
      await page.locator('#card').screenshot({ path: path.join(SCREENSHOT_DIR, 'mini-live-dual-light-v6.png') });
    }

    // 6. Dark mode DIY Edit flow: enter Edit, verify Agent category exists, add 用量日历, scroll & verify sticky header stays visible
    await page.evaluate(() => document.body.classList.add('dark'));
    await page.getByRole('tab', { name: '统计' }).click();
    await settle(page, 240);
    await page.getByRole('button', { name: '编辑' }).click();
    await settle(page, 200);
    await page.getByRole('button', { name: /添加小组件/ }).click();
    await settle(page, 200);
    const pickerCount = await page.locator('[data-mini-picker-type]').count();
    assert.equal(pickerCount, 14, 'All 14 real Helm @ui/kit widgets available in mini DIY catalog');
    const pickerOverflow = await page.locator('[data-mini-widget-picker]').evaluate(el => el.scrollWidth - el.clientWidth);
    assert.ok(pickerOverflow <= 1, 'Widget picker must not overflow horizontally (overflow=' + pickerOverflow + ')');
    const pickerTabs = page.getByRole('tablist', { name: '小组件分类' });
    await pickerTabs.getByRole('tab', { name: 'Agent' }).click();
    await settle(page, 100);
    assert.equal(await page.locator('[data-mini-picker-type="agents.graph"]').count(), 1, 'Agent category shows agents.graph');
    await pickerTabs.getByRole('tab', { name: '全部' }).click();
    await settle(page, 100);
    await page.locator('[data-mini-picker-type="usage.heatmap"] button').click();
    await settle(page, 220);
    await page.getByRole('button', { name: '收起', exact: true }).click();
    await settle(page, 220);
    assert.equal(await page.locator('[data-mini-widget-slot]').count(), 4, 'Added widget rendered immediately');

    // Scroll drawer to bottom and verify the header bar ("完成") remains pinned and shows scroll hairline
    await page.evaluate(() => {
      const board = document.querySelector('[data-mini-widget-board]');
      if (board) {
        board.scrollTop = board.scrollHeight;
        board.dispatchEvent(new Event('scroll'));
      }
    });
    await settle(page, 140);
    const headPinned = await page.evaluate(() => {
      const head = document.querySelector('[data-mini-drawer-head]');
      const card = document.getElementById('card');
      const hr = head?.getBoundingClientRect();
      const cr = card?.getBoundingClientRect();
      return {
        pinned: Boolean(hr && cr && hr.top >= cr.top && hr.bottom <= cr.bottom && hr.height >= 28),
        scrolledAttr: head?.getAttribute('data-scrolled') || '',
      };
    });
    assert.equal(headPinned.pinned, true, 'Drawer header bar with 编辑/完成 must stay pinned while scrolling widgets');
    assert.equal(headPinned.scrolledAttr, 'true', 'Scrolled drawer header must activate hairline divider');

    if (SCREENSHOT_DIR) {
      await page.mouse.move(2, 2);
      await settle(page, 140);
      await page.locator('#card').screenshot({ path: path.join(SCREENSHOT_DIR, 'mini-live-dual-dark-edit-v6.png') });
    }

    // 7. Rapid 90ms interruptible drawer toggle (verify no stuck layout / overlap)
    const toggleBtn = page.getByRole('button', { name: /小组件空间/ });
    await toggleBtn.click();
    await page.waitForTimeout(90);
    await toggleBtn.click();
    await page.waitForTimeout(90);
    await toggleBtn.click();
    await settle(page, 450);
    assert.equal(
      Math.round(await page.locator('#card').evaluate(el => el.getBoundingClientRect().width)),
      368,
      'Rapid mid-flight drawer interrupt settles cleanly back to 368px single column',
    );

    // 8. Reduced-motion & off-motion mode sanity
    await page.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=off', { waitUntil: 'networkidle' });
    await page.waitForSelector('[data-tray-row]');
    assert.equal(await page.evaluate(() => document.body.dataset.motion), 'off');
    assert.equal(
      await page.evaluate(() => getComputedStyle(document.querySelector('.mini-eye-btn')).transitionDuration),
      '0s',
      'motion=off must disable .mini-eye-btn CSS transition',
    );

    // 9. Edge cases: empty quota/usage, null inputUncached (never 100.0%), unpriced cost copy, and Rust widgets hydration
    const edgePage = await ctx.newPage();
    edgePage.on('pageerror', err => errors.push('edge-pageerror: ' + err.message));
    edgePage.on('console', msg => {
      if (msg.type() === 'error') errors.push('edge-console: ' + msg.text());
    });
    await edgePage.addInitScript(() => {
      localStorage.removeItem('agentusage.mini-widgets.v1');
      window.__savedWidgetsCalls = 0;
      window.__dismissCalls = 0;
      window.trayBridge = {
        snapshot: async () => ({
          rows: [],
          usage: {
            today: '2026-11-30',
            collectedAt: '2026-11-30T10:00:00Z',
            collection: { enabled: true, collecting: false, checkedAt: '2026-11-30T10:00:00Z', error: null },
            allTime: {
              totalTokens: 500000,
              inputUncached: null,
              output: 50000,
              cacheRead: 450000,
              cacheWrite: null,
              pricedTokens: 0,
              estimatedCostUsd: null,
              estimatedCostUpperUsd: null,
              activeAgents: 1,
              sessions: 1,
            },
            todayActiveAgents: 1,
            todaySessions: 1,
            daily: [{
              date: '2026-11-30',
              agent: 'codex',
              model: 'unknown-model',
              totalTokens: 500000,
              inputUncached: null,
              output: 50000,
              cacheRead: 450000,
              cacheWrite: null,
              pricedTokens: 0,
              estimatedCostUsd: null,
              estimatedCostUpperUsd: null,
            }],
            hourly: [{ date: '2026-11-30', hour: 9, agent: 'codex', totalTokens: 500000, pricedTokens: 0, estimatedCostUsd: null, estimatedCostUpperUsd: null }],
            sources: [{ agent: 'codex', status: 'ok', observedRecords: 1 }],
            recentSessions: [],
          },
          lightweightMode: true,
          pinned: false,
          dockPins: [],
          drawerOpen: true,
          widgets: {
            active: 'mini',
            layouts: [{
              id: 'mini',
              name: '已恢复方案',
              widgets: [
                { key: 'h1', type: 'usage.today', size: 's', color: 'agent', background: 'plain', agent: 'all', period: null, readout: false },
                { key: 'h2', type: 'agents.graph', size: 'm', color: 'agent', background: 'plain', agent: 'all', period: null, readout: false },
              ],
            }],
          },
          memoryMb: 14.8,
          theme: 'light',
          mainOpen: false,
        }),
        size: async () => true,
        open: async () => true,
        refresh: async () => null,
        setDockPins: async p => p,
        setLightweight: async v => v,
        setPinned: async v => v,
        setDrawer: async v => v,
        saveWidgets: async w => { window.__savedWidgetsCalls += 1; return w; },
        quit: async () => true,
        dismiss: async () => { window.__dismissCalls += 1; return true; },
        onUpdate: () => () => {},
      };
    });
    await edgePage.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=reduced', { waitUntil: 'networkidle' });
    await settle(edgePage, 320);
    assert.match(await edgePage.locator('[data-mini-card="quota-empty"]').innerText(), /还没有连接额度/, 'Empty quota shows clean empty state');
    assert.equal(await edgePage.locator('[data-mini-widget-slot]').count(), 2, 'Rust-persisted miniWidgets must hydrate when localStorage is empty');
    assert.match(await edgePage.locator('[data-mini-drawer-head]').innerText(), /已恢复方案/, 'Hydrated layout name must render');
    assert.equal(await edgePage.evaluate(() => window.__savedWidgetsCalls), 0, 'Hydration must not echo redundant saveWidgets IPC');

    await edgePage.getByRole('tab', { name: '统计' }).click();
    await settle(edgePage, 220);
    const edgeStats = await edgePage.evaluate(() => ({
      cost: document.querySelector('[data-mini-kpi="cost"]')?.textContent || '',
      cache: document.querySelector('[data-mini-kpi="cache"]')?.textContent || '',
      trend: document.querySelector('[data-mini-card="stats-trend"]')?.textContent || '',
    }));
    assert.match(edgeStats.cost, /未计价/, 'Unpriced cost shows 未计价');
    assert.match(edgeStats.cache, /未报告/, 'Missing inputUncached must show 未报告, never fabricate 100.0%');
    assert.ok(!edgeStats.cache.includes('100.0%'), 'Never fabricate 100.0% cache rate');
    assert.match(edgeStats.trend, /当前周期暂无已计价费用/, 'Unpriced cost trend shows truthful copy');

    // Escape key dismiss works in both Electron and Tauri shells
    await edgePage.keyboard.press('Escape');
    await settle(edgePage, 100);
    assert.equal(await edgePage.evaluate(() => window.__dismissCalls), 1, 'Pressing Escape must invoke trayBridge.dismiss()');
    await edgePage.close();

    // 10. Stale quota row contrast check: fresh=false renders hatched bar + muted percentage, never bright warn/foreground
    const stalePage = await ctx.newPage();
    stalePage.on('pageerror', err => errors.push('stale-pageerror: ' + err.message));
    await stalePage.addInitScript(() => {
      window.__MINI_PREVIEW_FIXTURE__ = {
        rows: [
          {
            key: 'cx/stale/5h',
            account: 'cx',
            agent: 'codex',
            agentName: 'Codex',
            alias: null,
            window: '5 小时',
            remaining: 12,
            resetsAt: new Date(Date.now() + 90 * 60000).toISOString(),
            fresh: false,
            fetchedAt: new Date(Date.now() - 4 * 3600000).toISOString(),
          },
        ],
      };
    });
    await stalePage.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=off', { waitUntil: 'networkidle' });
    await stalePage.waitForSelector('[data-tray-row]');
    const staleAudit = await stalePage.evaluate(() => {
      const row = document.querySelector('[data-tray-row]');
      const pctEl = row?.querySelector('b');
      return {
        text: row?.textContent || '',
        hatched: Boolean(row?.querySelector('[data-widget-cells="hatched"]')),
        pctClass: pctEl?.className || '',
      };
    });
    assert.equal(staleAudit.hatched, true, 'Stale quota row must render hatched WidgetCells');
    assert.match(staleAudit.text, /读数较旧/, 'Stale quota row must display 读数较旧');
    assert.match(staleAudit.pctClass, /text-muted-foreground/, 'Stale quota percentage must use muted contrast, not bright foreground/warn');
    await stalePage.close();

    // 11. CostMonth projection guard: end-of-month (day 31) and unpriced mid-month (day 15) must never say "满 7 天后推算"
    for (const scenario of [
      { label: 'end-of-month', today: '2026-12-31', cost: 42.5, pricedTokens: 1000000 },
      { label: 'unpriced-mid-month', today: '2026-12-15', cost: null, pricedTokens: 0 },
    ]) {
      const monthPage = await ctx.newPage();
      monthPage.on('pageerror', err => errors.push('month-' + scenario.label + '-pageerror: ' + err.message));
      await monthPage.addInitScript(cfg => {
        localStorage.removeItem('agentusage.mini-widgets.v1');
        window.__MINI_PREVIEW_FIXTURE__ = {
          drawerOpen: true,
          usage: {
            today: cfg.today,
            collectedAt: cfg.today + 'T12:00:00Z',
            collection: { enabled: true, collecting: false, checkedAt: cfg.today + 'T12:00:00Z', error: null },
            allTime: {
              totalTokens: 1000000,
              inputUncached: 100000,
              output: 50000,
              cacheRead: 850000,
              cacheWrite: null,
              pricedTokens: cfg.pricedTokens,
              estimatedCostUsd: cfg.cost,
              estimatedCostUpperUsd: cfg.cost,
              activeAgents: 1,
              sessions: 1,
            },
            todayActiveAgents: 1,
            todaySessions: 1,
            daily: [{
              date: cfg.today,
              agent: 'codex',
              model: 'gpt-5.4-codex',
              totalTokens: 1000000,
              inputUncached: 100000,
              output: 50000,
              cacheRead: 850000,
              cacheWrite: null,
              pricedTokens: cfg.pricedTokens,
              estimatedCostUsd: cfg.cost,
              estimatedCostUpperUsd: cfg.cost,
            }],
            hourly: [],
            sources: [{ agent: 'codex', status: 'ok', observedRecords: 1 }],
            recentSessions: [],
          },
        };
      }, scenario);
      await monthPage.goto(base + '/design/desktop-reference/tray/card.html?theme=light&motion=off', { waitUntil: 'networkidle' });
      await monthPage.waitForSelector('[data-widget="cost.month"]');
      const monthText = await monthPage.locator('[data-widget="cost.month"]').innerText();
      assert.ok(
        !monthText.includes('满 7 天后推算'),
        `cost.month (${scenario.label}, today=${scenario.today}) must never show 满 7 天后推算: ${monthText}`,
      );
      await monthPage.close();
    }

    assert.deepEqual(failedRequests, [], 'Zero 4xx/5xx asset requests');
    assert.deepEqual(errors, [], 'Zero console/page errors');
    console.log('mini-window UI, two-layer, DIY 14-widget, edge-cases & motion checks passed');
  } finally {
    await browser.close();
    server.close();
  }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
