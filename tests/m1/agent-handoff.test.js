'use strict';
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const test = require('node:test');
const assert = require('node:assert/strict');
const ts = require('typescript');

function loadTsModule(relPath, mocks = {}) {
  const file = path.join(__dirname, '../../', relPath);
  const compiled = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const modExports = {};
  const mod = { exports: modExports };
  vm.runInNewContext(compiled, {
    exports: modExports,
    module: mod,
    require: id => {
      if (Object.prototype.hasOwnProperty.call(mocks, id)) return mocks[id];
      return {};
    },
  });
  return mod.exports;
}

const govCopy = loadTsModule('ui/src/pages/projects/governance-copy.ts');
const handoff = loadTsModule('ui/src/pages/projects/agent-handoff.ts', {
  './governance-copy': govCopy,
});

const FORBIDDEN_PRESCRIPTIVE_RE = /请恢复这些文件|需从根因修复|请运行以下安装|请按以下步骤修复|请将此文件改回|请按单向分层解耦|请立即清理|建议从抽象层级根因重构|定位并释放占用句柄/;

function sampleContext() {
  const wtMain = {
    id: 'wt-main',
    path: 'E:/repo/helm',
    name: 'helm (主)',
    branch: 'main',
    head: '827cd97123456789',
    detached: false,
    isMain: true,
    locked: false,
    prunable: false,
    dirtyFiles: ['ui/src/app.tsx', 'AGENTS.md'],
    stagedCount: 1,
    unstagedCount: 1,
    untrackedCount: 0,
    unmergedFiles: [],
    ahead: 2,
    behind: 1,
    baseChangedFiles: ['ui/src/app.tsx'],
  };
  const wtFeature = {
    ...wtMain,
    id: 'wt-feat',
    path: 'E:/repo/helm-feat',
    name: 'helm-feat',
    branch: 'feat/nav',
    isMain: false,
    dirtyFiles: ['ui/src/app.tsx'],
  };

  return {
    project: {
      id: 'proj-helm',
      name: 'helm',
      root: 'E:/repo/helm',
      commonDir: 'E:/repo/helm/.git',
      source: 'manual',
      isGit: true,
      branch: 'main',
      worktreeCount: 2,
      dirtyCount: 2,
      conflictCount: 1,
      ahead: 2,
      behind: 1,
      remoteRepo: 'ydan120980-source/helm',
      worktreePaths: ['E:/repo/helm', 'E:/repo/helm-feat'],
      latestSessionAt: '2026-12-08T08:00:00Z',
    },
    worktree: wtMain,
    git: {
      isGit: true,
      projectId: 'proj-helm',
      activeWorktreeId: 'wt-main',
      baseBranch: 'main',
      remoteUrl: 'https://github.com/ydan120980-source/helm.git',
      remoteRepo: 'ydan120980-source/helm',
      worktrees: [wtMain, wtFeature],
      conflicts: [
        {
          kind: 'dirty-overlap',
          severity: 'error',
          summary: 'ui/src/app.tsx 在两个工作树同时存在未提交改动',
          files: ['ui/src/app.tsx'],
          worktreeIds: ['wt-main', 'wt-feat'],
          branches: ['main', 'feat/nav'],
        },
      ],
      branches: [],
      tags: [],
      stashes: [],
      commits: [],
      changes: [
        { path: 'ui/src/app.tsx', status: 'edit', staged: false, unstaged: true, added: 14, removed: 3 },
        { path: 'AGENTS.md', status: 'edit', staged: true, unstaged: false, added: 1, removed: 1 },
      ],
      fetchedAt: '2026-12-08T08:00:00Z',
    },
    overview: {
      projectId: 'proj-helm',
      name: 'helm',
      root: 'E:/repo/helm',
      description: 'Helm desktop workbench',
      stack: [
        { name: 'React', category: 'ui', version: '19', source: 'package.json' },
        { name: 'Rust', category: 'language', version: null, source: 'Cargo.toml' },
      ],
      languages: [
        { name: 'TypeScript', files: 80, share: 0.6 },
        { name: 'Rust', files: 40, share: 0.4 },
      ],
      tree: [],
      docs: [{ path: 'README.md', name: 'README.md', category: 'readme', sizeBytes: 4096, mtimeMs: 1 }],
      plans: [],
      tests: [
        {
          runner: 'Node Test Runner',
          command: 'npm run test',
          scriptName: 'test',
          testFilesCount: 18,
          detectedResults: [{ path: 'reports/junit.xml', name: 'junit.xml', mtimeMs: 1 }],
        },
      ],
      totalFiles: 120,
      scannedAt: '2026-12-08T08:00:00Z',
    },
    governance: {
      projectId: 'proj-helm',
      worktreeId: 'wt-main',
      worktreePath: 'E:/repo/helm',
      branch: 'main',
      headSha: '827cd97123456789',
      dirtyFingerprint: 'fp-1',
      doctor: {
        projectId: 'proj-helm',
        worktreePath: 'E:/repo/helm',
        stacks: ['typescript', 'rust'],
        docs: {
          hasReviewMd: false,
          reviewMdPath: null,
          hasAgentsMd: true,
          agentsMdPath: 'AGENTS.md',
          hasPolicyFile: false,
          policyPath: null,
          hasAllowFile: false,
          hasLefthookConfig: false,
          lefthookPath: null,
        },
        tools: [
          {
            id: 'eslint',
            name: 'ESLint',
            layer: 'L3',
            tier: 'quick',
            applicable: true,
            installed: true,
            version: '9.0.0',
            resolvedPath: 'node_modules/.bin/eslint',
            installHint: 'npm ci',
            reason: '检测到 eslint 配置',
          },
          {
            id: 'gitleaks',
            name: 'Gitleaks',
            layer: 'L5',
            tier: 'quick',
            applicable: true,
            installed: false,
            version: null,
            resolvedPath: null,
            installHint: 'winget install Gitleaks.Gitleaks',
            reason: '所有仓库默认适用',
          },
        ],
        applicableCount: 2,
        installedCount: 1,
        scannedAt: '2026-12-08T08:00:00Z',
      },
      policy: {
        version: 1,
        protectedPaths: ['AGENTS.md', 'REVIEW.md', '.helm/policy.json'],
        allowProtectedEdits: false,
        maxDiagnosticsInPrompt: 25,
      },
      contract: {
        schemaVersion: '1',
        taskId: 'task-42',
        title: '接入 Agent 事实交接',
        goal: '全量接入测试工具视角交接单',
        stage: 'implement',
        baseSha: '827cd97123456789',
        allowedPaths: ['ui/src/pages/projects/**'],
        forbiddenPaths: ['src-tauri/**'],
        acceptance: [
          { id: 'ac-1', text: '全量单测通过', checked: false },
          { id: 'ac-2', text: 'UI 构建通过', checked: true },
        ],
        contractDigest: 'abcdef1234567890',
        createdAt: '2026-12-08T08:00:00Z',
        updatedAt: '2026-12-08T08:00:00Z',
      },
      liveViolations: [
        { path: 'AGENTS.md', reason: 'protected_path', source: 'staged' },
      ],
      latestRun: {
        runId: 'run-99',
        projectId: 'proj-helm',
        worktreeId: 'wt-main',
        worktreePath: 'E:/repo/helm',
        branch: 'main',
        headSha: '827cd97123456789',
        dirtyFingerprint: 'fp-1',
        contractId: 'task-42',
        contractDigest: 'abcdef1234567890',
        tier: 'quick',
        overallStatus: 'fail',
        verdictLabel: '失败',
        coverage: { executed: 2, applicable: 3, missing: 1, passed: 1, failed: 1, blocked: 0, coveragePct: 67 },
        protectedViolations: [{ path: 'AGENTS.md', reason: 'protected_path', source: 'staged' }],
        checks: [
          {
            id: 'eslint',
            name: 'ESLint',
            layer: 'L3',
            tier: 'quick',
            status: 'fail',
            exitCode: 1,
            durationMs: 1200,
            summary: '发现 1 条错误',
            diagnostics: [
              {
                toolId: 'eslint',
                layer: 'L3',
                severity: 'error',
                ruleId: 'react-hooks/rules-of-hooks',
                file: 'ui/src/app.tsx',
                line: 42,
                column: 7,
                message: 'Hook called conditionally with secret ghp_abcdefghijklmnopqrstuvwxyz1234',
              },
            ],
            commandPreview: 'npm run lint',
            truncated: false,
          },
          {
            id: 'builtin-cycle-scan',
            name: 'Cycle Scan',
            layer: 'L2',
            tier: 'quick',
            status: 'pass',
            exitCode: 0,
            durationMs: 120,
            summary: 'ok',
            diagnostics: [],
            commandPreview: null,
            truncated: false,
          },
          {
            id: 'gitleaks',
            name: 'Gitleaks',
            layer: 'L5',
            tier: 'quick',
            status: 'not_run',
            exitCode: null,
            durationMs: 0,
            summary: 'missing',
            diagnostics: [],
            commandPreview: null,
            truncated: false,
          },
        ],
        fixPrompt: 'legacy',
        startedAt: '2026-12-08T08:00:00Z',
        finishedAt: '2026-12-08T08:00:02Z',
        durationMs: 2000,
      },
      recentRuns: [],
      latestMatchesHead: true,
      running: false,
      hooks: {
        state: 'not_configured',
        lefthookInstalled: false,
        lefthookVersion: null,
        configExists: false,
        configPath: null,
        gitHookInstalled: false,
        managedByHelm: false,
        previewYaml: 'pre-commit:\n  commands:\n    lint:\n      run: npm run lint\n',
        summary: '未配置',
      },
      budgetPolicy: {
        enabled: true,
        maxConsecutiveFailures: 3,
        maxSessionCostUsd: 15,
        maxDailyCostUsd: 50,
      },
      circuitBreaker: {
        level: 'tripped',
        consecutiveFailures: 3,
        threshold: 3,
        repeatedErrorFingerprints: ['eslint:ui/src/app.tsx:42'],
        message: '连续 3 次未通过门禁',
      },
    },
  };
}

