'use strict';
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const test = require('node:test');
const assert = require('node:assert/strict');
const ts = require('typescript');

const file = path.join(__dirname, '../../ui/src/pages/projects/governance-copy.ts');
const compiled = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const copy = {};
vm.runInNewContext(compiled, { exports: copy, require: () => ({}) });

function sampleDoctor() {
  return {
    applicableCount: 5,
    installedCount: 3,
    tools: [
      { id: 'gitleaks', name: 'Gitleaks', layer: 'L5', tier: 'quick', applicable: true, installed: false, installHint: 'winget install Gitleaks.Gitleaks', reason: 'secret scan' },
      { id: 'eslint', name: 'ESLint', layer: 'L3', tier: 'quick', applicable: true, installed: true, installHint: 'npm ci', reason: 'lint' },
      { id: 'lefthook', name: 'Lefthook', layer: 'L6', tier: 'quick', applicable: true, installed: true, installHint: 'winget install EvilMartians.Lefthook', reason: 'hooks' },
      { id: 'tsc', name: 'tsc', layer: 'L3', tier: 'pre_commit', applicable: true, installed: true, installHint: 'npm ci', reason: 'types' },
      { id: 'trivy', name: 'Trivy', layer: 'L5', tier: 'full', applicable: true, installed: false, installHint: 'winget install AquaSecurity.Trivy', reason: 'vuln (Tier 3)' },
    ],
  };
}

test('tierReadinessCounts counts 3 built-in guards for JS/TS repos, 2 for non-frontend repos, and excludes lefthook/ignored', () => {
  const doctor = sampleDoctor();
  assert.deepEqual({ ...copy.tierReadinessCounts(doctor, 'quick') }, { ready: 4, total: 5, missing: 1 });
  assert.deepEqual({ ...copy.tierReadinessCounts(doctor, 'pre_commit') }, { ready: 5, total: 6, missing: 1 });
  assert.deepEqual({ ...copy.tierReadinessCounts(doctor, 'full') }, { ready: 5, total: 7, missing: 2 });

  // Ignoring missing gitleaks lowers total & missing, NEVER inflates ready.
  assert.deepEqual({ ...copy.tierReadinessCounts(doctor, 'quick', ['gitleaks']) }, { ready: 4, total: 4, missing: 0 });
  const breakdown = copy.summarizeToolReadiness(doctor, ['gitleaks']);
  const fullWithIgnored = copy.tierReadinessCounts(doctor, 'full', ['gitleaks']);
  assert.equal(breakdown.builtin, 3);
  assert.equal(breakdown.extInstalled, 2);
  assert.equal(breakdown.extApplicable, 3);
  assert.equal(breakdown.extIgnored, 1);
  assert.equal(breakdown.extMissing, 1);
  assert.equal(fullWithIgnored.total - breakdown.builtin, breakdown.extApplicable);
  assert.equal(fullWithIgnored.ready - breakdown.builtin, breakdown.extInstalled);

  // Non-frontend repo stays at 2 built-in checks (protected-paths + cycle-scan).
  const rustOnly = {
    stacks: ['rust'],
    tools: [{ id: 'clippy', name: 'Clippy', layer: 'L3', tier: 'quick', applicable: true, installed: true }],
  };
  assert.equal(copy.countBuiltinChecks(rustOnly), 2);
  assert.deepEqual({ ...copy.tierReadinessCounts(rustOnly, 'quick', [], 1) }, { ready: 4, total: 4, missing: 0 });
});

test('formatRunFreshness distinguishes stale head, multi-day unchanged head, and recent runs', () => {
  const now = Date.parse('2026-12-10T10:00:00Z');
  const dirty = copy.formatRunFreshness('2026-12-10T09:59:00Z', false, now);
  assert.equal(dirty.tone, 'warn');
  assert.match(dirty.label, /建议重检/);

  const fourDays = copy.formatRunFreshness('2026-12-06T09:00:00Z', true, now);
  assert.equal(fourDays.tone, 'ok');
  assert.equal(fourDays.label, '4 天前检查 · 此后无变动');

  const justNow = copy.formatRunFreshness('2026-12-10T09:58:00Z', true, now);
  assert.equal(justNow.tone, 'ok');
  assert.equal(justNow.label, '刚刚检查 · 匹配当前代码');
});

