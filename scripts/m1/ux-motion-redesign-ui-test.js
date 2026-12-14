'use strict';
/* global document, getComputedStyle, innerWidth */
// Comprehensive automated UI, layout, interaction, and Apple-motion test suite:
// Part A (Electron real app): Compact Breakdown (zero vertical bloat & 0px hover jump),
//   single date pill dedup, Session Reader right rail compactness, and motion modes.
// Part B (Playwright Chromium + loopback UI assets): Redesigned Request Logs (Kit AgentFilter,
//   zero column collisions at wide/narrow & light/dark, detail sheet for any agent),
//   Projects pinned left menu + GitHub remote search, inspect, file preview & local import.
const http = require('node:http');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert/strict');
const { _electron: electron, chromium } = require('playwright');
const { seed } = require('../../tests/m1/ui-style-fixture');
const { Store, atomic } = require('../../src/m1/store');
const { normalize } = require('../../src/m1/normalize');
const { settle, keepVisible, isolatePointer, showView, cleanup, until } = require('./ui-settle');
const c = require('./cost-ui-helpers');

const DESIGN_ROOT = path.resolve(__dirname, '../../design/desktop-reference');
const SRC_M1_ROOT = path.resolve(__dirname, '../../src/m1');
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2',
};

function startLoopbackUi(snapshot) {
  const libMap = {
    '/src/m1/snapshot-codec.js': 'snapshot-codec.js',
    '/src/quota/connection-state.js': '../quota/connection-state.js',
    '/src/m1/insights-math.js': 'insights-math.js',
    '/src/m1/usage-math.js': 'usage-math.js',
    '/src/m1/agent-catalog.js': 'agent-catalog.js',
    '/src/m1/pricing-labels.js': 'pricing-labels.js',
    '/src/m1/cost-table.js': 'cost-table.js',
    '/src/m1/cost-insights.js': 'cost-insights.js',
  };
  const server = http.createServer((req, res) => {
    const pathname = decodeURIComponent(new URL(req.url, 'http://127.0.0.1').pathname);
    if (pathname === '/usage-data.js') {
      res.writeHead(200, { 'Content-Type': MIME['.js'] });
      return res.end('window.previewUsage=' + JSON.stringify(snapshot).replace(/</g, '\\u003c') + ';');
    }
    if (libMap[pathname]) {
      res.writeHead(200, { 'Content-Type': MIME['.js'] });
      return fs.createReadStream(path.resolve(SRC_M1_ROOT, libMap[pathname])).pipe(res);
    }
    const rel = pathname === '/' ? 'index.html' : pathname.slice(1);
    const full = path.resolve(DESIGN_ROOT, rel);
    if (!full.startsWith(DESIGN_ROOT + path.sep) || !fs.existsSync(full) || !fs.statSync(full).isFile()) {
      res.writeHead(404);
      return res.end();
    }
    res.writeHead(200, { 'Content-Type': MIME[path.extname(full)] || 'application/octet-stream' });
    return fs.createReadStream(full).pipe(res);
  });
  return new Promise(resolve => {
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      resolve({ server, url: `http://127.0.0.1:${addr.port}` });
    });
  });
}

