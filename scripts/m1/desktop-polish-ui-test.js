'use strict';
/* global document, getComputedStyle, requestAnimationFrame */
// Regression guard for desktop UI surface smoothness, Apple-style typography clarity,
// dark-mode segmented control contrast, chart completeness, and motion=off discipline.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert/strict');
const { _electron: electron } = require('playwright');
const { seed } = require('../../tests/m1/ui-style-fixture');
const { showView, settle, until, keepVisible, isolatePointer, cleanup } = require('./ui-settle');
const { openPricing } = require('./settings-ui-helpers');

(async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'desktop-polish-'));
  const home = path.join(root, 'home');
  const usage = path.join(root, 'usage');
  const quota = path.join(root, 'quota');
  seed(home, usage);
  const app = await electron.launch({
    executablePath: process.env.QUOTA_PACKAGED_EXE || require('electron'),
    args: [
      ...(process.env.QUOTA_PACKAGED_EXE ? [] : ['src/quota/main.js']),
      '--usage-data-dir', usage,
      '--quota-data-dir', quota,
      '--m1-fixture-root', home,
    ],
    timeout: 60000,
  });
  const errors = [];
  try {
    await keepVisible(app);
    await isolatePointer(app);
    const page = await app.firstWindow();
    page.on('pageerror', err => errors.push(err.message));
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1360, 880));
    await settle(page);

    for (const theme of ['light', 'dark']) {
      await page.evaluate(next => { window.settingsHost.theme.set(next); }, theme);
      await settle(page);

      // 1. Quota & widgets: zero SVG distortion, full-width WidgetLine stroke, crisp typography, no paint-contain shadow clip.
      await showView(page, 'quota');
      await settle(page);
      const quotaCheck = await page.evaluate(() => {
        const bodyStyle = getComputedStyle(document.body);
        const distorted = [...document.querySelectorAll('svg[preserveAspectRatio="none"]')].filter(svg => svg.matches('[data-widget-line], [data-widget-columns], [data-widget-month]') || Boolean(svg.querySelector('text, circle'))).length;
        const widgetLines = [...document.querySelectorAll('svg[data-widget-line]')].map(svg => {
          const rect = svg.getBoundingClientRect();
          const vb = (svg.getAttribute('viewBox') || '').split(/\s+/).map(Number);
          const strokePath = svg.querySelector('path[fill="none"]');
          const box = strokePath ? strokePath.getBBox() : null;
          return {
            renderedWidth: Math.round(rect.width),
            vbWidth: vb[2] || 0,
            pathWidth: box ? Math.round(box.width) : 0,
          };
        });
        const cardClip = [...document.querySelectorAll('#quotaCards .quota-card')].filter(el => getComputedStyle(el).contain.includes('paint')).length;
        const cjkTrim = [...document.querySelectorAll('*')].filter(el => {
          const cs = getComputedStyle(el);
          return cs.textBoxTrim && cs.textBoxTrim !== 'none' && /[\u4e00-\u9fff]/.test(el.textContent || '');
        }).length;
        return {
          textRendering: bodyStyle.textRendering,
          synthWeight: bodyStyle.fontSynthesisWeight,
          distorted,
          widgetLines,
          cardClip,
          cjkTrim,
          hOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      });
      assert.equal(quotaCheck.textRendering, 'auto', `${theme}: body uses crisp grid-fitted text rendering`);
      assert.equal(quotaCheck.synthWeight, 'none', `${theme}: body font-synthesis-weight disabled`);
      assert.equal(quotaCheck.distorted, 0, `${theme}: no stretched preserveAspectRatio="none" SVGs`);
      assert.equal(quotaCheck.cardClip, 0, `${theme}: quota cards must not clip outer shadows via contain: paint`);
      assert.equal(quotaCheck.cjkTrim, 0, `${theme}: no CJK text-box-trim cramping`);
      assert.ok(quotaCheck.hOverflow <= 0, `${theme}: quota has no horizontal overflow (${quotaCheck.hOverflow})`);
      for (const line of quotaCheck.widgetLines) {
        if (line.renderedWidth > 40) {
          assert.ok(Math.abs(line.renderedWidth - line.vbWidth) <= 4, `${theme}: WidgetLine viewBox matches rendered width (${line.vbWidth} vs ${line.renderedWidth})`);
          assert.ok(line.pathWidth >= line.renderedWidth - 20, `${theme}: WidgetLine stroke spans full width (${line.pathWidth} / ${line.renderedWidth})`);
        }
      }

      // 2. Usage: dark segmented track stands out from panel, Today 4 KPIs align on label & baseline.
      await showView(page, 'usage');
      await settle(page);
      const usageCheck = await page.evaluate(() => {
        const panelBg = getComputedStyle(document.querySelector('.panel-frame')).backgroundColor;
        const tablist = document.querySelector('[data-usage-periods] [role="tablist"]');
        const trackBg = tablist ? getComputedStyle(tablist).backgroundColor : '';
        const trackShadow = tablist ? getComputedStyle(tablist).boxShadow : '';
        const keys = ['tokens', 'cost', 'records', 'sessions'];
        const labelTops = [];
        const figureBottoms = [];
        for (const k of keys) {
          const box = document.querySelector(`[data-usage-today-${k}]`);
          if (!box) continue;
          const label = box.children[0];
          const val = box.children[1];
          if (label) labelTops.push(Math.round(label.getBoundingClientRect().top));
          if (val) figureBottoms.push(Math.round(val.getBoundingClientRect().bottom));
        }
        return {
          panelBg,
          trackBg,
          trackShadow,
          labelSpread: labelTops.length ? Math.max(...labelTops) - Math.min(...labelTops) : 0,
          figureSpread: figureBottoms.length ? Math.max(...figureBottoms) - Math.min(...figureBottoms) : 0,
          hOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        };
      });
      assert.notEqual(usageCheck.trackBg, usageCheck.panelBg, `${theme}: segmented track must not vanish into panel`);
      assert.equal(usageCheck.trackShadow, 'none', `${theme}: segmented track stays borderless without harsh outer ring`);
      assert.ok(usageCheck.labelSpread <= 1, `${theme}: Today KPI labels aligned (${usageCheck.labelSpread}px)`);
      assert.ok(usageCheck.figureSpread <= 2, `${theme}: Today KPI values aligned (${usageCheck.figureSpread}px)`);
      assert.ok(usageCheck.hOverflow <= 0, `${theme}: usage has no horizontal overflow`);

      // 3. Summary drawer: recent session token tail never truncates.
      await showView(page, 'sessions');
      await until(page, () => window.sessionsUi?.loaded === true);
      if ((await page.locator('#summaryPanel').getAttribute('data-open')) !== 'true') {
        await page.locator('#windowSummary').click();
      }
      await settle(page);
      const tailClips = await page.evaluate(() => {
        const out = [];
        for (const el of document.querySelectorAll('#summaryPanel [data-summary-line] .tabular-nums')) {
          if (el.scrollWidth > el.clientWidth + 1) out.push(el.textContent.trim());
        }
        return out;
      });
      assert.deepEqual(tailClips, [], `${theme}: summary token amounts must never truncate`);

      // 4. Settings pricing table: 用量 header right-aligned matching values + tabular card meta.
      await openPricing(page);
      await settle(page);
      const pricingCheck = await page.evaluate(() => {
        const ths = [...document.querySelectorAll('[data-price-models] th')];
        const hit = ths.find(th => th.textContent.trim() === '用量');
        const meta = document.querySelector('[data-price-models]')?.closest('.shadow-card')?.querySelector('h3 + span');
        return {
          align: hit ? getComputedStyle(hit).textAlign : null,
          metaVariant: meta ? getComputedStyle(meta).fontVariantNumeric : null,
        };
      });
      if (pricingCheck.align !== null) {
        assert.equal(pricingCheck.align, 'right', `${theme}: pricing table 用量 header must be right-aligned`);
      }
      if (pricingCheck.metaVariant !== null) {
        assert.match(pricingCheck.metaVariant, /tabular-nums/, `${theme}: card meta count uses tabular-nums`);
      }

      // 5. Dark-mode specific checks: cost chart axis contrast + #quotaFilter active luminance > track.
      if (theme === 'dark') {
        await showView(page, 'cost');
        await settle(page);
        const costDark = await page.evaluate(() => {
          const parseRgb = str => (str.match(/\d+(\.\d+)?/g) || []).slice(0, 3).map(Number);
          const luma = ([r = 0, g = 0, b = 0]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
          const axis = document.querySelector('[data-cost-page] .text-cost-muted');
          const card = document.querySelector('[data-cost-page] .shadow-card');
          return {
            axisColor: axis ? getComputedStyle(axis).color : null,
            axisLuma: axis ? Math.round(luma(parseRgb(getComputedStyle(axis).color))) : null,
            cardLuma: card ? Math.round(luma(parseRgb(getComputedStyle(card).backgroundColor))) : null,
          };
        });
        if (costDark.axisLuma !== null && costDark.cardLuma !== null) {
          assert.ok(costDark.axisLuma - costDark.cardLuma >= 100, `dark cost axis must have clear contrast over dark card (${costDark.axisColor}, luma ${costDark.axisLuma} vs ${costDark.cardLuma})`);
        }
        await showView(page, 'quota');
        await settle(page);
        const filterDark = await page.evaluate(() => {
          const parseRgb = str => (str.match(/\d+(\.\d+)?/g) || []).slice(0, 4).map(Number);
          const composite = (fg, bg) => {
            const a = fg.length >= 4 ? fg[3] : 1;
            return [0, 1, 2].map(i => fg[i] * a + bg[i] * (1 - a));
          };
          const luma = ([r = 0, g = 0, b = 0]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
          const panel = parseRgb(getComputedStyle(document.querySelector('.panel-frame')).backgroundColor);
          const track = document.querySelector('#quotaFilter');
          const ind = document.querySelector('#quotaFilter .motion-indicator');
          if (!track || !ind) return null;
          const trackRgb = composite(parseRgb(getComputedStyle(track).backgroundColor), panel);
          const indRgb = composite(parseRgb(getComputedStyle(ind).backgroundColor), trackRgb);
          return { trackLuma: Math.round(luma(trackRgb)), indLuma: Math.round(luma(indRgb)) };
        });
        if (filterDark) {
          assert.ok(filterDark.indLuma > filterDark.trackLuma + 8, `dark #quotaFilter active pill must be lighter than track (${JSON.stringify(filterDark)})`);
        }

        // Dark dialog <Segmented>: verify dialog --track/--thumb rebinding produces thumb > dialog > track luminance.
        await showView(page, 'settings');
        await settle(page);
        await page.locator('[data-settings-page] [role="tab"]', { hasText: '常规' }).click();
        await settle(page);
        await page.locator('[data-profile-summary] button', { hasText: '编辑资料' }).click();
        await page.locator('[role="dialog"]').waitFor();
        await settle(page);
        const dialogDark = await page.evaluate(() => {
          const parseRgb = str => (str.match(/\d+(\.\d+)?/g) || []).slice(0, 4).map(Number);
          const composite = (fg, bg) => {
            const a = fg.length >= 4 ? fg[3] : 1;
            return [0, 1, 2].map(i => fg[i] * a + bg[i] * (1 - a));
          };
          const luma = ([r = 0, g = 0, b = 0]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
          const dlg = document.querySelector('[role="dialog"]');
          const tablist = dlg?.querySelector('[role="tablist"]');
          const thumb = tablist?.querySelector('.bg-thumb');
          if (!dlg || !tablist || !thumb) return null;
          const dlgRgb = parseRgb(getComputedStyle(dlg).backgroundColor);
          const trackRgb = composite(parseRgb(getComputedStyle(tablist).backgroundColor), dlgRgb);
          const thumbRgb = composite(parseRgb(getComputedStyle(thumb).backgroundColor), trackRgb);
          return {
            dialogLuma: Math.round(luma(dlgRgb)),
            trackLuma: Math.round(luma(trackRgb)),
            thumbLuma: Math.round(luma(thumbRgb)),
          };
        });
        await page.keyboard.press('Escape');
        await page.locator('[role="dialog"]').waitFor({ state: 'hidden' });
        assert.ok(dialogDark, 'dark dialog segmented control must render');
        assert.ok(
          dialogDark.thumbLuma > dialogDark.dialogLuma && dialogDark.dialogLuma > dialogDark.trackLuma,
          `dark dialog segmented must satisfy thumb > dialog > track luminance (${JSON.stringify(dialogDark)})`
        );
      }
    }

    // 6. motion=reduced: segmented indicator snaps immediately without multi-frame glide.
    await page.evaluate(() => window.uiMotion.setPreference('reduced'));
    await showView(page, 'usage');
    await settle(page);
    const reducedResult = await page.evaluate(async () => {
      const list = document.querySelector('[data-usage-periods] [role="tablist"]');
      const tabs = [...list.querySelectorAll('[role="tab"]')];
      const targetTab = tabs.find(t => t.getAttribute('aria-selected') !== 'true');
      const getLeft = () => {
        const pill = list.querySelector('.bg-thumb');
        return pill ? Math.round(pill.getBoundingClientRect().left) : null;
      };
      const before = getLeft();
      const targetLeft = Math.round(targetTab.getBoundingClientRect().left);
      targetTab.click();
      await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
      const after2Frames = getLeft();
      return { before, targetLeft, after2Frames };
    });
    assert.ok(Math.abs(reducedResult.after2Frames - reducedResult.targetLeft) <= 2, `reduced motion segmented pill must snap without sliding (${JSON.stringify(reducedResult)})`);

    // 7. motion=off: zero CSS transition leaks across ALL visible interactive elements.
    await page.evaluate(() => window.uiMotion.setPreference('off'));
    await showView(page, 'quota');
    await settle(page);
    const motionLeaks = await page.evaluate(() => {
      const leaks = [];
      const els = [...document.querySelectorAll('a, button, input, select, [role="tab"], [role="radio"], [role="switch"], [role="combobox"], .quota-card, [data-widget-bg], .titlebar-status, .brand, .profile-avatar')];
      for (const el of els) {
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const cs = getComputedStyle(el);
        const durs = cs.transitionDuration.split(',').map(v => parseFloat(v) || 0);
        if (durs.some(d => d > 0) && cs.transitionProperty !== 'none') {
          leaks.push({ tag: el.tagName, cls: String(el.className || '').slice(0, 48), prop: cs.transitionProperty, dur: cs.transitionDuration });
        }
      }
      const resizer = document.querySelector('.sidebar-resizer');
      if (resizer) {
        const cs = getComputedStyle(resizer, '::after');
        const durs = cs.transitionDuration.split(',').map(v => parseFloat(v) || 0);
        if (durs.some(d => d > 0) && cs.transitionProperty !== 'none') {
          leaks.push({ tag: '::after', cls: 'sidebar-resizer', prop: cs.transitionProperty, dur: cs.transitionDuration });
        }
      }
      return leaks;
    });
    assert.deepEqual(motionLeaks, [], 'motion=off must disable transitions globally without leaks: ' + JSON.stringify(motionLeaks.slice(0, 6)));
    assert.deepEqual(errors, [], 'zero uncaught page errors');
    console.log('PASS: desktop polish — smooth surfaces, Apple typography, dark track contrast, chart completeness, and motion=off.');
  } finally {
    await app.close();
    await cleanup(root);
  }
})().catch(err => {
  console.error(err.stack);
  process.exitCode = 1;
});
