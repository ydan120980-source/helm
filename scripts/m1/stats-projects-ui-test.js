'use strict';
/* global document, getComputedStyle */
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { _electron: electron } = require('playwright');
const { roots } = require('../../src/m1/policy');
const { normalize } = require('../../src/m1/normalize');
const { Store, atomic } = require('../../src/m1/store');
const { fixtures } = require('../../tests/m1/fixtures');
const { cleanup, keepVisible, settle, showView, until } = require('./ui-settle');
const usageUi = require('./usage-ui-helpers');

function git(cwd, ...args) {
  return execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', windowsHide: true });
}

function seedGitRepo(base) {
  const mainRepo = path.join(base, 'demo-repo');
  const wtRepo = path.join(base, 'demo-repo-wt');
  fs.mkdirSync(path.join(mainRepo, 'src'), { recursive: true });
  fs.mkdirSync(path.join(mainRepo, 'docs'), { recursive: true });
  fs.mkdirSync(path.join(mainRepo, 'tests'), { recursive: true });

  execFileSync('git', ['init', '-b', 'main', mainRepo], { windowsHide: true });
  git(mainRepo, 'config', 'user.name', 'Test User');
  git(mainRepo, 'config', 'user.email', 'test@example.com');

  fs.writeFileSync(path.join(mainRepo, 'package.json'), JSON.stringify({
    name: 'demo-repo',
    description: 'Phase 4 E2E demo workspace',
    scripts: { test: 'node --test tests/*.test.js' },
    dependencies: { react: '^19.0.0' },
    devDependencies: { tailwindcss: '^4.0.0', typescript: '^5.8.0' },
  }, null, 2));
  fs.writeFileSync(path.join(mainRepo, 'README.md'), '# Demo Repo\n\nEnd-to-end verification workspace.');
  fs.writeFileSync(path.join(mainRepo, 'docs', 'PLAN.md'), '# Roadmap\n\n- Step A\n- Step B');
  fs.writeFileSync(path.join(mainRepo, 'src', 'app.ts'), 'export const version = 1;\n');
  fs.writeFileSync(path.join(mainRepo, 'tests', 'app.test.js'), 'export {};\n');

  git(mainRepo, 'add', 'package.json', 'README.md', 'docs/PLAN.md', 'src/app.ts', 'tests/app.test.js');
  git(mainRepo, 'commit', '-m', 'feat: bootstrap demo repo');

  git(mainRepo, 'checkout', '-b', 'feat/ui-sync');
  fs.writeFileSync(path.join(mainRepo, 'src', 'panel.ts'), 'export const panel = true;\n');
  git(mainRepo, 'add', 'src/panel.ts');
  git(mainRepo, 'commit', '-m', 'feat: add sync panel');
  git(mainRepo, 'checkout', 'main');
  git(mainRepo, 'merge', '--no-ff', 'feat/ui-sync', '-m', 'merge feat/ui-sync');

  git(mainRepo, 'worktree', 'add', '-b', 'codex/agent-alpha', wtRepo, 'main');
  fs.writeFileSync(path.join(mainRepo, 'src', 'app.ts'), 'export const version = 2;\n');
  fs.writeFileSync(path.join(wtRepo, 'src', 'app.ts'), 'export const version = 3;\n');
  return { mainRepo, wtRepo };
}

async function assertNoHorizontalOverflow(page, label) {
  const dims = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  assert(dims.scrollWidth <= dims.innerWidth + 1, `${label}: scrollWidth (${dims.scrollWidth}) > innerWidth (${dims.innerWidth})`);
}

async function assertWithinParent(page, childSel, parentSel, label) {
  const bad = await page.evaluate(([cSel, pSel]) => {
    const out = [];
    for (const child of document.querySelectorAll(cSel)) {
      const parent = child.closest(pSel);
      if (!parent) continue;
      const cr = child.getBoundingClientRect();
      const pr = parent.getBoundingClientRect();
      if (cr.width > 0 && cr.right > pr.right + 1.5) {
        out.push(`${Math.round(cr.right)} > ${Math.round(pr.right)} (${child.textContent?.trim().slice(0, 30) || ''})`);
      }
    }
    return out;
  }, [childSel, parentSel]);
  assert.deepEqual(bad, [], `${label}: overflowed right edge: ${bad.join('; ')}`);
}

