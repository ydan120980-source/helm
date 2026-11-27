'use strict';
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

const workspace = require('../../src/m1/project-workspace');
const { ProjectService } = require('../../src/quota/project-service');

function git(cwd, ...args) {
  return execFileSync('git', ['-C', cwd, ...args], { encoding: 'utf8', windowsHide: true });
}

test('parseGitRemoteRepo and isSafeOpenableUrl enforce GitHub HTTPS boundaries', () => {
  assert.equal(workspace.parseGitRemoteRepo('https://github.com/ydan120980-source/helm.git'), 'ydan120980-source/helm');
  assert.equal(workspace.parseGitRemoteRepo('git@github.com:pingdotgg/t3code.git'), 'pingdotgg/t3code');
  assert.equal(workspace.parseGitRemoteRepo('https://gitlab.com/foo/bar.git'), null);
  assert.equal(workspace.isSafeOpenableUrl('https://github.com/ydan120980-source/helm/pull/1'), 'https://github.com/ydan120980-source/helm/pull/1');
  assert.equal(workspace.isSafeOpenableUrl('https://user:secret@github.com/a/b'), null);
  assert.equal(workspace.isSafeOpenableUrl('https://evil.example/a/b'), null);
  assert.equal(workspace.isSafeOpenableUrl('javascript:alert(1)'), null);
});