(async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'quotadock-ux-test-'));
  const home = path.join(root, 'home');
  const usage = path.join(root, 'usage');
  const quota = path.join(root, 'quota');
  fs.mkdirSync(quota, { recursive: true });
  seed(home, usage);

  const store = new Store(usage);
  const now = Date.now();
  const sampleRecords = [
    { agent: 'antigravity', model: 'gemini-4-neon-high', provider: 'google', inT: 2381, outT: 3671, cacheR: 495900, dur: 40400, ft: 8000 },
    { agent: 'deepseek', model: 'deepseek-v4.1-flash', provider: 'deepseek', inT: 4445, outT: 890, cacheR: 220100, dur: 11600, ft: 3500 },
    { agent: 'codex', model: 'gpt-6.1-sol', provider: 'openai', inT: 12000, outT: 2400, cacheR: 180000, dur: 22600, ft: 2900 },
  ];
  for (let i = 0; i < sampleRecords.length; i++) {
    const s = sampleRecords[i];
    const r = normalize(
      s.agent,
      { input_tokens: s.inT, output_tokens: s.outT, cache_read_input_tokens: s.cacheR, cache_creation_input_tokens: 0, reasoning_output_tokens: 120 },
      { id: 'ux-rec-' + i, time: now - i * 60000, model: s.model, provider: s.provider, entry: 'cli' },
      store.state.salt,
      'exclusive',
    );
    r.durationMs = s.dur;
    r.firstTokenMs = s.ft;
    store.state.records[r.id] = r;
    store.setPrice({ provider: s.provider, model: s.model, inputUncached: 1.5, output: 8, cacheRead: 0.15, cacheWrite: 2 });
  }
  atomic(path.join(usage, 'statistics.json'), store.state);
  const previewSnapshot = store.snapshot();

  const errors = [];
  let app = null;
  let browser = null;
  let loopback = null;
  try {
    // ── Part A: Native Electron app verification ───────────────────────────
    app = await electron.launch({
      executablePath: process.env.QUOTA_PACKAGED_EXE || require('electron'),
      args: [
        ...(process.env.QUOTA_PACKAGED_EXE ? [] : ['src/quota/main.js']),
        '--usage-data-dir', usage,
        '--quota-data-dir', quota,
        '--m1-fixture-root', home,
        '--force-device-scale-factor=1.25',
      ],
      timeout: 60000,
    });
    await keepVisible(app);
    await isolatePointer(app);
    const page = await app.firstWindow();
    page.on('pageerror', e => errors.push('electron pageerror: ' + e.message));

    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1280, 860));
    await settle(page);

    // A1. Compact Breakdown + 0px layout jump on hover + floating portal TipCard + CostTable sparkline 0 overlap
    await c.openCost(page);
    await c.group(page, 'model');
    const sparkOverlap = await page.evaluate(() => {
      const rows = [...document.querySelectorAll('[data-row-key]')];
      const bad = [];
      for (const row of rows) {
        const spark = row.querySelector('[data-cost-row-spark]');
        const btn = row.querySelector('button[aria-label*="费用详情"], button[aria-label*="展开全部"]');
        if (spark && btn && getComputedStyle(spark).display !== 'none') {
          const sBox = spark.getBoundingClientRect();
          const bBox = btn.getBoundingClientRect();
          if (sBox.width > 0 && bBox.width > 0 && sBox.right > bBox.left + 1) {
            bad.push({ key: row.dataset.rowKey, sparkRight: sBox.right, btnLeft: bBox.left });
          }
        }
      }
      return bad;
    });
    assert.deepEqual(sparkOverlap, [], 'CostTable sparkline must never overlap chevron button: ' + JSON.stringify(sparkOverlap));
    const detail = await c.openDetail(page, 'gemini-4-neon-high');
    const breakdown = detail.locator('[data-breakdown]');
    await breakdown.waitFor();
    const boxBefore = await breakdown.boundingBox();
    assert(boxBefore && boxBefore.height < 210, 'compact Breakdown height < 210px, got ' + boxBefore?.height);

    await detail.locator('[data-breakdown-row="output"]').hover();
    await until(page, () => document.querySelector('[data-cost-detail] [data-breakdown]')?.getAttribute('data-active') === 'output');
    const boxDuring = await breakdown.boundingBox();
    assert(Math.abs(boxDuring.height - boxBefore.height) <= 1, 'Breakdown hover must not jump height: before=' + boxBefore.height + ' during=' + boxDuring.height);
    assert(await page.locator('[data-ui-portal] [role="tooltip"]').isVisible(), 'floating TipCard renders in portal');
    await c.closeDetail(page);

    // A2. Single selected day deduplicates range + day into ONE filter pill
    await showView(page, 'stats');
    await page.evaluate(() => {
      const today = window.costHost.today();
      window.usageHost.set({ selectedDay: today, trendRange: { start: today, end: today } });
      window.costHost.set({ custom: { from: today, to: today } });
    });
    await settle(page);
    const dayPills = await page.locator('[data-stats-filters] button').evaluateAll(btns =>
      btns.map(b => (b.textContent || '').trim()).filter(t => /\d{4}-\d{2}-\d{2}/.test(t)),
    );
    assert.equal(dayPills.length, 1, 'single selected day must show exactly one date pill, got ' + JSON.stringify(dayPills));

    // A2b. Unified Stats Summary rail opens via titlebar 概要 button on ALL 3 tabs (Usage, Cost, Request Logs) and links across tabs
    if ((await page.locator('#summaryPanel').getAttribute('data-open')) !== 'true') {
      await page.locator('#windowSummary').click();
    }
    await page.locator('#summaryPanel [data-stats-summary-tabs]').waitFor();
    await page.locator('#summaryPanel [data-stats-summary-tabs]').getByRole('tab', { name: '请求日志' }).click();
    await until(page, () => document.querySelector('[data-stats-page]')?.getAttribute('data-stats-tab') === 'logs');
    assert(await page.locator('#summaryPanel [data-summary-card]').isVisible(), 'Unified Stats summary stays visible on Request Logs tab');
    await page.locator('#summaryPanel [data-stats-summary-tabs]').getByRole('tab', { name: '费用' }).click();
    await until(page, () => document.querySelector('[data-stats-page]')?.getAttribute('data-stats-tab') === 'cost');
    await page.locator('#summaryPanel [data-stats-summary-tabs]').getByRole('tab', { name: '用量' }).click();
    await until(page, () => document.querySelector('[data-stats-page]')?.getAttribute('data-stats-tab') === 'usage');
    await page.locator('#windowSummary').click();

    // A3. Session Detail Sheet compact Breakdown
    await showView(page, 'sessions');
    await page.locator('[data-session] [data-session-detail-open] button').first().click();
    await page.locator('[data-session-detail] [data-breakdown]').waitFor();
    const sessBreakdownBox = await page.locator('[data-session-detail] [data-breakdown]').boundingBox();
    assert(sessBreakdownBox && sessBreakdownBox.height < 210, 'session detail Breakdown stays compact (<210px), got ' + sessBreakdownBox?.height);
    await page.keyboard.press('Escape');

    await app.close();
    app = null;

    // ── Part B: Chromium UI verification for Request Logs + Projects/GitHub ─
    loopback = await startLoopbackUi(previewSnapshot);
    try {
      browser = await chromium.launch({ channel: 'msedge', headless: true });
    } catch {
      browser = await chromium.launch({ channel: 'chrome', headless: true });
    }
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 860 } });
    const web = await ctx.newPage();
    web.on('pageerror', e => errors.push('chromium pageerror: ' + e.message));

    await web.addInitScript(() => {
      const branches = Array.from({ length: 45 }, (_, i) => ({
        name: 'refs/heads/feat-' + i,
        shortName: 'feat-' + i,
        remote: false,
        current: i === 0,
        head: 'abc' + i,
        upstream: null,
        ahead: 0,
        behind: 0,
        worktreeId: null,
        lastCommitAt: new Date().toISOString(),
      }));
      const worktrees = Array.from({ length: 8 }, (_, i) => ({
        id: 'wt-' + i,
        path: 'E:/demo/wt-' + i,
        name: 'wt-' + i,
        branch: 'feat-' + i,
        head: 'abc' + i,
        detached: false,
        isMain: i === 0,
        locked: false,
        prunable: false,
        dirtyFiles: [],
        stagedCount: 0,
        unstagedCount: 0,
        untrackedCount: 0,
        unmergedFiles: [],
        ahead: 0,
        behind: 0,
        baseChangedFiles: [],
      }));
      window.__clonedRepos = [];
      window.projectBridge = {
        list: async () => ({
          ok: true,
          projects: [{
            id: 'p1', name: 'demo-repo', root: 'E:/demo/wt-0', commonDir: 'E:/demo/.git', source: 'manual',
            isGit: true, branch: 'feat-0', worktreeCount: worktrees.length, dirtyCount: 0, conflictCount: 0,
            ahead: 0, behind: 0, remoteRepo: 'demo/repo', worktreePaths: worktrees.map(w => w.path), latestSessionAt: null,
          }],
        }),
        add: async () => ({ ok: true, canceled: true, projects: [] }),
        cloneGithub: async repo => {
          window.__clonedRepos.push(repo);
          return {
            ok: true,
            projectId: 'p-cloned',
            localPath: 'E:/demo/' + repo.split('/')[1],
            projects: [{
              id: 'p-cloned', name: repo.split('/')[1], root: 'E:/demo/' + repo.split('/')[1], commonDir: null, source: 'manual',
              isGit: true, branch: 'main', worktreeCount: 1, dirtyCount: 0, conflictCount: 0,
              ahead: 0, behind: 0, remoteRepo: repo, worktreePaths: ['E:/demo/' + repo.split('/')[1]], latestSessionAt: null,
            }],
          };
        },
        remove: async () => ({ ok: true, projects: [] }),
        overview: async () => ({
          ok: true,
          overview: { projectId: 'p1', name: 'demo-repo', root: 'E:/demo/wt-0', description: 'Demo', stack: [], languages: [], tree: [], docs: [], plans: [], tests: [], totalFiles: 12, scannedAt: new Date().toISOString() },
        }),
        readDoc: async () => ({ ok: false, error: 'PROJECT_DOC_UNAVAILABLE' }),
        gitState: async () => ({
          ok: true,
          git: {
            isGit: true,
            projectId: 'p1',
            activeWorktreeId: 'wt-0',
            baseBranch: 'feat-0',
            remoteUrl: null,
            remoteRepo: 'demo/repo',
            worktrees,
            conflicts: [],
            branches,
            tags: [],
            stashes: [
              {
                ref: 'stash@{0}',
                message: 'WIP on claude/algo-fix-p0-20261124: checkpoint',
                branch: 'claude/algo-fix-p0-20261124-very-long-branch-name',
                date: new Date().toISOString(),
              },
            ],
            commits: [],
            changes: [],
            fetchedAt: new Date().toISOString(),
          },
        }),
        gitCommit: async () => ({ ok: false, error: 'PROJECT_GIT_FAILED' }),
        gitDiff: async () => ({ ok: false, error: 'PROJECT_GIT_FAILED' }),
        gitFetch: async () => ({ ok: true, message: 'ok' }),
        worktreeCreate: async () => ({ ok: false, error: 'PROJECT_GIT_FAILED' }),
        worktreeRemove: async () => ({ ok: true }),
        githubState: async () => ({ ok: true, github: { available: false, authSource: 'none', login: null, remoteRepo: null, repoInfo: null, myCommits: [], pullRequests: [], issues: [], error: null, fetchedAt: new Date().toISOString() } }),
        githubCreatePr: async () => ({ ok: false, error: 'PROJECT_PR_INVALID' }),
        openFolder: async () => ({ ok: true }),
        openUrl: async () => ({ ok: true }),
      };
      window.githubBridge = {
        get: async () => ({ ok: true, state: { schemaVersion: 'GithubStateV1', configured: true, connection: { status: 'none', login: null, name: null, avatar: null, connectedAt: null, device: null, error: null }, sync: { enabled: false, repository: null, status: 'idle', lastSuccess: null, days: null, error: null, device: null }, repositories: null, repositoriesLoading: false, installUrl: null } }),
        connect: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        cancel: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        disconnect: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        repositories: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        setSync: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        syncNow: async () => ({ ok: false, error: 'GITHUB_NOT_CONFIGURED' }),
        copyCode: async () => false,
        open: async () => true,
        onUpdate: () => () => {},
        searchRepos: async q => ({
          ok: true,
          result: {
            totalCount: 1,
            items: [{
              fullName: 'example/' + q.replace(/\s+/g, '-'),
              description: 'Fast cross-platform desktop tool built with Rust & React',
              htmlUrl: 'https://github.com/example/' + q.replace(/\s+/g, '-'),
              defaultBranch: 'main',
              language: 'Rust',
              stargazersCount: 12450,
              forksCount: 820,
              openIssuesCount: 19,
              topics: ['rust', 'tauri'],
              license: 'MIT',
              private: false,
              pushedAt: new Date().toISOString(),
              ownerLogin: 'example',
            }],
          },
        }),
        inspectRemoteRepo: async fullName => ({
          ok: true,
          repo: {
            fullName,
            description: 'Fast cross-platform desktop tool built with Rust & React',
            homepage: null,
            htmlUrl: 'https://github.com/' + fullName,
            defaultBranch: 'main',
            private: false,
            archived: false,
            stargazersCount: 12450,
            watchersCount: 580,
            forksCount: 820,
            openIssuesCount: 19,
            license: 'MIT',
            topics: ['rust', 'tauri', 'ai-agent'],
            pushedAt: new Date().toISOString(),
            createdAt: new Date().toISOString(),
            languages: [{ name: 'Rust', bytes: 60000, share: 0.6 }, { name: 'TypeScript', bytes: 40000, share: 0.4 }],
            stackHints: ['Rust / Cargo', 'Tauri', 'Node.js / npm'],
            releases: [{ tagName: 'v1.4.0', name: 'v1.4.0', publishedAt: new Date().toISOString(), htmlUrl: 'https://github.com/' + fullName + '/releases/tag/v1.4.0', prerelease: false }],
            contributors: [{ login: 'octocat', avatarUrl: null, contributions: 120, htmlUrl: 'https://github.com/octocat' }],
            tree: [
              { name: 'src', path: 'src', kind: 'dir', fileCount: 2, children: [{ name: 'main.rs', path: 'src/main.rs', kind: 'file' }] },
              { name: 'Cargo.toml', path: 'Cargo.toml', kind: 'file' },
            ],
            totalTreeEntries: 3,
            truncatedTree: false,
            readme: '<div align="center">\n<h1>' + fullName + '</h1>\n<a href="https://example.com/release"><img alt="Version" src="https://example.com/badge.svg"/></a>\n<picture><source media="(prefers-color-scheme: dark)" srcset="https://example.com/dark.svg"/><img alt="Star History" src="https://example.com/light.svg"/></picture>\n</div>\n\n[![RefBadge][ref-img]][ref-url]\n\n<video src="https://example.com/demo.mp4" poster="https://example.com/poster.png"></video>\n\n[ref-img]: https://example.com/ref-badge.svg\n[ref-url]: https://example.com/ref-link\n\nRemote project README preview works cleanly.\n\n' + Array.from({ length: 40 }, (_, i) => `## Section ${i + 1}\n\nParagraph ${i + 1} with enough vertical length to verify smooth README scrolling inside the viewport.`).join('\n\n'),
          },
        }),
        remoteFile: async (_repo, filePath) => ({
          ok: true,
          file: { path: filePath, content: '[package]\nname = "example"\nversion = "1.0.0"\n', truncated: false },
        }),
      };
    });

    await web.goto(loopback.url, { waitUntil: 'domcontentloaded' });
    await web.locator('[data-view="stats"]').waitFor();
    await web.evaluate(() => {
      const syntheticRows = [
        { id: 'r1', timestamp: new Date().toISOString(), agent: 'antigravity', provider: 'google', model: 'gemini-4-neon-high', entry: 'cli', sessionKey: 'antigravity:s1', sessionTitle: 'Configure Agy-Fast Plugin', project: 'token', inputUncached: 2381, output: 3671, reasoning: 520, cacheRead: 495900, cacheWrite: 0, totalTokens: 501952, cacheHitPct: 99.5, costLower: 0.1366, costUpper: 0.1366, firstTokenMs: 8000, durationMs: 40400, decodeTps: 113, e2eTps: 91 },
        { id: 'r2', timestamp: new Date().toISOString(), agent: 'deepseek', provider: 'deepseek', model: 'deepseek-v4.1-flash', entry: 'cli', sessionKey: 'deepseek:s2', sessionTitle: 'Refactor engine', project: 'token', inputUncached: 4445, output: 890, reasoning: 0, cacheRead: 220100, cacheWrite: 0, totalTokens: 225435, cacheHitPct: 98.0, costLower: 0.042, costUpper: 0.042, firstTokenMs: 3500, durationMs: 11600, decodeTps: 110, e2eTps: 77 },
        { id: 'r3', timestamp: new Date().toISOString(), agent: 'cursor', provider: 'anthropic', model: 'claude-4.5-sonnet-very-long-identifier', entry: 'cursor-dashboard', sessionKey: null, sessionTitle: null, project: null, inputUncached: 5400, output: 1180, reasoning: null, cacheRead: 64000, cacheWrite: 1200, totalTokens: 71780, cacheHitPct: 90.6, costLower: 0.0911, costUpper: 0.0911, firstTokenMs: null, durationMs: null, decodeTps: null, e2eTps: null },
      ];
      window.usageBridge = {
        requestLogs: async (q = {}) => {
          const filtered = syntheticRows.filter(r => (!q.agent || q.agent === 'all' || r.agent === q.agent));
          return {
            total: filtered.length,
            page: 1,
            pageSize: 50,
            totalPages: 1,
            providers: 3,
            models: 3,
            agents: [{ id: 'antigravity', count: 1 }, { id: 'deepseek', count: 1 }, { id: 'cursor', count: 1 }],
            rows: filtered,
          };
        },
      };
    });
    await web.locator('[data-view="stats"]').click();
    await web.getByRole('tab', { name: '请求日志' }).click();
    await web.locator('[data-request-logs-table]').waitFor();

    // B1. Kit AgentFilter + zero column overlap + zero overflow (wide & narrow, light & dark)
    assert.equal(await web.locator('[data-request-logs] [data-agent-filter]').count(), 1, 'Request Logs uses Kit AgentFilter');
    for (const [width, height, dark] of [[1280, 860, false], [1280, 860, true], [800, 650, false], [800, 650, true]]) {
      await web.setViewportSize({ width, height });
      await web.evaluate(isDark => { document.body.classList.toggle('dark', isDark); }, dark);
      await web.waitForTimeout(80);
      const geom = await web.evaluate(() => {
        const rows = [...document.querySelectorAll('[data-request-log-row]')];
        const overlaps = [];
        for (const row of rows) {
          const cells = [...row.children].filter(el => getComputedStyle(el).display !== 'none');
          const boxes = cells.map(el => el.getBoundingClientRect());
          for (let i = 0; i < boxes.length - 1; i++) {
            if (boxes[i].right > boxes[i + 1].left + 1) {
              overlaps.push({ row: row.dataset.requestLogRow, i, right: boxes[i].right, nextLeft: boxes[i + 1].left });
            }
          }
        }
        const overflow = document.documentElement.scrollWidth > innerWidth + 1;
        const culprits = overflow ? [...document.querySelectorAll('*')].filter(el => {
          const r = el.getBoundingClientRect();
          return r.width > 0 && r.height > 0 && r.right > innerWidth + 2;
        }).slice(0, 6).map(el => ({ tag: el.tagName, cls: String(el.className).slice(0, 60), right: Math.round(el.getBoundingClientRect().right), innerWidth })) : [];
        return { rowCount: rows.length, overlaps, overflow, culprits };
      });
      assert.equal(geom.rowCount, 3, 'all 3 request log rows render');
      assert.deepEqual(geom.overlaps, [], `zero column collision at ${width}x${height} dark=${dark}`);
      assert.equal(geom.overflow, false, `zero horizontal overflow at ${width}x${height} dark=${dark}: ${JSON.stringify(geom.culprits)}`);
    }

    // B2. Clicking ANY agent row (even sessionKey: null) opens Request Detail Sheet cleanly
    await web.setViewportSize({ width: 1280, height: 860 });
    await web.evaluate(() => document.body.classList.remove('dark'));
    await web.locator('[data-request-log-row="r3"]').click();
    await web.locator('[data-request-log-detail]').waitFor();
    assert(await web.locator('[data-request-log-detail] [data-breakdown]').isVisible(), 'Request detail sheet renders compact Breakdown');
    await web.keyboard.press('Escape');
    await until(web, () => !document.querySelector('[data-request-log-detail]'));

    // B2b. In standalone preview (non-integrated), #summaryPanel stays closed and evicts inner DOM (integrated Part A2b verifies open drawer)
    assert.equal(await web.locator('#summaryPanel').getAttribute('data-open'), 'false', 'Summary panel stays closed in standalone preview');
    assert.equal(await web.locator('#summaryPanel [data-stats-summary-tabs]').count(), 0, 'Closed summary drawer evicts unused DOM in standalone preview');

    // B3. Projects page: unified smooth left rail scroll + Stash pill zero overflow + GitHub Explore scrollable README, images, About sidebar & language select
    await web.locator('[data-view="projects"]').click();
    await web.locator('[data-projects-page]').waitFor();
    await web.locator('[data-projects-rail]').waitFor();
    await web.waitForTimeout(150);

    await web.locator('[data-projects-rail-git]').waitFor();
    const railScroll = await web.evaluate(() => {
      const el = document.querySelector('[data-projects-rail]');
      const git = document.querySelector('[data-projects-rail-git]');
      const truncated = [...el.querySelectorAll('.pj-nav-item span.truncate')]
        .filter(s => s.scrollWidth > s.clientWidth + 2)
        .map(s => s.textContent);
      const scrollHost = git && git.scrollHeight > git.clientHeight ? git : el;
      const beforeTop = scrollHost.scrollTop;
      scrollHost.scrollTop = 260;
      const afterTop = scrollHost.scrollTop;
      scrollHost.scrollTop = 0;
      return {
        scrollHeight: scrollHost.scrollHeight,
        clientHeight: scrollHost.clientHeight,
        truncated,
        beforeTop,
        afterTop,
      };
    });
    assert.deepEqual(railScroll.truncated, [], 'Left rail nav labels must never truncate: ' + JSON.stringify(railScroll));
    assert(railScroll.afterTop > railScroll.beforeTop + 80, 'Scrolling projects git rail must scroll cleanly through Worktrees/Branches: ' + JSON.stringify(railScroll));

    // Verify Stash branch pill stays strictly inside card border (zero horizontal overflow)
    await web.locator('[data-projects-rail]').getByRole('tab', { name: /Git 与工作树/ }).click();
    await web.locator('[data-project-git-nav]').getByRole('tab', { name: /工作区改动/ }).click();
    await web.getByRole('tab', { name: /Stash/ }).click();
    await web.locator('[data-stash-card]').waitFor();
    const stashGeom = await web.evaluate(() => {
      const card = document.querySelector('[data-stash-card]').getBoundingClientRect();
      const pill = document.querySelector('[data-stash-branch]').getBoundingClientRect();
      return { cardRight: card.right, pillRight: pill.right, cardWidth: card.width, pillWidth: pill.width };
    });
    assert(stashGeom.pillRight <= stashGeom.cardRight + 1, 'Stash branch pill must not overflow card: ' + JSON.stringify(stashGeom));

    await web.locator('[data-projects-rail]').getByRole('tab', { name: /GitHub/ }).click();
    await web.locator('[data-project-github-nav]').getByRole('tab', { name: '搜索项目' }).click();
    await web.locator('[data-project-github-explore]').waitFor();
    assert.equal(await web.locator('[data-projects-explore-rail]').count(), 0, 'Left rail keeps local Git Worktrees/Branches instead of extra explore topics');
    // Verify language select and sort segmented control never overlap
    const filterGeom = await web.evaluate(() => {
      const lang = document.querySelector('[data-github-explore-lang]')?.getBoundingClientRect();
      const sort = document.querySelector('[data-github-explore-sort]')?.getBoundingClientRect();
      return { langRight: lang?.right ?? 0, sortLeft: sort?.left ?? 0, langBottom: lang?.bottom ?? 0, sortTop: sort?.top ?? 0 };
    });
    assert(
      filterGeom.langRight <= filterGeom.sortLeft + 1 || filterGeom.langBottom <= filterGeom.sortTop + 1,
      'Language select must never overlap Sort segmented control: ' + JSON.stringify(filterGeom),
    );
    const exploreInput = web.locator('[data-project-github-explore] input');
    await exploreInput.fill('tauri');
    await exploreInput.press('Enter');
    await until(web, () => (document.querySelector('[data-github-explore-readme]')?.textContent || '').includes('Remote project README preview works cleanly.'));

    // Verify README scrolls smoothly, renders zero raw HTML tags, resolves reference-style images + <video>, and restores clean full-width layout
    const readmeCheck = await web.evaluate(() => {
      const el = document.querySelector('[data-github-explore-readme]');
      const text = el?.textContent || '';
      const box = el?.getBoundingClientRect();
      const beforeScroll = el?.scrollTop ?? 0;
      if (el) el.scrollTop = 320;
      const afterScroll = el?.scrollTop ?? 0;
      const imgSrcs = el ? [...el.querySelectorAll('img')].map(i => i.getAttribute('src')) : [];
      const videoCount = el ? el.querySelectorAll('video').length : 0;
      return {
        width: box?.width ?? 0,
        scrollHeight: el?.scrollHeight ?? 0,
        clientHeight: el?.clientHeight ?? 0,
        beforeScroll,
        afterScroll,
        imgSrcs,
        videoCount,
        hasRawTag: /<(?:div|a\s|img\s|picture|source|video)/i.test(text),
        hasRefRaw: /\[ref-img\]|\[ref-url\]/i.test(text),
      };
    });
    assert.equal(readmeCheck.hasRawTag, false, 'README must not dump raw HTML tags: ' + JSON.stringify(readmeCheck));
    assert.equal(readmeCheck.hasRefRaw, false, 'README must resolve reference-style links/badges: ' + JSON.stringify(readmeCheck));
    assert(readmeCheck.afterScroll > 50, 'README pane must scroll smoothly: ' + JSON.stringify(readmeCheck));
    assert(readmeCheck.videoCount >= 1, 'README must render <video> media blocks: ' + JSON.stringify(readmeCheck));
    assert(readmeCheck.width >= 540, 'README reading pane gets wide comfortable width (>=540px), got ' + readmeCheck.width);

    // Switch to 目录与源码 tab to browse tree & open Cargo.toml
    await web.locator('[data-project-github-explore]').getByRole('tab', { name: /目录与源码/ }).click();
    await web.locator('[data-project-github-explore]').getByText('Cargo.toml').click();
    await until(web, () => (document.querySelector('[data-project-github-explore]')?.textContent || '').includes('name = "example"'));

    await web.locator('[data-project-github-explore]').getByRole('button', { name: '导入到本地' }).click();
    await until(web, () => (window.__clonedRepos || []).length === 1);
    assert.deepEqual(await web.evaluate(() => window.__clonedRepos), ['example/tauri']);

    // B4. Motion off mode disables switcher animation cleanly
    await web.evaluate(() => { document.body.dataset.motion = 'off'; });
    await web.locator('[data-project-switcher]').click();
    const animName = await web.locator('.pj-switcher-panel').evaluate(el => getComputedStyle(el).animationName);
    assert.equal(animName, 'none', 'motion=off disables switcher animation');
    await web.keyboard.press('Escape');

    assert.deepEqual(errors, [], 'zero uncaught page errors');
    console.log('PASS: Part A (Electron compact Breakdown 0px jump + 1 date pill + Session Detail) & Part B (Chromium Request Logs 0 collisions + Unified Stats Summary + Stash pill 0 overflow + GitHub Explorer wide README & clean HTML/badge Markdown + motion modes).');
  } finally {
    if (browser) await browser.close();
    if (loopback) loopback.server.close();
    if (app) await app.close();
    await cleanup(root);
  }
})().catch(e => {
  console.error(e.stack || e);
  process.exitCode = 1;
});
