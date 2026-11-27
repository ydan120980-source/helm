'use strict';
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const workspace = require('../m1/project-workspace');

const ERRORS = new Set([
  'PROJECT_BRIDGE_UNAVAILABLE',
  'PROJECT_NOT_FOUND',
  'PROJECT_PATH_REJECTED',
  'PROJECT_DOC_UNAVAILABLE',
  'PROJECT_NOT_GIT',
  'PROJECT_GIT_FAILED',
  'PROJECT_BRANCH_INVALID',
  'PROJECT_WORKTREE_MAIN',
  'PROJECT_GITHUB_UNAVAILABLE',
  'PROJECT_PR_INVALID',
]);

function safeError(error) {
  const msg = String(error?.message || '');
  if (ERRORS.has(msg)) return msg;
  if (msg.startsWith('gh:') || msg.includes('pull request') || msg.includes('GraphQL')) return msg.slice(0, 240);
  return 'PROJECT_GIT_FAILED';
}

function projectIdForKey(key) {
  return crypto.createHash('sha256').update('project:' + key).digest('hex').slice(0, 20);
}

class ProjectService {
  constructor({ dataDir, choose, getSessionRoots = async () => [], openFolder, openUrl }) {
    this.dataDir = dataDir;
    this.file = path.join(dataDir, 'workspace-projects.json');
    this.agentProjectsFile = path.join(dataDir, 'agent-projects.json');
    this.choose = choose;
    this.getSessionRoots = getSessionRoots;
    this.openFolder = openFolder;
    this.openUrl = openUrl;
    this.registry = new Map();
    this.gitSummaryCache = new Map();
  }

  readSavedList(filePath) {
    try {
      const parsed = JSON.parse(fs.readFileSync(filePath, 'utf8'));
      return Array.isArray(parsed?.projects)
        ? parsed.projects.filter(item => typeof item === 'string' && path.isAbsolute(item))
        : [];
    } catch {
      return [];
    }
  }

  manualRoots() {
    return this.readSavedList(this.file);
  }