test('summarizeGovernanceState produces plain reassuring headlines without internal jargon', () => {
  const base = {
    doctor: sampleDoctor(),
    liveViolations: [],
    circuitBreaker: { level: 'normal', consecutiveFailures: 0, threshold: 3, repeatedErrorFingerprints: [], message: '' },
    latestMatchesHead: true,
    latestRun: {
      runId: 'r1',
      tier: 'quick',
      overallStatus: 'partial',
      coverage: { executed: 3, applicable: 5, missing: 2, passed: 3, failed: 0, blocked: 0, coveragePct: 60 },
      fixPrompt: 'summary',
    },
  };

  const partial = copy.summarizeGovernanceState(base, false);
  assert.equal(partial.headline, '已检 3 项全部通过');
  assert.equal(partial.topbarLabel, '通过 3/5');
  assert.doesNotMatch(`${partial.headline} ${partial.subline} ${partial.nextStep}`, /Tier\s*[123]|Tarjan|部分覆盖|任务合同/);

  const stale = copy.summarizeGovernanceState({ ...base, latestMatchesHead: false }, false);
  assert.equal(stale.tone, 'warn');
  assert.equal(stale.railTail, '待重检');

  const tripped = copy.summarizeGovernanceState({
    ...base,
    circuitBreaker: { level: 'tripped', consecutiveFailures: 3, threshold: 3, repeatedErrorFingerprints: ['tsc:TS2322'], message: '请收敛任务合同（Tier 2）' },
  }, false);
  assert.equal(tripped.tone, 'error');
  assert.doesNotMatch(tripped.subline, /任务合同|Tier\s*2/);

  const loadErr = copy.summarizeGovernanceState(null, false, null, '无法访问工作区');

  // Environment-blocked run produces amber warning instead of red code-defect alarm,
  // and still surfaces stale-commit warning when HEAD moved.
  const envOnly = copy.summarizeGovernanceState({
    ...base,
    latestMatchesHead: false,
    latestRun: {
      runId: 'r-env',
      tier: 'pre_commit',
      overallStatus: 'partial',
      coverage: { executed: 7, applicable: 10, missing: 3, passed: 6, failed: 0, envBlocked: 1, blocked: 0, coveragePct: 70 },
      checks: [{ id: 'project-tests-npm', name: '项目测试套件', layer: 'L6', tier: 'pre_commit', status: 'fail', failureKind: 'environment_blocked', durationMs: 500, summary: '本机 PowerShell 执行策略禁止运行未签名脚本', diagnostics: [], truncated: false }],
      fixPrompt: 'summary',
    },
  }, false);
  assert.equal(envOnly.tone, 'warn');
  assert.equal(envOnly.railTone, 'warn');
  assert.match(envOnly.headline, /本机环境受限/);
  assert.match(envOnly.subline, /基于旧提交/);
  assert.equal(loadErr.tone, 'error');
  assert.match(loadErr.headline, /无法读取/);
  assert.equal(loadErr.subline, '无法访问工作区');
});

test('cleanCheckSummary and formatWorktreeGatePill strip exit-code and tier jargon', () => {
  const cleaned = copy.cleanCheckSummary({
    id: 'eslint',
    name: 'ESLint',
    layer: 'L3',
    status: 'pass',
    summary: '检查通过（退出码 0）（Tier 3）',
  });
  assert.equal(cleaned, '检查通过，未发现违规问题');

  assert.equal(
    copy.cleanPlainText('当前工作区无待检变更文件（全仓扫描请运行合并前全量 Tier 3）'),
    '当前工作区无待检变更文件（全仓扫描请运行合并前全量）',
  );

  const notRun = copy.cleanCheckSummary({
    id: 'gitleaks',
    name: 'Gitleaks',
    layer: 'L5',
    status: 'not_run',
    summary: 'raw',
  });
  assert.match(notRun, /不计为通过/);

  assert.equal(copy.formatWorktreeGatePill({
    overallStatus: 'partial',
    coverage: { passed: 3, failed: 0, blocked: 0, applicable: 5 },
  }), '已检 3/5');
});

test('inferPathPresets and buildInstallAllCommand handle dirty files and deduplicate hints', () => {
  const presets = copy.inferPathPresets(
    { changes: [{ path: 'ui/src/pages/projects/index.tsx' }, { path: 'ui/src/theme/projects.css' }] },
    { tree: [{ name: 'ui', kind: 'dir' }, { name: 'crates', kind: 'dir' }, { name: 'README.md', kind: 'file' }] },
  );
  assert.equal(presets[0].id, 'dirty');
  assert.deepEqual(Array.from(presets[0].globs), ['ui/src/**']);
  assert(presets.some(p => p.id === 'dir:crates'));

  const cmd = copy.buildInstallAllCommand(sampleDoctor().tools);
  assert.equal(cmd, 'winget install Gitleaks.Gitleaks\nwinget install AquaSecurity.Trivy');
});