test('sanitizePromptText redacts tokens, private keys, and key=secret assignments', () => {
  const input = [
    'token: ghp_1234567890abcdefghijklmnop',
    'openai: sk-proj-abcdefghijklmnopqrstuvwxyz123456',
    'aws: AKIAIOSFODNN7EXAMPLE',
    'header: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload',
    'api_key="super_secret_value_99999"',
    '-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQE\n-----END RSA PRIVATE KEY-----',
  ].join('\n');
  const res = handoff.sanitizePromptText(input);
  assert.equal(res.redacted, true);
  assert.doesNotMatch(res.text, /ghp_123456|sk-proj-|AKIAIOSFODNN7EXAMPLE|eyJhbGci|super_secret_value_99999|MIIEowIBAAKCAQE/);
  assert.match(res.text, /\[REDACTED\]/);
  assert.match(res.text, /\[REDACTED_PRIVATE_KEY\]/);
});

test('governance run handoff reports facts, missing tools, redaction, toggles, and zero prescriptive solutions', () => {
  const ctx = sampleContext();
  const pack = handoff.buildGovernanceRunHandoff(ctx);
  assert.equal(pack.kind, 'governance_run');
  assert.equal(pack.redacted, true);
  assert.match(pack.compact, /\[Helm 检测报告 \| 质量门禁·快速自检\]/);
  assert.match(pack.compact, /不包含预设解决方案/);
  assert.match(pack.compact, /npm run lint/);
  assert.match(pack.compact, /退出码 1/);
  assert.match(pack.compact, /ui\/src\/app\.tsx:42:7/);
  assert.match(pack.compact, /\[REDACTED\]/);
  assert.doesNotMatch(pack.compact, /ghp_abcdefghijklmnopqrstuvwxyz1234/);
  assert.match(pack.compact, /未覆盖的检测缺口/);
  assert.match(pack.compact, /Gitleaks/);
  assert.doesNotMatch(pack.compact, FORBIDDEN_PRESCRIPTIVE_RE);

  // Toggles work cleanly
  const noMissing = pack.render({ detail: 'compact', includeMissingTools: false, includeBoundaries: false });
  assert.doesNotMatch(noMissing, /未覆盖的检测缺口/);
  assert.doesNotMatch(noMissing, /当前生效边界与规范引用/);

  // Full mode includes passed baseline section
  assert.match(pack.full, /本次已通过的检查项/);
  assert.ok(pack.full.length > pack.compact.length);
});