async function resizeContent(app, page, w, h) {
  await app.evaluate(({ BrowserWindow }, [width, height]) => {
    BrowserWindow.getAllWindows()[0].setContentSize(width, height);
  }, [w, h]);
  await page.waitForFunction(([width]) => Math.abs(window.innerWidth - width) <= 2, [w]);
  await settle(page);
}

(async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'qd-stats-projects-'));
  const home = path.join(root, 'home');
  const data = path.join(root, 'usage');
  const quota = path.join(root, 'quota');
  fs.mkdirSync(home, { recursive: true });

  const { mainRepo, wtRepo } = seedGitRepo(root);
  fixtures(home);
  const store = new Store(data, roots(home));
  const now = Date.now();

  const r1 = normalize('codex', {
    input_tokens: 12000,
    output_tokens: 2400,
    cached_input_tokens: 4000,
    reasoning_output_tokens: 400,
    total_tokens: 14400,
  }, {
    id: 'e2e-codex-main',
    time: now - 3600 * 1000,
    model: 'gpt-4.1',
    provider: 'openai',
    entry: 'cli',
    session: 'codex-main-session',
  }, store.state.salt);

  const r2 = normalize('claude', {
    input_tokens: 9000,
    output_tokens: 1800,
    cache_read_input_tokens: 2000,
    cache_creation_input_tokens: 500,
    total_tokens: 13300,
  }, {
    id: 'e2e-claude-wt',
    time: now - 1800 * 1000,
    model: 'claude-sonnet-4-5',
    provider: 'anthropic',
    entry: 'cli',
    session: 'claude-wt-session',
  }, store.state.salt);

  store.state.records = { [r1.id]: r1, [r2.id]: r2 };
  store.state.sessions = {
    [r1.sessionKey]: { id: 'codex-main-session', cwd: mainRepo, agent: 'codex', title: 'Main Repo Task' },
    [r2.sessionKey]: { id: 'claude-wt-session', cwd: wtRepo, agent: 'claude', title: 'Worktree Parallel Task' },
  };
  store.state.sequence = 1;
  atomic(path.join(data, 'statistics.json'), store.state);
  store.setEnabled(false);

  const executablePath = process.env.QUOTA_PACKAGED_EXE || require('electron');
  const args = [
    ...(process.env.QUOTA_PACKAGED_EXE ? [] : ['src/quota/main.js']),
    '--usage-data-dir', data,
    '--quota-data-dir', quota,
    '--m1-fixture-root', home,
  ];

  let app;
  try {
    app = await electron.launch({ executablePath, args, timeout: 60000 });
    await keepVisible(app);
    const page = await app.firstWindow();
    const errors = [];
    page.on('pageerror', err => errors.push(err.message));
    page.on('console', msg => {
      if (msg.type() === 'error') errors.push(msg.text());
    });

    // Suite A: Unified 统计 page + bidirectional sync + cross-tab drill-down
    await showView(page, 'usage');
    assert.equal(await page.locator('#windowPage').textContent(), '统计 · 用量');
    await usageUi.agent(page, 'codex');
    await usageUi.period(page, '30');

    await showView(page, 'cost');
    assert.equal(await page.locator('#windowPage').textContent(), '统计 · 费用');
    await until(page, () => Boolean(document.querySelector('[data-stats-filters]')?.textContent?.includes('Codex')));
    assert.equal(await page.evaluate(() => window.costHost.state().period), '30', 'Cost host received synced 30-day period from Usage');
    assert.equal(
      (await page.locator('[data-usage-periods] [role="tab"][aria-selected="true"]').innerText()).trim(),
      '30 天',
      'Unified period tab remains selected at 30 天',
    );
    await page.locator('[data-stats-filters]').getByRole('button', { name: '重置筛选', exact: true }).click();
    await settle(page);
    assert.equal(await page.locator('[data-stats-filters]').count(), 0);

    await showView(page, 'usage');
    await usageUi.calendarCells(page).last().click();
    await page.locator('[data-usage-day]').waitFor({ state: 'visible' });
    await page.locator('[data-usage-day]').getByRole('button', { name: /查看当日费用/ }).click();
    await page.waitForFunction(() => document.querySelector('[data-stats-page]')?.dataset.statsTab === 'cost');
    await until(page, () => Boolean(document.querySelector('[data-stats-filters]')?.textContent?.includes('日期')));
    await page.locator('[data-stats-filters]').getByRole('button', { name: /在用量页查看当日明细/ }).click();
    await page.waitForFunction(() => document.querySelector('[data-stats-page]')?.dataset.statsTab === 'usage');
    await settle(page);

    // SubTabs switching under full & reduced motion modes + flush-right 估算 alignment
    for (const mode of ['system', 'reduced']) {
      await page.evaluate(pref => window.uiMotion.setPreference(pref), mode);
      const tabEvents = await page.evaluate(() => {
        window.__statsTabEvents = [];
        window.__onStatsTabTest = e => window.__statsTabEvents.push(e.detail);
        window.addEventListener('stats-tab-change', window.__onStatsTabTest);
        return true;
      });
      assert.equal(tabEvents, true);
      await page.locator('[data-stats-page] [role="tablist"]').first().getByRole('tab', { name: '费用', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('[data-stats-page]')?.dataset.statsTab === 'cost');
      assert.equal(await page.locator('#windowPage').textContent(), '统计 · 费用');
      await settle(page);
      await page.locator('[data-stats-page] [role="tablist"]').first().getByRole('tab', { name: '用量', exact: true }).click();
      await page.waitForFunction(() => document.querySelector('[data-stats-page]')?.dataset.statsTab === 'usage');
      assert.equal(await page.locator('#windowPage').textContent(), '统计 · 用量');
      await settle(page);
      const fired = await page.evaluate(() => {
        window.removeEventListener('stats-tab-change', window.__onStatsTabTest);
        return window.__statsTabEvents;
      });
      assert.deepEqual(fired, ['cost', 'usage']);
    }
    await page.evaluate(() => window.uiMotion.setPreference('system'));
    await page.locator('[data-usage-clients]').first().waitFor({ state: 'visible' });
    const costAlignOk = await page.evaluate(() => {
      const cells = [...document.querySelectorAll('[data-usage-clients] .usage-clients-row > span:last-child, [data-usage-clients] tbody tr td:last-child > span')];
      return cells.length > 0 && cells.every(el => {
        const s = getComputedStyle(el);
        return s.display === 'flex' && s.justifyContent === 'flex-end';
      });
    });
    assert.equal(costAlignOk, true, 'Usage clients cost column uses flush-right flex container');

    // Suite B: Full-bleed IDE 项目 workbench (1280x860 & 960x720, light & dark)
    await resizeContent(app, page, 1280, 860);
    await showView(page, 'projects');
    await page.locator('[data-projects-page]').waitFor({ state: 'visible' });

    // Full-bleed shell, auto-collapsed main left sidebar & zero legacy <Projects /> flash while on overview/loading
    assert.equal(await page.evaluate(() => document.body.classList.contains('projects-workbench')), true, 'projects-workbench body class enabled');
    assert.equal(await page.evaluate(() => document.body.classList.contains('sidebar-collapsed')), true, 'Main left sidebar auto-collapses when entering Projects page');
    assert.equal(await page.locator('#summaryPanel').isVisible(), false, 'Right summary panel hidden in full-bleed Projects workbench');
    assert.equal(await page.locator('[data-cost-projects]').count(), 0, 'Legacy <Projects /> must not mount while on overview');
    const widthFillRatio = await page.evaluate(() => {
      const mainRect = document.getElementById('main').getBoundingClientRect();
      const wbRect = document.querySelector('[data-projects-page]').getBoundingClientRect();
      return wbRect.width / Math.max(1, mainRect.width);
    });
    assert(widthFillRatio >= 0.85, `Projects workbench must fill >=85% of main width (got ${(widthFillRatio * 100).toFixed(1)}%)`);

    // Open ProjectSwitcher dropdown & select demo-repo
    await page.locator('[data-project-switcher]').click();
    await until(page, () => document.querySelectorAll('[data-project-nav]').length > 0);
    const searchFillOk = await page.evaluate(() => {
      const bar = document.querySelector('.pj-switcher-panel .ff-search-filled');
      const inner = bar?.querySelector('.ring-1');
      if (!bar || !inner) return false;
      return Math.abs(bar.getBoundingClientRect().width - inner.getBoundingClientRect().width) <= 4;
    });
    assert.equal(searchFillOk, true, 'SearchField filled variant spans full width of switcher without w-72 split box');
    const projectItem = page.locator('[data-project-nav]').filter({ hasText: 'demo-repo' }).first();
    await projectItem.waitFor({ state: 'visible' });
    assert.match(await projectItem.textContent(), /WT 2/);
    await projectItem.click();
    await settle(page);

    // 1. 概览与文档: Docs/README + Stack/Tree + Plans/Tests sub-tabs
    await until(page, () => Boolean(document.querySelector('[data-project-overview]')));
    await until(page, () => Boolean(document.querySelector('[data-project-overview] [data-markdown]')?.textContent?.includes('End-to-end verification workspace')));
    const docsText = await page.locator('[data-project-overview]').innerText();
    assert(docsText.includes('docs/PLAN.md'), 'Overview doc list includes docs/PLAN.md');
    await assertNoHorizontalOverflow(page, 'Projects Overview Docs 1280');

    await page.locator('[data-project-overview] [role="tab"]', { hasText: '架构与技术栈' }).click();
    await until(page, () => Boolean(document.querySelector('[data-project-overview]')?.textContent?.includes('Tailwind CSS')));
    const stackText = await page.locator('[data-project-overview]').innerText();
    assert(stackText.includes('React'), 'Stack includes React');
    assert(stackText.includes('Tailwind CSS'), 'Stack includes Tailwind CSS');
    await assertNoHorizontalOverflow(page, 'Projects Overview Stack 1280');

    await page.locator('[data-project-overview] [role="tab"]', { hasText: '计划与测试' }).click();
    await until(page, () => Boolean(document.querySelector('[data-project-overview]')?.textContent?.includes('npm run test')));
    await assertWithinParent(page, '.pj-test-row', '.pj-pane-scroll', 'Overview test rows');
    await assertNoHorizontalOverflow(page, 'Projects Overview Plans 1280');

    // 2. Git 与工作树 -> 提交图谱 + FileTree -> SplitDiff geometry + zero giant conflict banner + zero header wrap / ref overlap
    const leftRailTabs = page.locator('[data-projects-page] [role="tablist"][aria-label="项目工作台视图"]');
    const gitSubTabs = page.locator('[data-project-git-nav]');
    await leftRailTabs.getByRole('tab', { name: /Git 与工作树/ }).click();
    await gitSubTabs.getByRole('tab', { name: /提交图谱/ }).click();
    await until(page, () => document.querySelectorAll('[data-commit-row]').length >= 3);
    assert.equal(await page.locator('[data-project-git] .ff-banner, [data-project-git] [role="status"]').filter({ hasText: '重叠' }).count(), 0, 'No giant warning banner wall in 提交图谱');
    await gitSubTabs.getByRole('tab', { name: /并行任务与冲突.*冲突/ }).waitFor({ state: 'visible' });

    const graphHeaderHeight = await page.locator('.pj-graph-header').evaluate(el => el.getBoundingClientRect().height);
    assert(graphHeaderHeight <= 38, `GitGraph header wrapped vertically (${graphHeaderHeight}px > 38px)`);
    const refCollisions = await page.evaluate(() => {
      const bad = [];
      for (const row of document.querySelectorAll('[data-commit-row]')) {
        const refs = row.querySelector('[data-graph-cell="refs"]');
        const sha = row.querySelector('[data-graph-cell="sha"]');
        if (!refs || !sha) continue;
        const rr = refs.getBoundingClientRect();
        const sr = sha.getBoundingClientRect();
        if (rr.right > sr.left + 1.5) bad.push(`${Math.round(rr.right)} > ${Math.round(sr.left)}`);
      }
      return bad;
    });
    assert.deepEqual(refCollisions, [], `GitGraph refs collided with SHA: ${refCollisions.join(', ')}`);

    await page.locator('[data-commit-row]').last().click();
    await until(page, () => document.querySelectorAll('[data-file-tree-row]').length > 0);
    await page.locator('[data-file-tree-row]').first().click();
    await page.locator('[data-split-diff]').waitFor({ state: 'visible' });
    const diffWidth = await page.locator('[data-split-diff]').evaluate(el => el.getBoundingClientRect().width);
    assert(diffWidth >= 420, `SplitDiff width should be >= 420px at 1280x860 (got ${Math.round(diffWidth)}px)`);
    await page.locator('[data-split-diff]').getByRole('tab', { name: '行内', exact: true }).click();
    await page.locator('[data-split-diff] [data-diff]').waitFor({ state: 'visible' });
    await page.locator('[data-split-diff]').getByRole('tab', { name: '并排', exact: true }).click();
    await assertNoHorizontalOverflow(page, 'Projects 提交图谱 1280');

    // 3. 并行任务与冲突 -> Multi-Agent Conflict Detection Matrix -> live SplitDiff on click
    await gitSubTabs.getByRole('tab', { name: /并行任务与冲突/ }).click();
    await page.locator('[data-worktree-conflict="dirty-overlap"]').waitFor({ state: 'visible' });
    await page.locator('.pj-matrix-summary').waitFor({ state: 'visible' });
    assert(await page.locator('.pj-matrix-wt-cell').count() >= 2, 'Conflict matrix renders colliding worktree cells');
    assert.match(await page.locator('[data-worktree-conflict="dirty-overlap"]').innerText(), /src\/app\.ts/);
    assert.equal(await page.locator('[data-worktree-card]').count(), 2);
    await assertNoHorizontalOverflow(page, 'Projects Worktrees 1280');

    await page.locator('[data-worktree-conflict="dirty-overlap"]').getByRole('button', { name: '对比 Diff', exact: true }).click();
    await until(page, () => Boolean(document.querySelector('[data-split-diff]')?.textContent?.includes('version')));
    await assertNoHorizontalOverflow(page, 'Projects 工作区变更 1280');

    // 4. GitHub tab (no overflow)
    await leftRailTabs.getByRole('tab', { name: 'GitHub', exact: true }).click();
    await page.locator('[data-project-github]').waitFor({ state: 'visible' });
    await assertWithinParent(page, '.pj-gh-row', '.pj-pane-scroll', 'GitHub master rows');
    await assertNoHorizontalOverflow(page, 'Projects GitHub 1280');

    // 5. Dark mode + narrow 960x720 responsiveness sweep on Projects
    await page.locator('#theme').click();
    await page.waitForFunction(() => document.body.classList.contains('dark'));
    await resizeContent(app, page, 960, 720);
    for (const pattern of [/概览与文档/, /Git 与工作树/, /空间与产物/, /GitHub/]) {
      await leftRailTabs.getByRole('tab', { name: pattern }).click();
      await settle(page);
      await assertNoHorizontalOverflow(page, `Projects Dark 960 (${pattern})`);
    }
    await leftRailTabs.getByRole('tab', { name: /Git 与工作树/ }).click();
    for (const pattern of [/提交图谱/, /工作区改动/, /并行任务与冲突/]) {
      await gitSubTabs.getByRole('tab', { name: pattern }).click();
      await settle(page);
      await assertNoHorizontalOverflow(page, `Projects Git SubView Dark 960 (${pattern})`);
    }
    await resizeContent(app, page, 1280, 860);
    await page.locator('#theme').click();
    await page.waitForFunction(() => !document.body.classList.contains('dark'));

    // 6. 会话与预算 tab + bidirectional Sessions <-> Projects round-trip
    await leftRailTabs.getByRole('tab', { name: '会话与预算', exact: true }).click();
    await page.locator('[data-project-sessions-budget]').waitFor({ state: 'visible' });
    await page.locator('[data-cost-projects]').waitFor({ state: 'visible' });
    await until(page, () => document.querySelectorAll('[data-project-session-list] .ff-side-row').length >= 2);
    await assertNoHorizontalOverflow(page, 'Projects Sessions & Budget 1280');

    await page.locator('[data-project-sessions-budget]').getByRole('button', { name: '在会话页筛选此项目', exact: true }).click();
    await page.waitForFunction(() => document.getElementById('main').dataset.currentView === 'sessions');
    await until(page, () => document.querySelectorAll('[data-session-group]').length > 0);
    await page.getByRole('button', { name: '在项目页查看 demo-repo' }).first().click();
    await page.waitForFunction(() => document.getElementById('main').dataset.currentView === 'projects');

    assert.deepEqual(errors, []);
    console.log('PASS: unified 统计 bidirectional sync, full-bleed IDE 项目 workbench (docs, Git graph, FileTree->SplitDiff, Worktree conflicts, GitHub, dark/960px zero overflow) and 会话↔项目 linkage.');
  } finally {
    if (app) await app.close().catch(() => {});
    try { execFileSync('git', ['-C', path.join(root, 'demo-repo'), 'worktree', 'prune'], { windowsHide: true }); } catch { /* best-effort */ }
    await cleanup(root);
  }
})().catch(error => {
  console.error(error.stack);
  process.exitCode = 1;
});
