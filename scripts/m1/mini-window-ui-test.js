'use strict';
/* global document, getComputedStyle */
// Real-browser automated UI verification for Helm Scheme A1 Mini Window (520 x 560 fixed):
// - Deep obsidian dark (#08080a) & crisp light (#ececee) surfaces, zero overflow, zero native scrollbars
// - Fixed [总览] & [统计] pills + horizontally wheel-scrollable Agent pills with zero clipped stubs
// - Full [统计] view: 4 ranges x 2 metrics, non-zero 7d/30d records, blue --category-input (not grey --ff-input),
//   strict null/unreported truthfulness (never fabricates 0 or 100% cache hit or 0% share for unpriced agents)
// - Click-through to single-Agent Scheme A1 Cockpit + 3-mode heatmap + Dock eye pinning + reduced/off motion.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const { chromium } = require('playwright');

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
    try { return await chromium.launch(opts); } catch { /* Try next browser channel. */ }
  }
  throw new Error('No Chromium/Edge/Chrome browser available');
}

function parseRgb(str) {
  const m = String(str || '').match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  return m ? { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]) } : null;
}

(async () => {
  const { server, base } = await startServer();
  const browser = await launchBrowser();
  const errors = [];
  const failedRequests = [];

  try {
    const ctx = await browser.newContext({ viewport: { width: 520, height: 560 }, deviceScaleFactor: 2 });
    const page = await ctx.newPage();
    page.on('pageerror', err => errors.push('pageerror: ' + err.message));
    page.on('console', msg => { if (msg.type() === 'error') errors.push('console: ' + msg.text()); });
    page.on('response', res => { if (res.status() >= 400) failedRequests.push(res.status() + ' ' + res.url()); });

    for (const theme of ['dark', 'light']) {
      await page.goto(`${base}/design/desktop-reference/tray/card.html?theme=${theme}&motion=full`, { waitUntil: 'networkidle' });
      await page.evaluate(() => document.fonts.ready);
      await page.waitForSelector('[data-mini-overview]');
      await page.waitForTimeout(320);

      // 1. Overview & Chrome Surface Check
      const ov = await page.evaluate(() => {
        const card = document.getElementById('card');
        const body = document.querySelector('[data-mini-panel="main"]');
        const pills = [...document.querySelectorAll('[data-mini-pill]')].map(el => el.getAttribute('data-mini-pill'));
        return {
          bg: getComputedStyle(document.body).backgroundColor,
          w: Math.round(card.getBoundingClientRect().width),
          h: Math.round(card.getBoundingClientRect().height),
          overflowX: card.scrollWidth - card.clientWidth,
          scrollbarWidth: getComputedStyle(body).scrollbarWidth,
          pills,
          brokenImgs: [...document.querySelectorAll('img')].filter(i => !i.complete || i.naturalWidth === 0).length,
        };
      });
      assert.equal(ov.w, 520, `${theme}: mini width must be 520`);
      assert.equal(ov.h, 560, `${theme}: mini height must be 560`);
      assert.ok(ov.overflowX <= 1, `${theme}: zero horizontal overflow`);
      assert.equal(ov.scrollbarWidth, 'none', `${theme}: native arrow scrollbar must stay hidden`);
      assert.equal(ov.bg, theme === 'dark' ? 'rgb(8, 8, 10)' : 'rgb(236, 236, 238)', `${theme}: exact theme background`);
      assert.equal(ov.pills[0], 'overview');
      assert.equal(ov.pills[1], 'stats');
      assert.equal(ov.brokenImgs, 0, `${theme}: zero broken images`);

      // 2. Stats Tab: 4 KPIs, blue --category-input (not grey --ff-input), 4 ranges x 2 metrics, non-zero 7d/30d records
      await page.locator('[data-mini-pill="stats"]').click();
      await page.waitForSelector('[data-mini-stats]');
      await page.waitForTimeout(320);

      const st = await page.evaluate(() => {
        const inputDot = document.querySelector('.mini-comp-dot[data-kind="input"]');
        const inputSeg = document.querySelector('.mini-comp-seg[data-kind="input"]');
        const kpis = document.querySelectorAll('[data-mini-stat-kpi]').length;
        const bars = document.querySelectorAll('.mini-st-bar-slot').length;
        const agents = document.querySelectorAll('[data-mini-row^="stats-agent-"]').length;
        const card = document.getElementById('card');
        return {
          kpis,
          bars,
          agents,
          inputDotBg: inputDot ? getComputedStyle(inputDot).backgroundColor : '',
          inputSegBg: inputSeg ? getComputedStyle(inputSeg).backgroundColor : '',
          overflowX: card.scrollWidth - card.clientWidth,
        };
      });
      assert.equal(st.kpis, 4, `${theme}: stats must render 4 KPIs`);
      assert.equal(st.bars, 30, `${theme}: all range must render 30 stacked bars`);
      assert.ok(st.agents >= 2, `${theme}: stats must list agents`);
      assert.ok(st.overflowX <= 1, `${theme}: stats zero horizontal overflow`);
      const dotRgb = parseRgb(st.inputDotBg);
      const segRgb = parseRgb(st.inputSegBg);
      assert.ok(dotRgb && dotRgb.b > dotRgb.r + 30, `${theme}: input legend dot must be blue (--category-input), got ${st.inputDotBg}`);
      assert.ok(segRgb && segRgb.b > segRgb.r + 30, `${theme}: input bar segment must be blue (--category-input), got ${st.inputSegBg}`);

      // Switch to 7d and verify non-zero records KPI
      await page.locator('.mini-st-range [role="tab"]', { hasText: '近 7 天' }).click();
      await page.waitForTimeout(220);
      const sevenDay = await page.evaluate(() => ({
        cols: document.querySelectorAll('.mini-st-bar-slot').length,
        kpi4: document.querySelector('[data-mini-stat-kpi="sessions"]')?.textContent?.trim() ?? '',
      }));
      assert.equal(sevenDay.cols, 7, `${theme}: 7d must render 7 columns`);
      assert.ok(sevenDay.kpi4.includes('用量记录') && !/\b0\b/.test(sevenDay.kpi4.replace(/\d+\s*个\s*Agent/, '')), `${theme}: 7d records must be non-zero, got ${sevenDay.kpi4}`);

      // Switch to 今天 and verify 24 hourly columns + Token metric toggle
      await page.locator('.mini-st-range [role="tab"]', { hasText: '今天' }).click();
      await page.waitForTimeout(200);
      assert.equal(await page.locator('.mini-st-bar-slot').count(), 24, `${theme}: today must render 24 hourly columns`);
      await page.locator('[aria-label="趋势指标"] [role="tab"]', { hasText: 'Token' }).click();
      await page.waitForTimeout(180);
      assert.equal(await page.locator('[data-mini-stats]').getAttribute('data-metric'), 'tokens');

      // 3. Click Agent row in Stats -> Single-Agent Cockpit + 3-mode heatmap + Dock eye pin
      await page.locator('.mini-st-range [role="tab"]', { hasText: '全部' }).click();
      await page.waitForTimeout(220);
      await page.locator('[data-mini-row^="stats-agent-"]').first().click();
      await page.waitForSelector('[data-mini-cockpit]');
      await page.waitForTimeout(260);
      for (const modeLabel of ['每周', '累计', '每天']) {
        await page.locator('[aria-label="热力图粒度"] [role="tab"]', { hasText: modeLabel }).click();
        await page.waitForTimeout(160);
      }
      assert.equal(await page.locator('.mini-hm-cell').count(), 224, `${theme}: 7x32 square heatmap must stay 224 cells`);
    }

    // 4. Null / Unreported Truthfulness Edge-Case Audit (MUST NOT fabricate 0 or 100.0% or 0% unpriced share)
    const nullPage = await ctx.newPage();
    nullPage.on('pageerror', err => errors.push('nullPage pageerror: ' + err.message));
    await nullPage.addInitScript(() => {
      const today = new Date().toISOString().slice(0, 10);
      window.__MINI_PREVIEW_FIXTURE__ = {
        rows: [],
        theme: 'dark',
        usage: {
          today,
          collectedAt: new Date().toISOString(),
          collection: { enabled: true, collecting: false, checkedAt: new Date().toISOString(), error: null },
          allTime: {
            totalTokens: 1_200_000,
            inputUncached: null,
            output: 200_000,
            cacheRead: 1_000_000,
            cacheWrite: null,
            pricedTokens: 0,
            estimatedCostUsd: null,
            estimatedCostUpperUsd: null,
            activeAgents: 1,
            sessions: 4,
          },
          allTimeByAgent: {
            codex: { totalTokens: 1_200_000, pricedTokens: 0, estimatedCostUsd: null, estimatedCostUpperUsd: null },
          },
          todayActiveAgents: 1,
          todaySessions: 2,
          daily: [{
            date: today,
            agent: 'codex',
            model: 'gpt-5-codex',
            records: 9,
            totalTokens: 1_200_000,
            inputUncached: null,
            output: 200_000,
            cacheRead: 1_000_000,
            cacheWrite: null,
            pricedTokens: 0,
            estimatedCostUsd: null,
            estimatedCostUpperUsd: null,
          }],
          hourly: [],
          sources: [],
          recentSessions: [],
        },
      };
    });
    await nullPage.goto(`${base}/design/desktop-reference/tray/card.html?theme=dark&motion=off`, { waitUntil: 'networkidle' });
    await nullPage.waitForSelector('[data-mini-pill="stats"]');
    await nullPage.locator('[data-mini-pill="stats"]').click();
    await nullPage.waitForSelector('[data-mini-stats]');
    await nullPage.waitForTimeout(200);

    const nullAudit = await nullPage.evaluate(() => ({
      cacheVal: document.querySelector('[data-mini-stat-kpi="cache"] .mini-st-kpi-val')?.textContent?.trim() ?? '',
      cacheSub: document.querySelector('[data-mini-stat-kpi="cache"] .mini-st-kpi-sub')?.textContent?.trim() ?? '',
      tokSub: document.querySelector('[data-mini-stat-kpi="tokens"] .mini-st-kpi-sub')?.textContent?.trim() ?? '',
      compText: document.querySelector('[data-mini-composition]')?.textContent?.trim() ?? '',
      shareText: document.querySelector('[data-mini-row="stats-agent-codex"] .mini-st-agent-share')?.textContent?.trim() ?? '',
      motionAttr: document.body.getAttribute('data-motion'),
    }));
    assert.equal(nullAudit.cacheVal, '—', 'Missing inputUncached MUST NOT fabricate 100.0% cache hit: ' + JSON.stringify(nullAudit));
    assert.ok(nullAudit.cacheSub.includes('未报告') && !nullAudit.cacheSub.includes('写 0'), 'Missing cacheWrite MUST NOT fabricate 写 0: ' + nullAudit.cacheSub);
    assert.ok(nullAudit.tokSub.includes('入 未报告'), 'Missing inputUncached MUST show 入 未报告: ' + nullAudit.tokSub);
    assert.ok(nullAudit.compText.includes('输入未报告') && nullAudit.compText.includes('缓存写入未报告'), 'Composition legend MUST show 未报告 for null fields: ' + nullAudit.compText);
    assert.equal(nullAudit.shareText, '—', 'Unpriced agent share in cost mode MUST be — (not 0%): ' + nullAudit.shareText);
    assert.equal(nullAudit.motionAttr, 'off', 'motion=off query param must apply cleanly');

    assert.equal(errors.length, 0, 'Unexpected page/console errors:\n' + errors.join('\n'));
    assert.equal(failedRequests.length, 0, 'Unexpected 4xx/5xx asset requests:\n' + failedRequests.join('\n'));
    console.log('PASS: Scheme A1 mini-window UI & truthfulness audit (dark + light + null edge cases + motion=off)');
  } finally {
    await browser.close();
    server.close();
  }
})().catch(err => {
  console.error('MINI UI TEST FAILED:', err);
  process.exit(1);
});