test('all 7 additional governance handoffs stay factual and cover single check, diagnostic, tools, violations, contract, breaker, setup', () => {
  const ctx = sampleContext();
  const check = ctx.governance.latestRun.checks[0];
  const diag = check.diagnostics[0];
  const missingTool = ctx.governance.doctor.tools[1];

  const packs = [
    handoff.buildGovernanceCheckHandoff(ctx, check, ctx.governance.doctor.tools[0]),
    handoff.buildGovernanceDiagnosticHandoff(ctx, check, diag),
    handoff.buildGovernanceToolGapHandoff(ctx, [missingTool]),
    handoff.buildGovernanceViolationHandoff(ctx),
    handoff.buildGovernanceContractBriefHandoff(ctx),
    handoff.buildGovernanceBreakerHandoff(ctx),
    handoff.buildGovernanceSetupGapHandoff(ctx, 'hooks'),
  ];

  for (const p of packs) {
    assert.ok(p.compact.includes('不包含预设解决方案'), `missing disclaimer in ${p.kind}`);
    assert.doesNotMatch(p.compact, FORBIDDEN_PRESCRIPTIVE_RE, `prescriptive wording in ${p.kind}`);
    assert.doesNotMatch(p.full, FORBIDDEN_PRESCRIPTIVE_RE, `prescriptive wording in full ${p.kind}`);
  }
  assert.match(packs[1].compact, /ui\/src\/app\.tsx:42:7/);
  assert.match(packs[2].compact, /环境参考线索：`winget install Gitleaks\.Gitleaks`/);
  assert.match(packs[4].compact, /\[ \] 全量单测通过/);
  assert.match(packs[5].compact, /eslint:ui\/src\/app\.tsx:42/);
  assert.match(packs[6].full, /pre-commit:/);
});