test('inspectProjectOverview, readProjectDoc, worktree conflicts, and commit DAG work on a real multi-worktree repo', async () => {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'qd-project-wt-'));
  const mainRepo = path.join(base, 'demo-app');
  const wtFeature = path.join(base, 'demo-app-feature');
  const outsideFile = path.join(base, 'secret-outside.md');
  const dataDir = path.join(base, 'appdata');
  fs.mkdirSync(mainRepo, { recursive: true });
  fs.writeFileSync(outsideFile, '# secret');

  try {
    execFileSync('git', ['init', '-b', 'main', mainRepo], { windowsHide: true });
    git(mainRepo, 'config', 'user.name', 'Test User');
    git(mainRepo, 'config', 'user.email', 'test@example.com');
    git(mainRepo, 'remote', 'add', 'origin', 'https://github.com/example-org/demo-app.git');

    fs.mkdirSync(path.join(mainRepo, 'src'), { recursive: true });
    fs.mkdirSync(path.join(mainRepo, 'tests'), { recursive: true });
    fs.mkdirSync(path.join(mainRepo, 'docs'), { recursive: true });
    fs.writeFileSync(path.join(mainRepo, 'package.json'), JSON.stringify({
      name: 'demo-app',
      description: 'Sample workspace',
      scripts: { test: 'node --test tests/*.test.js' },
      dependencies: { react: '^19.0.0', '@tabler/icons-react': '^3.0.0' },
      devDependencies: { typescript: '^5.8.0', tailwindcss: '^4.0.0', vite: '^7.0.0' },
    }, null, 2));
    fs.writeFileSync(path.join(mainRepo, 'README.md'), '# Demo App\n\nOverview text.');
    fs.writeFileSync(path.join(mainRepo, 'docs', 'PLAN.md'), '# Release Plan\n\n- Step 1');
    fs.writeFileSync(path.join(mainRepo, 'src', 'app.ts'), 'export const v = 1;\n');
    fs.writeFileSync(path.join(mainRepo, 'tests', 'app.test.ts'), 'export {};\n');
    fs.writeFileSync(path.join(mainRepo, '.env'), 'SECRET=123\n');

    git(mainRepo, 'add', 'package.json', 'README.md', 'docs/PLAN.md', 'src/app.ts', 'tests/app.test.ts');
    git(mainRepo, 'commit', '-m', 'feat: initial commit');

    // Second branch + merge commit for DAG lanes
    git(mainRepo, 'checkout', '-b', 'feat/branch-a');
    fs.writeFileSync(path.join(mainRepo, 'src', 'branch-a.ts'), 'export const a = 1;\n');
    git(mainRepo, 'add', 'src/branch-a.ts');
    git(mainRepo, 'commit', '-m', 'feat: branch a');
    git(mainRepo, 'checkout', 'main');
    fs.writeFileSync(path.join(mainRepo, 'src', 'app.ts'), 'export const v = 2;\n');
    git(mainRepo, 'add', 'src/app.ts');
    git(mainRepo, 'commit', '-m', 'chore: update main');
    git(mainRepo, 'merge', '--no-ff', 'feat/branch-a', '-m', 'merge feat/branch-a');

    // Add a real worktree and create BOTH branch-overlap and dirty-overlap
    git(mainRepo, 'worktree', 'add', '-b', 'codex/agent-1', wtFeature, 'main');
    fs.writeFileSync(path.join(wtFeature, 'src', 'shared.ts'), 'export const shared = "wt";\n');
    // Uncommitted edits on the SAME file in BOTH worktrees
    fs.writeFileSync(path.join(mainRepo, 'src', 'app.ts'), 'export const v = 3;\n');
    fs.writeFileSync(path.join(wtFeature, 'src', 'app.ts'), 'export const v = 4;\n');

    const overview = workspace.inspectProjectOverview(mainRepo, 'p1');
    assert.equal(overview.name, 'demo-app');
    assert.equal(overview.description, 'Sample workspace');
    assert.ok(overview.stack.some(s => s.name === 'React' && s.category === 'framework'));
    assert.ok(overview.stack.some(s => s.name === 'Tailwind CSS' && s.category === 'ui'));
    assert.ok(overview.stack.some(s => s.name === 'Tabler Icons' && s.category === 'ui'));
    assert.ok(overview.docs.some(d => d.path === 'README.md' && d.category === 'readme'));
    assert.ok(overview.plans.some(d => d.path === 'docs/PLAN.md' && d.category === 'plan'));
    assert.ok(overview.tests.some(t => t.scriptName === 'test' && t.runner === 'Node Test Runner'));
    assert.ok(!overview.docs.some(d => d.name === '.env'));

    const doc = workspace.readProjectDoc(mainRepo, 'README.md');
    assert.match(doc.content, /Demo App/);
    assert.throws(() => workspace.readProjectDoc(mainRepo, '../secret-outside.md'), /PROJECT_PATH_REJECTED/);
    assert.throws(() => workspace.readProjectDoc(mainRepo, '.env'), /PROJECT_PATH_REJECTED/);

    const gitState = await workspace.inspectProjectGit(mainRepo, 'p1', { limit: 30 });
    assert.equal(gitState.isGit, true);
    assert.equal(gitState.remoteRepo, 'example-org/demo-app');
    assert.equal(gitState.worktrees.length, 2);
    assert.ok(gitState.conflicts.some(c => c.kind === 'dirty-overlap' && c.severity === 'error' && c.files.includes('src/app.ts')));
    assert.ok(gitState.commits.length >= 4);
    assert.ok(gitState.commits.some(c => c.parents.length >= 2 && c.edges.some(e => e.kind === 'merge')));

    const headHash = gitState.commits[0].hash;
    const detail = await workspace.inspectGitCommit(mainRepo, headHash);
    assert.equal(detail.hash, headHash);
    assert.ok(detail.subject.length > 0);
    assert.rejects(() => workspace.inspectGitCommit(mainRepo, '--exec'), /PROJECT_GIT_FAILED/);

    const fileDiff = await workspace.inspectGitFileDiff(mainRepo, 'src/app.ts');
    assert.match(fileDiff.diff, /export const v = 3/);
    await assert.rejects(() => workspace.inspectGitFileDiff(mainRepo, '.env'), /PROJECT_PATH_REJECTED/);

    // Service grouping test: both worktree directories merge into ONE project entry
    const service = new ProjectService({
      dataDir,
      choose: async () => wtFeature,
      getSessionRoots: async () => [{ cwd: mainRepo, end: '2026-11-22T12:00:00Z' }, { cwd: wtFeature, end: '2026-11-22T13:00:00Z' }],
      openFolder: async () => '',
      openUrl: async () => {},
    });
    const listed = await service.list();
    assert.equal(listed.ok, true);
    assert.equal(listed.projects.length, 1);
    assert.equal(listed.projects[0].worktreeCount, 2);
    assert.ok(listed.projects[0].conflictCount >= 1);
    assert.equal(listed.projects[0].worktreePaths.length, 2);

    // Worktree create + remove lifecycle
    const created = await workspace.createWorktree(mainRepo, { branch: 'codex/agent-2', baseBranch: 'main' });
    assert.ok(fs.existsSync(created.worktreePath));
    const afterCreate = await workspace.inspectProjectGit(mainRepo, 'p1', { limit: 10 });
    assert.equal(afterCreate.worktrees.length, 3);
    const createdWt = afterCreate.worktrees.find(w => w.branch === 'codex/agent-2');
    assert.ok(createdWt);
    await workspace.removeWorktree(mainRepo, createdWt.path, afterCreate.worktrees[0].path, false);
    assert.equal(fs.existsSync(created.worktreePath), false);
  } finally {
    try { execFileSync('git', ['-C', mainRepo, 'worktree', 'prune'], { windowsHide: true }); } catch {}
    fs.rmSync(base, { recursive: true, force: true });
  }
});