  saveManualRoots(list) {
    fs.mkdirSync(path.dirname(this.file), { recursive: true });
    const temp = this.file + '.' + process.pid + '.tmp';
    fs.writeFileSync(temp, JSON.stringify({ projects: list }, null, 2), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  async discoverAllGroups() {
    const manual = this.manualRoots();
    const inventoryRoots = this.readSavedList(this.agentProjectsFile);
    let sessionEntries;
    try {
      sessionEntries = await this.getSessionRoots();
    } catch {
      sessionEntries = [];
    }

    const candidates = new Map();
    const registerCandidate = (dir, source, sessionAt = null) => {
      if (typeof dir !== 'string' || !path.isAbsolute(dir) || !fs.existsSync(dir)) return;
      try {
        if (!fs.statSync(dir).isDirectory()) return;
      } catch {
        return;
      }
      const norm = workspace.normalizePath(dir);
      const prev = candidates.get(norm);
      if (!prev) {
        candidates.set(norm, { dir: path.resolve(dir), manual: source === 'manual', session: source === 'session', latestSessionAt: sessionAt });
      } else {
        if (source === 'manual') prev.manual = true;
        if (source === 'session') prev.session = true;
        if (sessionAt && (!prev.latestSessionAt || sessionAt > prev.latestSessionAt)) prev.latestSessionAt = sessionAt;
      }
    };

    for (const dir of manual) registerCandidate(dir, 'manual');
    for (const dir of inventoryRoots) registerCandidate(dir, 'manual');
    for (const entry of sessionEntries) {
      if (entry && typeof entry.cwd === 'string') registerCandidate(entry.cwd, 'session', entry.end || null);
    }

    // Group ALL sibling worktrees deterministically by normalized git common dir
    const sortedCandidates = [...candidates.values()].sort((a, b) => {
      if (a.manual !== b.manual) return a.manual ? -1 : 1;
      const cmp = String(b.latestSessionAt || '').localeCompare(String(a.latestSessionAt || ''));
      if (cmp !== 0) return cmp;
      return workspace.normalizePath(a.dir).localeCompare(workspace.normalizePath(b.dir));
    });

    const groups = new Map();
    for (const item of sortedCandidates) {
      const commonDir = await workspace.gitCommonDir(item.dir);
      const groupKey = commonDir ? `git:${commonDir}` : `dir:${workspace.normalizePath(item.dir)}`;
      if (!groups.has(groupKey)) {
        groups.set(groupKey, {
          key: groupKey,
          commonDir,
          dirs: [],
          manual: false,
          session: false,
          latestSessionAt: null,
        });
      }
      const g = groups.get(groupKey);
      g.dirs.push(item);
      if (item.manual) g.manual = true;
      if (item.session) g.session = true;
      if (item.latestSessionAt && (!g.latestSessionAt || item.latestSessionAt > g.latestSessionAt)) {
        g.latestSessionAt = item.latestSessionAt;
      }
    }

    return [...groups.values()].sort((a, b) => {
      if (a.manual !== b.manual) return a.manual ? -1 : 1;
      const cmp = String(b.latestSessionAt || '').localeCompare(String(a.latestSessionAt || ''));
      if (cmp !== 0) return cmp;
      return a.key.localeCompare(b.key);
    });
  }

  async list() {
    const groups = await this.discoverAllGroups();
    const nextRegistry = new Map();
    let fullGitQuota = 20;

    const projects = await Promise.all(groups.map(async group => {
      group.dirs.sort((a, b) => (a.manual === b.manual ? a.dir.length - b.dir.length || a.dir.localeCompare(b.dir) : a.manual ? -1 : 1));
      let root = group.dirs[0].dir;
      const id = projectIdForKey(group.key);
      const fast = group.commonDir ? workspace.fastGitSummary(group.commonDir, root, id) : null;
      if (fast?.root && fs.existsSync(fast.root)) {
        root = fast.root;
      }

      const cached = this.gitSummaryCache.get(id);
      const cacheFresh = Boolean(
        cached &&
        fast &&
        cached.stateStamp === fast.stateStamp &&
        Date.now() - cached.at < 30000
      );
      const shouldFullInspect = Boolean(
        group.commonDir &&
        !cacheFresh &&
        (group.manual || fast?.hasLinkedWorktrees || group.dirs.length > 1 || fullGitQuota-- > 0)
      );

      let git = cacheFresh ? cached.git : null;
      if (shouldFullInspect) {
        try {
          git = await workspace.inspectProjectGit(root, id, { limit: 1 });
          if (git.isGit && git.worktrees.length > 0 && fs.existsSync(git.worktrees[0].path)) {
            root = git.worktrees[0].path;
            if (workspace.normalizePath(root) !== workspace.normalizePath(group.dirs[0].dir) &&
                (!fast || workspace.normalizePath(root) !== workspace.normalizePath(fast.root))) {
              git = await workspace.inspectProjectGit(root, id, { limit: 1 });
            }
          }
          if (git?.isGit && fast) {
            this.gitSummaryCache.set(id, { at: Date.now(), stateStamp: fast.stateStamp, git });
          }
        } catch {
          git = null;
        }
      }

      const worktreesById = new Map();
      const worktreePaths = [];
      let dirtyCount = 0;
      let activeWt = null;
      if (git?.isGit) {
        for (const wt of git.worktrees) {
          worktreesById.set(wt.id, wt.path);
          worktreePaths.push(wt.path);
          dirtyCount += wt.dirtyFiles.length;
        }
        activeWt = git.worktrees.find(w => w.id === git.activeWorktreeId) || git.worktrees[0] || null;
      } else if (fast) {
        for (const [wtId, wtPath] of fast.worktreesById.entries()) {
          worktreesById.set(wtId, wtPath);
          worktreePaths.push(wtPath);
        }
      }
      for (const d of group.dirs) {
        if (!worktreePaths.some(p => workspace.normalizePath(p) === workspace.normalizePath(d.dir))) {
          worktreePaths.push(d.dir);
        }
      }

      nextRegistry.set(id, {
        id,
        root,
        mainWorktreePath: git?.worktrees?.[0]?.path ?? fast?.root ?? root,
        worktreesById,
        memberDirs: group.dirs.map(d => d.dir),
      });

      const source = group.manual && group.session ? 'both' : group.manual ? 'manual' : 'session';
      const isGit = Boolean(git?.isGit || fast);
      return {
        id,
        name: path.basename(root),
        root,
        commonDir: group.commonDir,
        source,
        isGit,
        branch: activeWt?.branch ?? fast?.branch ?? null,
        worktreeCount: git?.isGit ? git.worktrees.length : (fast ? fast.worktreeCount : 0),
        dirtyCount,
        conflictCount: git?.isGit ? git.conflicts.length : 0,
        ahead: activeWt?.ahead ?? 0,
        behind: activeWt?.behind ?? 0,
        remoteRepo: git?.remoteRepo ?? fast?.remoteRepo ?? null,
        worktreePaths,
        latestSessionAt: group.latestSessionAt,
      };
    }));

    projects.sort((a, b) => {
      if (b.conflictCount !== a.conflictCount) return b.conflictCount - a.conflictCount;
      if (b.worktreeCount !== a.worktreeCount) return b.worktreeCount - a.worktreeCount;
      if (a.source !== b.source && (a.source !== 'session' || b.source !== 'session')) {
        return a.source !== 'session' ? -1 : 1;
      }
      return String(b.latestSessionAt || '').localeCompare(String(a.latestSessionAt || '')) || a.name.localeCompare(b.name);
    });

    this.registry = nextRegistry;
    return { ok: true, projects };
  }

  async resolveProject(projectId) {
    if (typeof projectId !== 'string' || !projectId) throw Error('PROJECT_NOT_FOUND');
    if (!this.registry.size) await this.list();
    const entry = this.registry.get(projectId);
    if (!entry || !fs.existsSync(entry.root)) throw Error('PROJECT_NOT_FOUND');
    return entry;
  }

  resolveWorktreePath(entry, worktreeId) {
    if (!worktreeId) return entry.root;
    const found = entry.worktreesById.get(worktreeId);
    if (!found || !fs.existsSync(found)) throw Error('PROJECT_PATH_REJECTED');
    return found;
  }

  async add() {
    const dir = await this.choose();
    if (!dir) {
      const current = await this.list();
      return { ok: true, canceled: true, projects: current.projects };
    }
    const resolved = path.resolve(dir);
    if (!fs.existsSync(resolved) || !fs.statSync(resolved).isDirectory()) throw Error('PROJECT_PATH_REJECTED');
    const saved = this.manualRoots();
    if (!saved.some(item => workspace.normalizePath(item) === workspace.normalizePath(resolved))) {
      saved.push(resolved);
      this.saveManualRoots(saved);
    }
    const common = await workspace.gitCommonDir(resolved);
    const id = projectIdForKey(common ? `git:${common}` : `dir:${workspace.normalizePath(resolved)}`);
    const listed = await this.list();
    return { ok: true, projectId: id, projects: listed.projects };
  }

  async remove(projectId) {
    const entry = await this.resolveProject(projectId);
    const removeSet = new Set([entry.root, ...entry.memberDirs].map(workspace.normalizePath));
    const saved = this.manualRoots().filter(item => !removeSet.has(workspace.normalizePath(item)));
    this.saveManualRoots(saved);
    return this.list();
  }

  async overview(projectId) {
    const entry = await this.resolveProject(projectId);
    return { ok: true, overview: workspace.inspectProjectOverview(entry.root, entry.id) };
  }

  async readDoc(projectId, relPath) {
    const entry = await this.resolveProject(projectId);
    return { ok: true, doc: workspace.readProjectDoc(entry.root, relPath) };
  }

  async gitState(projectId, options = {}) {
    const entry = await this.resolveProject(projectId);
    const git = await workspace.inspectProjectGit(entry.root, entry.id, options || {});
    if (git.isGit) {
      entry.mainWorktreePath = git.worktrees[0]?.path ?? entry.root;
      entry.worktreesById = new Map(git.worktrees.map(wt => [wt.id, wt.path]));
      const common = workspace.gitCommonDirSync(entry.root).commonDir;
      const fast = common ? workspace.fastGitSummary(common, entry.root, entry.id) : null;
      if (fast) {
        this.gitSummaryCache.set(entry.id, { at: Date.now(), stateStamp: fast.stateStamp, git });
      }
    }
    return { ok: true, git };
  }

  async gitCommit(projectId, hash, worktreeId) {
    const entry = await this.resolveProject(projectId);
    const target = this.resolveWorktreePath(entry, worktreeId);
    return { ok: true, detail: await workspace.inspectGitCommit(target, hash) };
  }

  async gitDiff(projectId, filePath, options = {}) {
    const entry = await this.resolveProject(projectId);
    const target = this.resolveWorktreePath(entry, options?.worktreeId);
    return { ok: true, diff: await workspace.inspectGitFileDiff(target, filePath, options || {}) };
  }

  async gitFetch(projectId) {
    const entry = await this.resolveProject(projectId);
    const result = await workspace.gitFetch(entry.root);
    return { ok: true, message: result.message };
  }

  async worktreeCreate(projectId, request) {
    const entry = await this.resolveProject(projectId);
    const created = await workspace.createWorktree(entry.root, request);
    await this.list();
    return { ok: true, worktreePath: created.worktreePath };
  }

  async worktreeRemove(projectId, worktreeId, force = false) {
    const entry = await this.resolveProject(projectId);
    const wtPath = this.resolveWorktreePath(entry, worktreeId);
    await workspace.removeWorktree(entry.root, wtPath, entry.mainWorktreePath, Boolean(force));
    await this.list();
    return { ok: true };
  }

  async githubState(projectId, options = {}) {
    const entry = await this.resolveProject(projectId);
    return { ok: true, github: await workspace.inspectProjectGithub(entry.root, options || {}) };
  }

  async githubCreatePr(projectId, request) {
    const entry = await this.resolveProject(projectId);
    const created = await workspace.createGithubPr(entry.root, request);
    return { ok: true, url: created.url, number: created.number };
  }

  async revealFolder(projectId, worktreeId) {
    const entry = await this.resolveProject(projectId);
    const target = this.resolveWorktreePath(entry, worktreeId);
    await this.openFolder(target);
    return { ok: true };
  }

  async openExternalUrl(url) {
    const safe = workspace.isSafeOpenableUrl(url);
    if (!safe) return { ok: false };
    await this.openUrl(safe);
    return { ok: true };
  }
}

function installProjectWorkspace(ipcMain, valid, service) {
  const handle = (channel, fn) => {
    ipcMain.handle('project:' + channel, async (event, ...args) => {
      if (!valid(event)) throw Error('IPC_SENDER_REJECTED');
      try {
        return await fn(...args);
      } catch (error) {
        return { ok: false, error: safeError(error) };
      }
    });
  };
  handle('list', () => service.list());
  handle('add', () => service.add());
  handle('remove', id => service.remove(id));
  handle('overview', id => service.overview(id));
  handle('readDoc', (id, relPath) => service.readDoc(id, relPath));
  handle('gitState', (id, opts) => service.gitState(id, opts));
  handle('gitCommit', (id, hash, worktreeId) => service.gitCommit(id, hash, worktreeId));
  handle('gitDiff', (id, filePath, opts) => service.gitDiff(id, filePath, opts));
  handle('gitFetch', id => service.gitFetch(id));
  handle('worktreeCreate', (id, request) => service.worktreeCreate(id, request));
  handle('worktreeRemove', (id, worktreeId, force) => service.worktreeRemove(id, worktreeId, force));
  handle('githubState', (id, opts) => service.githubState(id, opts));
  handle('githubCreatePr', (id, request) => service.githubCreatePr(id, request));
  ipcMain.handle('project:openFolder', async (event, id, worktreeId) => {
    if (!valid(event)) throw Error('IPC_SENDER_REJECTED');
    try { return await service.revealFolder(id, worktreeId); } catch { return { ok: false }; }
  });
  ipcMain.handle('project:openUrl', async (event, url) => {
    if (!valid(event)) throw Error('IPC_SENDER_REJECTED');
    try { return await service.openExternalUrl(url); } catch { return { ok: false }; }
  });
}

module.exports = { ProjectService, installProjectWorkspace };