test('all project-wide handoffs (snapshot, git, github, session, overview, storage) stay factual and enforce path-first truncation', () => {
  const ctx = sampleContext();
  const longDiff = Array.from({ length: 120 }, (_, i) => `+line ${i + 1} content`).join('\n');
  const longDoc = ['# Title', '## Section 1', ...Array.from({ length: 100 }, (_, i) => `Paragraph line ${i + 1}`)].join('\n');

  const snapshot = handoff.buildProjectSnapshotHandoff(ctx);
  assert.match(snapshot.compact, /项目工作区全貌快照/);
  assert.match(snapshot.compact, /React 19/);
  assert.match(snapshot.full, /npm run test/);

  const conflicts = handoff.buildGitConflictsHandoff(ctx, {
    rows: [
      {
        file: 'ui/src/app.tsx',
        severity: 'error',
        primaryKind: 'dirty-overlap',
        cells: [
          { wt: ctx.git.worktrees[0], isUnmerged: false, isDirty: true, isBranchOnly: false },
          { wt: ctx.git.worktrees[1], isUnmerged: false, isDirty: true, isBranchOnly: false },
        ],
      },
    ],
  });
  assert.match(conflicts.compact, /ui\/src\/app\.tsx/);
  assert.match(conflicts.compact, /feat\/nav/);

  const working = handoff.buildGitWorkingChangesHandoff(ctx, ctx.git.changes, {
    path: 'ui/src/app.tsx',
    diff: longDiff,
    truncated: false,
  });
  assert.match(working.compact, /展示前 36 行/);
  assert.match(working.full, /展示前 120 行/);

  const commit = handoff.buildGitCommitHandoff(
    ctx,
    {
      hash: '827cd97123456789',
      shortHash: '827cd97',
      parents: [],
      author: 'dev',
      date: '2026-12-08T08:00:00Z',
      subject: 'feat: test commit',
      body: 'body details',
      refs: [],
      files: [{ path: 'ui/src/app.tsx', status: 'edit', added: 10, removed: 2 }],
      diff: longDiff,
      truncated: false,
    },
    'ui/src/app.tsx',
  );
  assert.match(commit.compact, /827cd97/);

  const pr = handoff.buildGithubPrHandoff(ctx, {
    number: 77,
    title: 'Add governance handoff',
    state: 'OPEN',
    isDraft: false,
    author: 'owner',
    headRef: 'feat/handoff',
    baseRef: 'main',
    createdAt: '2026-12-08T00:00:00Z',
    updatedAt: '2026-12-08T08:00:00Z',
    url: 'https://github.com/ydan120980-source/helm/pull/77',
    additions: 120,
    deletions: 10,
    reviewDecision: 'CHANGES_REQUESTED',
    checksSummary: '1 failed',
    body: 'PR description body',
  });
  assert.match(pr.compact, /#77/);
  assert.match(pr.compact, /本地 Helm 质量门禁证据快照/);

  const issue = handoff.buildGithubIssueHandoff(ctx, {
    number: 12,
    title: 'Bug report',
    state: 'OPEN',
    author: 'alice',
    labels: ['bug'],
    commentsCount: 2,
    createdAt: '2026-12-08T00:00:00Z',
    updatedAt: '2026-12-08T08:00:00Z',
    url: 'https://github.com/ydan120980-source/helm/issues/12',
    body: 'Repro steps here',
  });
  assert.match(issue.compact, /#12/);

  const sess = handoff.buildSessionCleanHandoff(ctx, {
    focusSession: {
      key: 's1',
      id: 'ses-1',
      agent: 'antigravity',
      cwd: 'E:/repo/helm',
      title: 'Long session',
      end: '2026-12-08T08:00:00Z',
      models: ['gemini-pro'],
      days: [{ date: '2026-12-08', totalTokens: 50000000, estimatedCostUsd: 18.62 }],
    },
    todayCostUsd: 20.1,
    maxSessionCostUsd: 18.62,
  });
  assert.match(sess.compact, /新开干净会话/);
  assert.match(sess.compact, /\$18\.62/);
  assert.match(sess.compact, /全量单测通过/);

  const docPack = handoff.buildOverviewDocHandoff(
    ctx,
    { path: 'docs/plan.md', name: 'plan.md', category: 'plan', sizeBytes: 2048 },
    { path: 'docs/plan.md', name: 'plan.md', content: longDoc, truncated: false, sizeBytes: 2048 },
  );
  assert.match(docPack.compact, /文档目录结构/);
  assert.match(docPack.compact, /优先直接读取/);
  assert.ok(docPack.full.length > docPack.compact.length);

  const testPack = handoff.buildOverviewTestSuiteHandoff(ctx, ctx.overview.tests[0]);
  assert.match(testPack.compact, /npm run test/);

  const storagePack = handoff.buildStorageIssueHandoff(ctx, {
    lockedArtifacts: [
      {
        id: 'a1',
        projectId: 'proj-helm',
        worktreeId: 'wt-main',
        relPath: 'target',
        fullPath: 'E:/repo/helm/target',
        name: 'target',
        category: 'build',
        ecosystem: 'Rust',
        sizeBytes: 1024 * 1024 * 512,
        fileCount: 200,
        lastModifiedMs: 1,
        idleDays: 0,
        inUse: true,
        inUseReason: 'rust-analyzer 进程占用',
        truncated: false,
      },
    ],
    missingCaches: [
      { id: 'sccache', label: 'sccache', kind: 'compiler', status: 'not_found', path: null, sizeBytes: null, truncated: false, hint: '未安装 sccache' },
    ],
  });
  assert.match(storagePack.compact, /rust-analyzer/);
  assert.match(storagePack.compact, /sccache/);

  for (const p of [snapshot, conflicts, working, commit, pr, issue, sess, docPack, testPack, storagePack]) {
    assert.ok(p.compact.includes('不包含预设解决方案'), `missing disclaimer in ${p.kind}`);
    assert.doesNotMatch(p.compact, FORBIDDEN_PRESCRIPTIVE_RE, `prescriptive wording in ${p.kind}`);
  }
});

test('R1 regressions: per-mode truncationNote isolation, full command/goal redaction, and conflict aggregation', () => {
  const ctx = sampleContext();
  // 1. PR with 45 lines: compact truncates at 24 lines, full shows all 45 lines with NO truncationNote!
  const pr45 = {
    number: 88,
    title: 'PR with medium body',
    state: 'OPEN',
    isDraft: false,
    author: 'dev',
    headRef: 'feat/x',
    baseRef: 'main',
    createdAt: '2026-12-08T00:00:00Z',
    updatedAt: '2026-12-08T08:00:00Z',
    url: 'https://github.com/ydan120980-source/helm/pull/88',
    additions: 10,
    deletions: 2,
    reviewDecision: null,
    checksSummary: null,
    body: Array.from({ length: 45 }, (_, i) => `PR detail line ${i + 1}`).join('\n'),
  };
  const prPack = handoff.buildGithubPrHandoff(ctx, pr45);
  const compactView = handoff.resolveHandoffView(prPack, { detail: 'compact' });
  const fullView = handoff.resolveHandoffView(prPack, { detail: 'full' });
  assert.match(compactView.truncationNote || '', /24\/45/);
  assert.equal(fullView.truncationNote, undefined);

  // 2. Command/goal/breaker/gitleaks-empty redaction & redacted flag propagation
  ctx.governance.contract.goal = 'Fix goal with sk-proj-abcdefghijklmnopqrstuvwxyz123456';
  ctx.governance.circuitBreaker.message = 'Failed using Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload';
  const checkWithSecretCmd = {
    id: 'gitleaks',
    name: 'Gitleaks',
    layer: 'L5',
    tier: 'quick',
    status: 'fail',
    exitCode: 1,
    durationMs: 100,
    summary: '检测到 1 处疑似密钥泄露（值已脱敏），请立即清理',
    diagnostics: [
      { toolId: 'gitleaks', layer: 'L5', severity: 'error', ruleId: 'github-pat', file: 'src/a.ts', line: 3, column: null, message: '' },
    ],
    commandPreview: 'gitleaks detect --token ghp_1234567890abcdefghijklmnop',
    truncated: false,
  };
  const chkPack = handoff.buildGovernanceCheckHandoff(ctx, checkWithSecretCmd);
  const chkView = handoff.resolveHandoffView(chkPack, { detail: 'compact' });
  assert.equal(chkView.redacted, true);
  assert.doesNotMatch(chkView.text, /ghp_123456|sk-proj-|请立即清理/);

  const diagPack = handoff.buildGovernanceDiagnosticHandoff(ctx, checkWithSecretCmd, checkWithSecretCmd.diagnostics[0]);
  const diagView = handoff.resolveHandoffView(diagPack, { detail: 'compact' });
  assert.equal(diagView.redacted, true);
  assert.match(diagView.text, /命中密钥规则（原文已隐藏）/);
  assert.doesNotMatch(diagView.text, /ghp_123456/);

  const breakerPack = handoff.buildGovernanceBreakerHandoff(ctx);
  const breakerView = handoff.resolveHandoffView(breakerPack, { detail: 'compact' });
  assert.equal(breakerView.redacted, true);
  assert.doesNotMatch(breakerView.text, /eyJhbGci/);

  const testPack = handoff.buildOverviewTestSuiteHandoff(ctx, {
    runner: 'npm',
    command: 'npm test -- --api_key=super_secret_token_9999',
    scriptName: 'test-sec',
    testFilesCount: 1,
    detectedResults: [],
  });
  const testView = handoff.resolveHandoffView(testPack, { detail: 'compact' });
  assert.equal(testView.redacted, true);
  assert.doesNotMatch(testView.text, /super_secret_token_9999/);

  // 3. Shared conflict aggregator upgrades severity & primaryKind and merges worktreeIds
  const agg = handoff.aggregateWorktreeConflicts({
    ...ctx.git,
    conflicts: [
      { kind: 'branch-overlap', severity: 'warning', summary: 'branch overlap', files: ['src/shared.ts'], worktreeIds: ['wt-main'], branches: ['main'] },
      { kind: 'unmerged', severity: 'error', summary: 'unmerged', files: ['src/shared.ts'], worktreeIds: ['wt-feat'], branches: ['feat/nav'] },
    ],
  });
  assert.equal(agg.rows.length, 1);
  assert.equal(agg.rows[0].severity, 'error');
  assert.equal(agg.rows[0].primaryKind, 'unmerged');
  assert.equal(agg.rows[0].cells.length, 2);
});

test('multi-agent collaboration handoffs: CI failures, PR review threads, and pre-emptive scope overlaps', () => {
  const ctx = sampleContext();
  const pr = {
    number: 481,
    title: 'Fix narrow viewport layout',
    headRef: 'feat/agent-handoff',
    baseRef: 'main',
    headSha: '827cd97123456789',
    url: 'https://github.com/ydan120980-source/helm/pull/481',
  };

  // 1. CI check failure handoff with secret redaction and zero prescriptive phrases
  const ciPack = handoff.buildCiCheckFailureHandoff(
    ctx,
    pr,
    [
      {
        repoFullName: 'ydan120980-source/helm',
        prNumber: 481,
        name: 'ui-tests',
        headSha: '827cd97123456789',
        status: 'COMPLETED',
        conclusion: 'FAILURE',
        detailsUrl: 'https://github.com/ydan120980-source/helm/runs/100',
        summary: 'Assertion failed with leaked token ghp_1234567890abcdefghijklmnop',
        startedAt: '2026-12-09T01:00:00Z',
        completedAt: '2026-12-09T01:02:00Z',
      },
    ],
    'ydan120980-source/helm',
  );
  const ciCompact = handoff.resolveHandoffView(ciPack, { detail: 'compact' });
  assert.equal(ciPack.kind, 'ci_check_failure');
  assert.equal(ciCompact.redacted, true);
  assert.match(ciCompact.text, /ui-tests/);
  assert.match(ciCompact.text, /PR #481/);
  assert.doesNotMatch(ciCompact.text, /ghp_1234567890/);
  assert.doesNotMatch(ciCompact.text, FORBIDDEN_PRESCRIPTIVE_RE);

  // CI log URL query-parameter secrets must also be redacted
  const ciUrlSecretPack = handoff.buildCiCheckFailureHandoff(
    ctx,
    pr,
    [
      {
        repoFullName: 'ydan120980-source/helm',
        prNumber: 481,
        name: 'external-ci',
        headSha: 'abc123456789',
        status: 'COMPLETED',
        conclusion: 'FAILURE',
        detailsUrl: 'https://ci.example.test/logs/1?access_token=SecretQueryToken9876543210',
        summary: 'step failed',
        startedAt: '2026-12-09T01:00:00Z',
        completedAt: '2026-12-09T01:02:00Z',
      },
    ],
    'ydan120980-source/helm',
  );
  const ciUrlSecretView = handoff.resolveHandoffView(ciUrlSecretPack, { detail: 'compact' });
  assert.equal(ciUrlSecretView.redacted, true);
  assert.doesNotMatch(ciUrlSecretView.text, /SecretQueryToken9876543210/);
  assert.match(ciUrlSecretView.text, /\[REDACTED\]/);

  // 2. PR review thread handoff (compact + full + secret redaction)
  const longBody = Array.from({ length: 12 }, (_, i) => `Line ${i + 1}: check boundary sk-proj-secretvalue1234567890`).join('\n');
  const revPack = handoff.buildPrReviewThreadHandoff(
    ctx,
    pr,
    [
      {
        repoFullName: 'ydan120980-source/helm',
        prNumber: 481,
        threadId: 'PRRT_1',
        path: 'ui/src/pages/projects/index.tsx',
        line: 88,
        author: 'reviewer1',
        body: longBody,
        isResolved: false,
        isOutdated: false,
        url: 'https://github.com/ydan120980-source/helm/pull/481#discussion_r1',
        createdAt: '2026-12-09T01:05:00Z',
        updatedAt: '2026-12-09T01:05:00Z',
      },
    ],
    'ydan120980-source/helm',
  );
  const revCompact = handoff.resolveHandoffView(revPack, { detail: 'compact' });
  const revFull = handoff.resolveHandoffView(revPack, { detail: 'full' });
  assert.equal(revPack.kind, 'pr_review_thread');
  assert.equal(revCompact.redacted, true);
  assert.match(revCompact.text, /ui\/src\/pages\/projects\/index\.tsx:88/);
  assert.match(revCompact.text, /@reviewer1/);
  assert.doesNotMatch(revCompact.text, /sk-proj-secretvalue/);
  assert.doesNotMatch(revFull.text, FORBIDDEN_PRESCRIPTIVE_RE);
  assert.ok(revFull.text.length > revCompact.text.length);

  // 3. Pre-emptive contract scope overlap handoff
  const scopePack = handoff.buildScopeOverlapHandoff(ctx, [
    {
      worktreeIds: ['wt-main', 'wt-feat'],
      branches: ['main', 'feat/nav'],
      taskTitles: ['Refactor topbar', 'Fix git tab'],
      overlappingPatterns: ['ui/src/pages/projects/** ∩ ui/src/pages/projects/git-tab.tsx'],
      summary: 'main 与 feat/nav 的任务允许目录存在 1 处交集',
    },
  ]);
  const scopeView = handoff.resolveHandoffView(scopePack, { detail: 'compact' });
  assert.equal(scopePack.kind, 'scope_overlap');
  assert.match(scopeView.text, /main ↔ feat\/nav/);
  assert.match(scopeView.text, /ui\/src\/pages\/projects\/git-tab\.tsx/);
  assert.doesNotMatch(scopeView.text, FORBIDDEN_PRESCRIPTIVE_RE);
});
