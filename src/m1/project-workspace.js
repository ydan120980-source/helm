'use strict';
const { execFile } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const MAX_DOC_BYTES = 512 * 1024;
const MAX_DIFF_BYTES = 256 * 1024;
const MAX_TREE_DEPTH = 3;
const MAX_TREE_NODES = 120;
const MAX_MD_DEPTH = 4;
const MAX_MD_FILES = 120;
const MAX_LANG_FILES = 4000;

const IGNORED_DIRS = new Set([
  '.git', 'node_modules', 'target', 'dist', 'build', 'out', '.next', '.nuxt',
  '.svelte-kit', '.turbo', '.cache', '.parcel-cache', 'coverage', '__pycache__',
  '.venv', 'venv', '.pytest_cache', '.mypy_cache', '.ruff_cache', 'tmp',
]);

const SENSITIVE_NAME = /^\.?(?:env(?:\.|$)|auth|credentials?|tokens?|secrets?)(?:[._-]|$)|^\.claude\.json$/i;
const SENSITIVE_PATH = /(?:^|[/\\])(?:\.env(?:\.[^/\\]+)?|[^/\\]*\.pem|[^/\\]*\.key|[^/\\]*\.pfx|id_rsa[^/\\]*|id_ed25519[^/\\]*|auth\.json|credentials\.json|\.claude\.json)$/i;

function isSensitiveName(name) {
  return SENSITIVE_NAME.test(name) || SENSITIVE_PATH.test(name);
}

function normalizePath(target) {
  let resolved = path.resolve(target);
  try {
    resolved = fs.realpathSync.native(resolved);
  } catch {
    try {
      resolved = fs.realpathSync(resolved);
    } catch {}
  }
  return (process.platform === 'win32' ? resolved.toLowerCase() : resolved).replaceAll('\\', '/').replace(/\/+$/, '');
}

function safeResolveInside(root, relPath, { allowDirs = false } = {}) {
  if (typeof relPath !== 'string' || !relPath.trim() || relPath.includes('\0')) {
    throw Error('PROJECT_PATH_REJECTED');
  }
  if (path.isAbsolute(relPath) || /^[a-z]:/i.test(relPath)) {
    throw Error('PROJECT_PATH_REJECTED');
  }
  const normalizedRel = relPath.replaceAll('\\', '/').replace(/^\/+/, '');
  if (!normalizedRel || normalizedRel.split('/').some(seg => seg === '..' || seg === '.')) {
    throw Error('PROJECT_PATH_REJECTED');
  }
  for (const seg of normalizedRel.split('/')) {
    if (isSensitiveName(seg) || seg === '.git') throw Error('PROJECT_PATH_REJECTED');
  }
  const rootReal = fs.realpathSync(root);
  const full = path.resolve(rootReal, normalizedRel);
  const fullReal = fs.existsSync(full) ? fs.realpathSync(full) : full;
  const relCheck = path.relative(rootReal, fullReal);
  if (!relCheck || relCheck.startsWith('..') || path.isAbsolute(relCheck)) {
    throw Error('PROJECT_PATH_REJECTED');
  }
  const stat = fs.lstatSync(full);
  if (stat.isSymbolicLink()) throw Error('PROJECT_PATH_REJECTED');
  if (!allowDirs && !stat.isFile()) throw Error('PROJECT_PATH_REJECTED');
  return fullReal;
}

const SAFE_GIT_PREFIX = [
  '-c', 'core.fsmonitor=false',
  '-c', 'diff.external=',
  '-c', 'core.textconv=',
  '-c', 'core.pager=cat',
  '-c', 'protocol.file.allow=user',
];

function runCli(bin, args, cwd, timeoutMs = 15000) {
  const isGit = bin === 'git' || bin === 'git.exe';
  const finalArgs = isGit && !(args[0] === '-c' && args[1] === 'core.fsmonitor=false') ? [...SAFE_GIT_PREFIX, ...args] : args;
  return new Promise(resolve => {
    execFile(bin, finalArgs, {
      cwd: cwd || undefined,
      timeout: timeoutMs,
      maxBuffer: 8 * 1024 * 1024,
      windowsHide: true,
      encoding: 'utf8',
      env: { ...process.env, GIT_TERMINAL_PROMPT: '0', GCM_INTERACTIVE: 'never' },
    }, (error, stdout, stderr) => {
      resolve({
        ok: !error,
        code: typeof error?.code === 'number' ? error.code : error ? 1 : 0,
        stdout: stdout || '',
        stderr: stderr || '',
      });
    });
  });
}

function parseGitRemoteRepo(remoteUrl) {
  if (typeof remoteUrl !== 'string' || !remoteUrl.trim()) return null;
  const trimmed = remoteUrl.trim();
  let match = /^https?:\/\/(?:[^@/]+@)?github\.com\/([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+?)(?:\.git)?\/?$/i.exec(trimmed);
  if (match) return `${match[1]}/${match[2]}`;
  match = /^git@github\.com:([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+?)(?:\.git)?$/i.exec(trimmed);
  if (match) return `${match[1]}/${match[2]}`;
  match = /^ssh:\/\/git@github\.com\/([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+?)(?:\.git)?\/?$/i.exec(trimmed);
  if (match) return `${match[1]}/${match[2]}`;
  return null;
}

function gitCommonDirSync(dir) {
  if (!dir || !fs.existsSync(dir)) return { foundDotGit: false, commonDir: null };
  let cur = path.resolve(dir);
  for (let depth = 0; depth < 32; depth++) {
    const dotGit = path.join(cur, '.git');
    let st = null;
    try { st = fs.lstatSync(dotGit); } catch {}
    if (st) {
      if (st.isDirectory()) {
        const commonFile = path.join(dotGit, 'commondir');
        try {
          if (fs.existsSync(commonFile) && fs.lstatSync(commonFile).isFile()) {
            const rel = fs.readFileSync(commonFile, 'utf8').trim();
            if (rel) {
              const target = path.resolve(dotGit, rel);
              if (fs.existsSync(target)) return { foundDotGit: true, commonDir: normalizePath(target) };
            }
          }
        } catch {}
        return { foundDotGit: true, commonDir: normalizePath(dotGit) };
      }
      if (st.isFile()) {
        try {
          const text = fs.readFileSync(dotGit, 'utf8').trim();
          const m = /^gitdir:\s*(.+)$/i.exec(text.split(/\r?\n/)[0] || '');
          if (m && m[1]) {
            const rawGitDir = m[1].trim();
            const gitDir = path.isAbsolute(rawGitDir) ? rawGitDir : path.resolve(cur, rawGitDir);
            const commonFile = path.join(gitDir, 'commondir');
            if (fs.existsSync(commonFile) && fs.lstatSync(commonFile).isFile()) {
              const rel = fs.readFileSync(commonFile, 'utf8').trim();
              if (rel) {
                const commonTarget = path.resolve(gitDir, rel);
                if (fs.existsSync(commonTarget)) return { foundDotGit: true, commonDir: normalizePath(commonTarget) };
              }
            }
            if (fs.existsSync(gitDir)) return { foundDotGit: true, commonDir: normalizePath(gitDir) };
          }
        } catch {}
        return { foundDotGit: true, commonDir: null };
      }
    }
    const parent = path.dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return { foundDotGit: false, commonDir: null };
}

async function gitCommonDir(dir) {
  if (!dir || !fs.existsSync(dir)) return null;
  const fast = gitCommonDirSync(dir);
  if (fast.commonDir) return fast.commonDir;
  if (!fast.foundDotGit) return null;
  const res = await runCli('git', ['-C', dir, 'rev-parse', '--path-format=absolute', '--git-common-dir'], dir, 5000);
  let raw = res.ok ? res.stdout.trim() : '';
  if (!res.ok) {
    const fallback = await runCli('git', ['-C', dir, 'rev-parse', '--git-common-dir'], dir, 5000);
    if (!fallback.ok) return null;
    raw = fallback.stdout.trim();
  }
  if (!raw) return null;
  const abs = path.isAbsolute(raw) ? raw : path.resolve(dir, raw);
  return normalizePath(abs);
}

function gitConfigRemoteRepos(configPath) {
  try {
    const cfg = fs.readFileSync(configPath, 'utf8');
    let currentRemote = null, originRepo = null;
    const allRepos = [];
    for (const line of cfg.split(/\r?\n/)) {
      const t = line.trim();
      if (t.startsWith('[') && t.endsWith(']')) {
        const inner = t.slice(1, -1).trim();
        const m = /^remote\s+"?([^"\]]+)"?$/i.exec(inner);
        currentRemote = m ? m[1].trim() : null;
        continue;
      }
      if (!currentRemote) continue;
      const urlMatch = /^url\s*=\s*(.+)$/.exec(t);
      if (!urlMatch) continue;
      const rawUrl = urlMatch[1].trim();
      const repo = parseGitRemoteRepo(rawUrl);
      if (repo) {
        if (currentRemote === 'origin' && !originRepo) originRepo = repo;
        if (!allRepos.some(r => r.toLowerCase() === repo.toLowerCase())) allRepos.push(repo);
      } else {
        const tail = rawUrl.replace(/\/+$/, '').split(/[/:]/).pop()?.replace(/\.git$/i, '').trim();
        if (tail && !allRepos.some(r => r.toLowerCase() === tail.toLowerCase())) allRepos.push(tail);
      }
    }
    return { preferred: originRepo || allRepos.find(r => r.includes('/')) || null, allRepos };
  } catch {
    return { preferred: null, allRepos: [] };
  }
}

function resolveRenamedRepoRoot(dir) {
  if (!dir || typeof dir !== 'string' || !path.isAbsolute(dir)) return null;
  try {
    if (fs.existsSync(dir) && fs.statSync(dir).isDirectory() && gitCommonDirSync(dir).commonDir) return null;
  } catch {}
  let probe = path.resolve(dir), legacyRoot = null;
  for (let i = 0; i < 6; i++) {
    const parent = path.dirname(probe);
    if (!parent || parent === probe) break;
    let parentIsDir = false;
    try { parentIsDir = fs.statSync(parent).isDirectory(); } catch {}
    if (parentIsDir) {
      try { if (fs.statSync(probe).isDirectory() && gitCommonDirSync(probe).commonDir) return null; } catch {}
      if (!gitCommonDirSync(parent).commonDir) {
        legacyRoot = probe;
        const pName = path.basename(parent).toLowerCase();
        if (['worktrees', '.claude', 'src', 'crates'].includes(pName)) {
          probe = parent;
          continue;
        }
        break;
      }
    }
    probe = parent;
  }
  if (!legacyRoot) return null;
  const parent = path.dirname(legacyRoot), oldName = path.basename(legacyRoot).trim();
  if (!oldName || oldName.startsWith('.')) return null;
  const oldNorm = normalizePath(legacyRoot), matched = [];
  try {
    for (const entry of fs.readdirSync(parent, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const sib = path.join(parent, entry.name);
      if (normalizePath(sib) === oldNorm) continue;
      const cfgPath = path.join(sib, '.git', 'config');
      if (!fs.existsSync(cfgPath)) continue;
      const { allRepos } = gitConfigRemoteRepos(cfgPath);
      const remoteMatches = allRepos.some(repo => (repo.split('/').pop() || repo).toLowerCase() === oldName.toLowerCase());
      if (remoteMatches) {
        matched.push(sib);
        if (matched.length > 1) return null;
      }
    }
  } catch {
    return null;
  }
  return matched.length === 1 ? { canonical: matched[0], legacyRoot } : null;
}

function fastGitSummary(commonDir, fallbackRoot, projectId) {
  if (!commonDir || !fs.existsSync(commonDir)) return null;
  const commonPath = path.resolve(commonDir);
  let mainRoot = fallbackRoot;
  if (path.basename(commonPath).toLowerCase() === '.git') {
    const parent = path.dirname(commonPath);
    if (fs.existsSync(parent)) mainRoot = parent;
  }

  let branch = null;
  try {
    const headText = fs.readFileSync(path.join(commonPath, 'HEAD'), 'utf8').trim();
    const m = /^ref:\s*refs\/heads\/(.+)$/.exec(headText);
    if (m) branch = m[1].trim();
  } catch {}

  const remoteRepo = gitConfigRemoteRepos(path.join(commonPath, 'config')).preferred;

  const worktreesById = new Map();
  const worktreePaths = [];
  const mainId = worktreeIdForPath(projectId, mainRoot);
  worktreesById.set(mainId, mainRoot);
  worktreePaths.push(mainRoot);

  const wtDir = path.join(commonPath, 'worktrees');
  let hasLinkedWorktrees = false;
  try {
    if (fs.existsSync(wtDir) && fs.lstatSync(wtDir).isDirectory()) {
      for (const entry of fs.readdirSync(wtDir, { withFileTypes: true })) {
        if (!entry.isDirectory()) continue;
        const gitdirFile = path.join(wtDir, entry.name, 'gitdir');
        if (!fs.existsSync(gitdirFile)) continue;
        const raw = fs.readFileSync(gitdirFile, 'utf8').trim();
        if (!raw) continue;
        const resolvedGit = path.isAbsolute(raw) ? raw : path.resolve(path.join(wtDir, entry.name), raw);
        const wtRoot = path.basename(resolvedGit).toLowerCase() === '.git' ? path.dirname(resolvedGit) : resolvedGit;
        if (fs.existsSync(wtRoot)) {
          hasLinkedWorktrees = true;
          const wtId = worktreeIdForPath(projectId, wtRoot);
          if (!worktreesById.has(wtId)) {
            worktreesById.set(wtId, wtRoot);
            worktreePaths.push(wtRoot);
          }
        }
      }
    }
  } catch {}

  let stateStamp = 0;
  for (const name of ['HEAD', 'index', 'packed-refs']) {
    try { stateStamp = Math.max(stateStamp, Math.floor(fs.lstatSync(path.join(commonPath, name)).mtimeMs)); } catch {}
  }

  return {
    root: mainRoot,
    branch,
    remoteRepo,
    worktreesById,
    worktreePaths,
    worktreeCount: worktreePaths.length,
    hasLinkedWorktrees,
    stateStamp,
  };
}

function isSafeOpenableUrl(raw) {
  if (typeof raw !== 'string' || raw.length > 2048) return null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== 'https:' || parsed.username || parsed.password) return null;
    if (parsed.hostname.toLowerCase() !== 'github.com') return null;
    return parsed.href;
  } catch {
    return null;
  }
}

function extLanguage(name) {
  const lower = name.toLowerCase();
  const ext = path.extname(lower);
  if (ext === '.ts' || ext === '.mts' || ext === '.cts') return 'TypeScript';
  if (ext === '.tsx') return 'TSX';
  if (ext === '.js' || ext === '.mjs' || ext === '.cjs') return 'JavaScript';
  if (ext === '.jsx') return 'JSX';
  if (ext === '.rs') return 'Rust';
  if (ext === '.py') return 'Python';
  if (ext === '.go') return 'Go';
  if (ext === '.css' || ext === '.scss' || ext === '.less') return 'CSS';
  if (ext === '.html' || ext === '.htm') return 'HTML';
  if (ext === '.md' || ext === '.mdx') return 'Markdown';
  if (ext === '.json') return 'JSON';
  if (ext === '.toml' || ext === '.yaml' || ext === '.yml') return 'Config';
  if (ext === '.ps1' || ext === '.sh' || ext === '.bat') return 'Shell';
  if (ext === '.sql') return 'SQL';
  return null;
}

function categorizeDoc(relPath) {
  const base = path.basename(relPath).toUpperCase();
  const upperRel = relPath.toUpperCase();
  if (base === 'README.MD' || base.startsWith('README.')) return 'readme';
  if (base.startsWith('CHANGELOG')) return 'changelog';
  if (base === 'AGENTS.MD' || base === 'CLAUDE.MD' || base === 'CONTRIBUTING.MD' || base === 'SECURITY.MD') return 'guide';
  if (upperRel.includes('PLAN') || upperRel.includes('ROADMAP') || upperRel.includes('TODO') ||
      upperRel.includes('HANDOFF') || upperRel.includes('AUDIT') || upperRel.includes('RESULTS') ||
      upperRel.includes('MIGRATION')) return 'plan';
  return 'doc';
}

function readJsonSafe(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

function detectStackFromPackageJson(pkg, sourceLabel, addItem) {
  if (!pkg || typeof pkg !== 'object') return;
  const allDeps = { ...(pkg.dependencies || {}), ...(pkg.devDependencies || {}), ...(pkg.peerDependencies || {}) };
  const has = name => Object.hasOwn(allDeps, name);
  const ver = name => typeof allDeps[name] === 'string' ? allDeps[name] : null;

  if (has('typescript')) addItem('TypeScript', 'language', ver('typescript'), sourceLabel);
  if (has('electron')) addItem('Electron', 'runtime', ver('electron'), sourceLabel);
  if (has('@tauri-apps/api') || has('@tauri-apps/cli')) addItem('Tauri', 'runtime', ver('@tauri-apps/api') || ver('@tauri-apps/cli'), sourceLabel);
  if (has('react')) addItem('React', 'framework', ver('react'), sourceLabel);
  if (has('next')) addItem('Next.js', 'framework', ver('next'), sourceLabel);
  if (has('vue')) addItem('Vue', 'framework', ver('vue'), sourceLabel);
  if (has('svelte')) addItem('Svelte', 'framework', ver('svelte'), sourceLabel);
  if (has('express')) addItem('Express', 'framework', ver('express'), sourceLabel);
  if (has('fastify')) addItem('Fastify', 'framework', ver('fastify'), sourceLabel);

  if (has('tailwindcss') || has('@tailwindcss/vite') || has('@tailwindcss/postcss')) {
    addItem('Tailwind CSS', 'ui', ver('tailwindcss') || ver('@tailwindcss/vite'), sourceLabel);
  }
  if (Object.keys(allDeps).some(k => k.startsWith('@radix-ui/'))) addItem('Radix UI', 'ui', null, sourceLabel);
  if (Object.keys(allDeps).some(k => k.startsWith('@base-ui/'))) addItem('Base UI', 'ui', ver('@base-ui/react'), sourceLabel);
  if (has('@tabler/icons-react')) addItem('Tabler Icons', 'ui', ver('@tabler/icons-react'), sourceLabel);
  if (has('lucide-react') || has('lucide')) addItem('Lucide Icons', 'ui', ver('lucide-react') || ver('lucide'), sourceLabel);
  if (has('motion') || has('framer-motion')) addItem('Motion', 'ui', ver('motion') || ver('framer-motion'), sourceLabel);
  if (has('antd')) addItem('Ant Design', 'ui', ver('antd'), sourceLabel);
  if (has('@mui/material')) addItem('Material UI', 'ui', ver('@mui/material'), sourceLabel);
  if (has('echarts') || has('recharts')) addItem(has('echarts') ? 'ECharts' : 'Recharts', 'ui', ver('echarts') || ver('recharts'), sourceLabel);
  if (has('class-variance-authority') || has('clsx')) addItem('CVA / clsx', 'ui', ver('class-variance-authority'), sourceLabel);

  if (has('vite')) addItem('Vite', 'build', ver('vite'), sourceLabel);
  if (has('electron-builder')) addItem('electron-builder', 'build', ver('electron-builder'), sourceLabel);
  if (has('eslint')) addItem('ESLint', 'build', ver('eslint'), sourceLabel);

  if (has('vitest')) addItem('Vitest', 'test', ver('vitest'), sourceLabel);
  if (has('jest')) addItem('Jest', 'test', ver('jest'), sourceLabel);
  if (has('playwright') || has('@playwright/test')) addItem('Playwright', 'test', ver('playwright') || ver('@playwright/test'), sourceLabel);
  if (has('mocha')) addItem('Mocha', 'test', ver('mocha'), sourceLabel);
}

function inspectProjectOverview(root, projectId) {
  if (!fs.existsSync(root)) throw Error('PROJECT_NOT_FOUND');
  const name = path.basename(root);
  const stackMap = new Map();
  const addItem = (itemName, category, version, source) => {
    const key = `${category}:${itemName.toLowerCase()}`;
    if (!stackMap.has(key)) stackMap.set(key, { name: itemName, category, version: version ?? null, source });
  };

  let description = null;
  const tests = [];
  let testFilesCount = 0;

  const langCounts = new Map();
  let totalFiles = 0;
  const docs = [];
  const docResultCandidates = [];

  // Recursive file / doc / language walk
  const treeBudget = { nodes: 0 };
  function walkTree(dir, depth, relPrefix) {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return []; }
    entries.sort((a, b) => (a.isDirectory() === b.isDirectory() ? a.name.localeCompare(b.name) : a.isDirectory() ? -1 : 1));
    const result = [];
    for (const entry of entries) {
      if (entry.isSymbolicLink() || IGNORED_DIRS.has(entry.name) || isSensitiveName(entry.name)) continue;
      if (entry.name.startsWith('.') && !['.github'].includes(entry.name)) continue;
      const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (treeBudget.nodes >= MAX_TREE_NODES) continue;
        treeBudget.nodes++;
        const node = { name: entry.name, path: rel, kind: 'dir', fileCount: 0 };
        if (depth < MAX_TREE_DEPTH) {
          node.children = walkTree(full, depth + 1, rel);
          node.fileCount = countImmediateFiles(full);
        } else {
          node.fileCount = countImmediateFiles(full);
        }
        result.push(node);
      } else if (entry.isFile() && depth <= 2 && treeBudget.nodes < MAX_TREE_NODES) {
        treeBudget.nodes++;
        result.push({ name: entry.name, path: rel, kind: 'file' });
      }
    }
    return result;
  }

  function countImmediateFiles(dir) {
    try {
      return fs.readdirSync(dir, { withFileTypes: true }).filter(e => !e.isSymbolicLink() && !IGNORED_DIRS.has(e.name) && !isSensitiveName(e.name)).length;
    } catch {
      return 0;
    }
  }

  function scanStatsAndDocs(dir, depth, relPrefix) {
    if (totalFiles >= MAX_LANG_FILES && docs.length >= MAX_MD_FILES) return;
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const entry of entries) {
      if (entry.isSymbolicLink() || IGNORED_DIRS.has(entry.name) || isSensitiveName(entry.name)) continue;
      if (entry.name.startsWith('.') && entry.name !== '.github') continue;
      const rel = relPrefix ? `${relPrefix}/${entry.name}` : entry.name;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (depth < 6) scanStatsAndDocs(full, depth + 1, rel);
      } else if (entry.isFile()) {
        if (totalFiles < MAX_LANG_FILES) {
          totalFiles++;
          const lang = extLanguage(entry.name);
          if (lang) langCounts.set(lang, (langCounts.get(lang) || 0) + 1);
          if (/(?:\.test\.|\.spec\.|_test\.rs$|_test\.go$|^test_.*\.py$)/i.test(entry.name)) {
            testFilesCount++;
          }
        }
        if (depth <= MAX_MD_DEPTH && docs.length < MAX_MD_FILES && /\.(?:md|mdx)$/i.test(entry.name)) {
          try {
            const st = fs.statSync(full);
            const category = categorizeDoc(rel);
            docs.push({ path: rel, name: entry.name, category, sizeBytes: st.size, mtimeMs: Math.round(st.mtimeMs) });
            if (/RESULTS|AUDIT_REPORT|ACCEPTANCE|VERIF/i.test(entry.name)) {
              docResultCandidates.push({ path: rel, name: entry.name, mtimeMs: Math.round(st.mtimeMs) });
            }
          } catch { }
        }
      }
    }
  }

  const tree = walkTree(root, 1, '');
  scanStatsAndDocs(root, 0, '');

  // Stack & tests detection across root and common UI subpackages
  for (const relPkg of ['package.json', 'ui/package.json', 'frontend/package.json', 'app/package.json']) {
    const pkgPath = path.join(root, relPkg);
    if (!fs.existsSync(pkgPath)) continue;
    const pkg = readJsonSafe(pkgPath);
    if (!pkg) continue;
    if (relPkg === 'package.json' && typeof pkg.description === 'string' && pkg.description.trim()) {
      description = pkg.description.trim();
    }
    detectStackFromPackageJson(pkg, relPkg, addItem);
    if (relPkg === 'package.json' && pkg.scripts && typeof pkg.scripts === 'object') {
      for (const [scriptName, cmd] of Object.entries(pkg.scripts)) {
        if (typeof cmd !== 'string') continue;
        if (/^(?:test|verify|lint|typecheck|pricing:check|audit:|governance)/i.test(scriptName)) {
          const runner = cmd.includes('node --test') ? 'Node Test Runner'
            : cmd.includes('vitest') ? 'Vitest'
              : cmd.includes('jest') ? 'Jest'
                : cmd.includes('playwright') ? 'Playwright'
                  : cmd.includes('eslint') ? 'ESLint'
                    : cmd.includes('tsc') ? 'TypeScript'
                      : 'npm script';
          tests.push({
            runner,
            command: `npm run ${scriptName}`,
            scriptName,
            testFilesCount,
            detectedResults: docResultCandidates.slice(0, 8),
          });
        }
      }
    }
  }

  // Fluid Functionalism marker check
  if (fs.existsSync(path.join(root, 'ui/src/vendor/fluid')) || fs.existsSync(path.join(root, 'ui/components.json'))) {
    addItem('Fluid Functionalism', 'ui', null, 'ui/src/vendor/fluid');
  }
  if (fs.existsSync(path.join(root, 'src-tauri/tauri.conf.json')) || fs.existsSync(path.join(root, 'src-tauri/Cargo.toml'))) {
    addItem('Tauri', 'runtime', 'v2', 'src-tauri/Cargo.toml');
  }
  const cargoTomlPath = path.join(root, 'Cargo.toml');
  if (fs.existsSync(cargoTomlPath)) {
    addItem('Rust', 'language', null, 'Cargo.toml');
    try {
      const cargoText = fs.readFileSync(cargoTomlPath, 'utf8');
      if (cargoText.includes('[workspace]')) addItem('Cargo Workspace', 'build', null, 'Cargo.toml');
    } catch { }
    tests.push({
      runner: 'Cargo Test',
      command: 'cargo test',
      scriptName: 'cargo test',
      testFilesCount,
      detectedResults: docResultCandidates.slice(0, 8),
    });
  }
  if (fs.existsSync(path.join(root, 'pyproject.toml')) || fs.existsSync(path.join(root, 'requirements.txt'))) {
    addItem('Python', 'language', null, 'pyproject.toml');
  }
  if (fs.existsSync(path.join(root, 'go.mod'))) {
    addItem('Go', 'language', null, 'go.mod');
  }

  // Fill languages distribution
  const langTotal = [...langCounts.values()].reduce((s, n) => s + n, 0) || 1;
  const languages = [...langCounts.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 8)
    .map(([lang, files]) => ({
      name: lang,
      files,
      share: Math.round((files / langTotal) * 1000) / 1000,
    }));
  for (const lang of languages.slice(0, 4)) {
    if (['TypeScript', 'JavaScript', 'Rust', 'Python', 'Go'].includes(lang.name)) {
      addItem(lang.name, 'language', null, 'source scan');
    }
  }

  const orderCat = { readme: 0, guide: 1, plan: 2, changelog: 3, doc: 4 };
  docs.sort((a, b) => orderCat[a.category] - orderCat[b.category] || a.path.localeCompare(b.path));
  const plans = docs.filter(d => d.category === 'plan' || d.category === 'guide');

  return {
    projectId,
    name,
    root,
    description,
    stack: [...stackMap.values()],
    languages,
    tree,
    docs,
    plans,
    tests: tests.slice(0, 16),
    totalFiles,
    scannedAt: new Date().toISOString(),
  };
}

function readProjectDoc(root, relPath) {
  const full = safeResolveInside(root, relPath);
  if (!/\.(?:md|mdx|txt)$/i.test(full)) throw Error('PROJECT_DOC_UNAVAILABLE');
  const st = fs.statSync(full);
  const fd = fs.openSync(full, 'r');
  try {
    const limit = Math.min(st.size, MAX_DOC_BYTES);
    const buf = Buffer.alloc(limit);
    const bytesRead = fs.readSync(fd, buf, 0, limit, 0);
    return {
      path: relPath.replaceAll('\\', '/'),
      name: path.basename(full),
      content: buf.subarray(0, bytesRead).toString('utf8'),
      truncated: st.size > MAX_DOC_BYTES,
      sizeBytes: st.size,
    };
  } finally {
    fs.closeSync(fd);
  }
}

function parseWorktreeList(output) {
  const entries = [];
  let current = null;
  for (const rawLine of output.split(/\r?\n/)) {
    const line = rawLine.trimEnd();
    if (!line) {
      if (current?.path) entries.push(current);
      current = null;
      continue;
    }
    if (line.startsWith('worktree ')) {
      if (current?.path) entries.push(current);
      current = {
        path: path.resolve(line.slice(9).trim()),
        head: '',
        branch: null,
        detached: false,
        bare: false,
        locked: false,
        prunable: false,
      };
    } else if (current) {
      if (line.startsWith('HEAD ')) current.head = line.slice(5).trim();
      else if (line.startsWith('branch ')) current.branch = line.slice(7).trim().replace(/^refs\/heads\//, '');
      else if (line === 'detached') current.detached = true;
      else if (line === 'bare') current.bare = true;
      else if (line === 'locked' || line.startsWith('locked ')) current.locked = true;
      else if (line === 'prunable' || line.startsWith('prunable ')) current.prunable = true;
    }
  }
  if (current?.path) entries.push(current);
  return entries;
}

function parsePorcelainStatus(output) {
  let branch = null;
  let ahead = 0;
  let behind = 0;
  let stagedCount = 0;
  let unstagedCount = 0;
  let untrackedCount = 0;
  const dirtyFiles = [];
  const unmergedFiles = [];
  const items = [];

  for (const rawLine of output.split(/\r?\n/)) {
    if (!rawLine) continue;
    if (rawLine.startsWith('## ')) {
      const header = rawLine.slice(3);
      const aheadMatch = /ahead (\d+)/.exec(header);
      const behindMatch = /behind (\d+)/.exec(header);
      if (aheadMatch) ahead = Number(aheadMatch[1]);
      if (behindMatch) behind = Number(behindMatch[1]);
      const branchPart = header.split('...')[0];
      if (!branchPart.startsWith('No commits yet') && !branchPart.startsWith('HEAD')) {
        branch = branchPart.trim();
      }
      continue;
    }
    if (rawLine.length < 4) continue;
    const x = rawLine[0];
    const y = rawLine[1];
    let filePath = rawLine.slice(3);
    if (filePath.includes(' -> ')) filePath = filePath.split(' -> ').pop();
    filePath = filePath.replace(/^"|"$/g, '');
    dirtyFiles.push(filePath);

    const isUnmerged = x === 'U' || y === 'U' || (x === 'A' && y === 'A') || (x === 'D' && y === 'D');
    const isUntracked = x === '?' && y === '?';
    if (isUnmerged) unmergedFiles.push(filePath);
    if (isUntracked) untrackedCount++;
    else {
      if (x !== ' ') stagedCount++;
      if (y !== ' ') unstagedCount++;
    }
    const status = isUnmerged ? 'unmerged'
      : isUntracked ? 'untracked'
        : x === 'A' || y === 'A' ? 'add'
          : x === 'D' || y === 'D' ? 'delete'
            : x === 'R' || y === 'R' ? 'rename'
              : 'edit';
    items.push({
      path: filePath,
      status,
      staged: !isUntracked && x !== ' ',
      unstaged: !isUntracked && y !== ' ',
      added: 0,
      removed: 0,
    });
  }

  return { branch, ahead, behind, stagedCount, unstagedCount, untrackedCount, dirtyFiles, unmergedFiles, items };
}

function detectWorktreeConflicts(worktrees, baseBranch) {
  const conflicts = [];

  // 1. Direct unmerged conflicts in any worktree
  for (const wt of worktrees) {
    if (wt.unmergedFiles.length > 0) {
      conflicts.push({
        kind: 'unmerged',
        severity: 'error',
        summary: `工作树「${wt.name}」存在 ${wt.unmergedFiles.length} 个未解决的合并冲突文件`,
        files: wt.unmergedFiles.slice(0, 30),
        worktreeIds: [wt.id],
        branches: wt.branch ? [wt.branch] : [],
      });
    }
  }

  // 2. Live uncommitted file overlap across >= 2 worktrees (parallel agents touching same files!)
  const dirtyOwners = new Map();
  for (const wt of worktrees) {
    for (const file of wt.dirtyFiles) {
      if (!dirtyOwners.has(file)) dirtyOwners.set(file, []);
      dirtyOwners.get(file).push(wt);
    }
  }
  const overlapGroups = new Map();
  for (const [file, owners] of dirtyOwners.entries()) {
    if (owners.length < 2) continue;
    const key = owners.map(o => o.id).sort().join('|');
    if (!overlapGroups.has(key)) overlapGroups.set(key, { owners, files: [] });
    overlapGroups.get(key).files.push(file);
  }
  for (const { owners, files } of overlapGroups.values()) {
    conflicts.push({
      kind: 'dirty-overlap',
      severity: 'error',
      summary: `${owners.map(o => o.branch || o.name).join(' 与 ')} 正在同时修改 ${files.length} 个相同文件`,
      files: files.slice(0, 40),
      worktreeIds: owners.map(o => o.id),
      branches: owners.map(o => o.branch || '(detached)'),
    });
  }

  // 3. Branch delta overlap relative to baseBranch across >= 2 worktrees
  const branchOwners = new Map();
  for (const wt of worktrees) {
    if (!wt.branch || wt.branch === baseBranch) continue;
    for (const file of wt.baseChangedFiles || []) {
      if (!branchOwners.has(file)) branchOwners.set(file, []);
      branchOwners.get(file).push(wt);
    }
  }
  const branchOverlapGroups = new Map();
  for (const [file, owners] of branchOwners.entries()) {
    if (owners.length < 2) continue;
    const key = owners.map(o => o.id).sort().join('|');
    if (!branchOverlapGroups.has(key)) branchOverlapGroups.set(key, { owners, files: [] });
    branchOverlapGroups.get(key).files.push(file);
  }
  for (const { owners, files } of branchOverlapGroups.values()) {
    conflicts.push({
      kind: 'branch-overlap',
      severity: 'warning',
      summary: `分支 ${owners.map(o => o.branch || o.name).join(' 与 ')} 相对 ${baseBranch || '基准分支'} 修改了 ${files.length} 个重叠文件（合并时可能冲突）`,
      files: files.slice(0, 40),
      worktreeIds: owners.map(o => o.id),
      branches: owners.map(o => o.branch || o.name),
    });
  }

  // 4. Detached HEAD with uncommitted edits
  for (const wt of worktrees) {
    if (wt.detached && wt.dirtyFiles.length > 0) {
      conflicts.push({
        kind: 'detached',
        severity: 'warning',
        summary: `工作树「${wt.name}」处于游离 HEAD 且有 ${wt.dirtyFiles.length} 个未提交改动`,
        files: wt.dirtyFiles.slice(0, 20),
        worktreeIds: [wt.id],
        branches: [],
      });
    }
    if (wt.ahead > 0 && wt.behind > 0) {
      conflicts.push({
        kind: 'diverged',
        severity: 'warning',
        summary: `工作树「${wt.name}」(${wt.branch || 'HEAD'}) 与上游分叉：领先 ${wt.ahead}、落后 ${wt.behind}`,
        files: [],
        worktreeIds: [wt.id],
        branches: wt.branch ? [wt.branch] : [],
      });
    }
  }

  return conflicts;
}

function layoutCommitGraph(rawCommits) {
  let active = [];
  const laneColors = new Map();
  const out = [];

  for (const commit of rawCommits) {
    let lane = active.indexOf(commit.hash);
    if (lane === -1) {
      lane = active.indexOf(null);
      if (lane === -1) {
        lane = active.length;
        active.push(commit.hash);
      } else {
        active[lane] = commit.hash;
      }
    }
    const lanesBefore = Math.max(active.length, lane + 1);
    const color = laneColors.has(commit.hash) ? laneColors.get(commit.hash) : (lane % 8);
    laneColors.set(commit.hash, color);

    const edges = [];
    const next = [...active];

    // Any duplicate lane pointers expecting this commit converge to `lane`
    for (let i = 0; i < active.length; i++) {
      if (active[i] === commit.hash) {
        next[i] = null;
        if (i !== lane) {
          edges.push({ from: i, to: lane, color: laneColors.get(active[i]) ?? (i % 8), kind: 'merge' });
        }
      }
    }

    const parents = commit.parents || [];
    if (parents.length > 0) {
      const p0 = parents[0];
      const existing0 = next.indexOf(p0);
      if (existing0 !== -1) {
        edges.push({ from: lane, to: existing0, color, kind: 'branch' });
      } else {
        next[lane] = p0;
        if (!laneColors.has(p0)) laneColors.set(p0, color);
        edges.push({ from: lane, to: lane, color, kind: 'straight' });
      }
      for (let m = 1; m < parents.length; m++) {
        const pm = parents[m];
        const existingM = next.indexOf(pm);
        if (existingM !== -1) {
          const pColor = laneColors.get(pm) ?? (existingM % 8);
          edges.push({ from: lane, to: existingM, color: pColor, kind: 'merge' });
        } else {
          let target = next.indexOf(null);
          if (target === -1) {
            target = next.length;
            next.push(pm);
          } else {
            next[target] = pm;
          }
          const pColor = laneColors.has(pm) ? laneColors.get(pm) : (target % 8);
          laneColors.set(pm, pColor);
          edges.push({ from: lane, to: target, color: pColor, kind: 'merge' });
        }
      }
    }

    // Continuing non-null lanes
    for (let i = 0; i < active.length; i++) {
      if (active[i] && active[i] !== commit.hash) {
        edges.push({ from: i, to: i, color: laneColors.get(active[i]) ?? (i % 8), kind: 'straight' });
      }
    }

    while (next.length > 0 && next[next.length - 1] === null) next.pop();
    const lanesAfter = Math.max(next.length, 1);
    active = next;

    out.push({
      ...commit,
      lane,
      lanesBefore,
      lanesAfter,
      edges,
      color,
    });
  }

  return out;
}

function parseRefsDecoration(rawRefs) {
  if (!rawRefs || !rawRefs.trim()) return [];
  const badges = [];
  for (const part of rawRefs.split(',')) {
    const token = part.trim();
    if (!token) continue;
    if (token.startsWith('HEAD -> ')) {
      badges.push({ kind: 'head', label: 'HEAD' });
      badges.push({ kind: 'branch', label: token.slice(8).trim() });
    } else if (token === 'HEAD') {
      badges.push({ kind: 'head', label: 'HEAD' });
    } else if (token.startsWith('tag: ')) {
      badges.push({ kind: 'tag', label: token.slice(5).trim() });
    } else if (token.includes('/')) {
      badges.push({ kind: 'remote', label: token });
    } else {
      badges.push({ kind: 'branch', label: token });
    }
  }
  return badges;
}

function worktreeIdForPath(projectId, wtPath) {
  return crypto.createHash('sha256').update(`${projectId}:${normalizePath(wtPath)}`).digest('hex').slice(0, 16);
}

async function inspectProjectGit(root, projectId, options = {}) {
  const common = await gitCommonDir(root);
  if (!common) {
    return {
      isGit: false, projectId, activeWorktreeId: null, baseBranch: null, remoteUrl: null, remoteRepo: null,
      worktrees: [], conflicts: [], branches: [], tags: [], stashes: [], commits: [], changes: [],
      fetchedAt: new Date().toISOString(),
    };
  }

  const [wtRes, brRes, tagRes, stashRes, remoteRes] = await Promise.all([
    runCli('git', ['-C', root, 'worktree', 'list', '--porcelain'], root, 8000),
    runCli('git', ['-C', root, 'for-each-ref', '--sort=-committerdate', '--format=%(refname)\x1f%(refname:short)\x1f%(objectname)\x1f%(upstream:short)\x1f%(upstream:track)\x1f%(committerdate:iso-strict)', 'refs/heads', 'refs/remotes'], root, 8000),
    runCli('git', ['-C', root, 'for-each-ref', '--sort=-creatordate', '--format=%(refname:short)\x1f%(objectname)\x1f%(creatordate:iso-strict)', 'refs/tags'], root, 5000),
    runCli('git', ['-C', root, 'stash', 'list', '--format=%gd%x1f%s%x1f%aI'], root, 5000),
    runCli('git', ['-C', root, 'remote', 'get-url', 'origin'], root, 4000),
  ]);

  let remoteUrl = remoteRes.ok ? remoteRes.stdout.trim() : null;
  if (!remoteUrl) {
    const allRemotes = await runCli('git', ['-C', root, 'remote', '-v'], root, 4000);
    if (allRemotes.ok) {
      const firstLine = allRemotes.stdout.split(/\r?\n/).find(Boolean);
      if (firstLine) remoteUrl = firstLine.split(/\s+/)[1] || null;
    }
  }
  const remoteRepo = parseGitRemoteRepo(remoteUrl);

  // Detect base branch preference
  const localBranches = new Set();
  const branchRows = [];
  if (brRes.ok) {
    for (const line of brRes.stdout.split(/\r?\n/)) {
      if (!line.trim()) continue;
      const [fullRef, shortName, head, upstream, track, lastCommitAt] = line.split('\x1f');
      if (!fullRef || shortName === 'origin/HEAD' || fullRef.endsWith('/HEAD')) continue;
      const remote = fullRef.startsWith('refs/remotes/');
      if (!remote) localBranches.add(shortName);
      const aheadMatch = /ahead (\d+)/.exec(track || '');
      const behindMatch = /behind (\d+)/.exec(track || '');
      branchRows.push({
        name: fullRef,
        shortName,
        remote,
        current: false,
        head: head || '',
        upstream: upstream || null,
        ahead: aheadMatch ? Number(aheadMatch[1]) : 0,
        behind: behindMatch ? Number(behindMatch[1]) : 0,
        worktreeId: null,
        lastCommitAt: lastCommitAt || null,
      });
    }
  }
  const baseBranch = ['main', 'master', 'develop'].find(b => localBranches.has(b)) || [...localBranches][0] || null;

  const rawWorktrees = wtRes.ok ? parseWorktreeList(wtRes.stdout) : [{ path: path.resolve(root), head: '', branch: null, detached: false, locked: false, prunable: false }];
  const worktrees = await Promise.all(rawWorktrees.filter(wt => !wt.bare).map(async (wt, index) => {
    const wtId = worktreeIdForPath(projectId, wt.path);
    const exists = fs.existsSync(wt.path);
    let st = { branch: wt.branch, ahead: 0, behind: 0, stagedCount: 0, unstagedCount: 0, untrackedCount: 0, dirtyFiles: [], unmergedFiles: [], items: [] };
    let baseChangedFiles = [];
    if (exists) {
      const stRes = await runCli('git', ['-C', wt.path, '-c', 'core.quotepath=false', 'status', '--porcelain=v1', '-b', '-uall'], wt.path, 6000);
      if (stRes.ok) {
        st = parsePorcelainStatus(stRes.stdout);
        if (st.items.length > 500) st.items = st.items.slice(0, 500);
        if (st.dirtyFiles.length > 500) st.dirtyFiles = st.dirtyFiles.slice(0, 500);
      }
      if (baseBranch && (st.branch || wt.branch) && (st.branch || wt.branch) !== baseBranch) {
        const baseDiff = await runCli('git', ['-C', wt.path, '-c', 'core.quotepath=false', 'diff', '--name-only', `${baseBranch}...HEAD`], wt.path, 5000);
        if (baseDiff.ok) baseChangedFiles = baseDiff.stdout.split(/\r?\n/).filter(Boolean).slice(0, 200);
      }
    }
    return {
      id: wtId,
      path: wt.path,
      name: path.basename(wt.path),
      branch: st.branch || wt.branch,
      head: wt.head,
      detached: Boolean(wt.detached),
      isMain: index === 0,
      locked: Boolean(wt.locked),
      prunable: Boolean(wt.prunable) || !exists,
      dirtyFiles: st.dirtyFiles,
      stagedCount: st.stagedCount,
      unstagedCount: st.unstagedCount,
      untrackedCount: st.untrackedCount,
      unmergedFiles: st.unmergedFiles,
      ahead: st.ahead,
      behind: st.behind,
      baseChangedFiles,
      _items: st.items,
    };
  }));

  const activeWt = (options.worktreeId ? worktrees.find(w => w.id === options.worktreeId) : null)
    || worktrees.find(w => normalizePath(w.path) === normalizePath(root))
    || worktrees[0]
    || null;

  // Bind worktreeId & current flag onto branch rows
  for (const br of branchRows) {
    if (!br.remote) {
      const owner = worktrees.find(w => w.branch === br.shortName);
      if (owner) br.worktreeId = owner.id;
    }
    br.current = Boolean(activeWt && !br.remote && activeWt.branch === br.shortName);
  }

  // Enrich working changes for active worktree with numstat
  let changes = activeWt ? activeWt._items : [];
  if (activeWt && changes.length > 0 && fs.existsSync(activeWt.path)) {
    const [uStat, sStat] = await Promise.all([
      runCli('git', ['-C', activeWt.path, '-c', 'core.quotepath=false', 'diff', '--numstat'], activeWt.path, 5000),
      runCli('git', ['-C', activeWt.path, '-c', 'core.quotepath=false', 'diff', '--cached', '--numstat'], activeWt.path, 5000),
    ]);
    const stats = new Map();
    for (const res of [uStat, sStat]) {
      if (!res.ok) continue;
      for (const line of res.stdout.split(/\r?\n/)) {
        const m = /^(\d+|-)\t(\d+|-)\t(.+)$/.exec(line);
        if (!m) continue;
        const prev = stats.get(m[3]) || { added: 0, removed: 0 };
        prev.added += m[1] === '-' ? 0 : Number(m[1]);
        prev.removed += m[2] === '-' ? 0 : Number(m[2]);
        stats.set(m[3], prev);
      }
    }
    let untrackedCounted = 0;
    changes = changes.map(item => {
      const num = stats.get(item.path);
      if (num) return { ...item, added: num.added, removed: num.removed };
      if (item.status === 'untracked' && untrackedCounted < 80) {
        untrackedCounted++;
        try {
          const abs = safeResolveInside(activeWt.path, item.path);
          const st = fs.statSync(abs);
          if (st.size <= MAX_DIFF_BYTES) {
            const buf = fs.readFileSync(abs);
            if (!buf.includes(0)) {
              const text = buf.toString('utf8');
              const lines = text.length ? text.split(/\r?\n/).length : 0;
              return { ...item, added: lines };
            }
          }
        } catch { /* ignore unreadable untracked file */ }
      }
      return item;
    });
  }

  const publicWorktrees = worktrees.map(({ _items, ...wt }) => wt);
  const conflicts = detectWorktreeConflicts(publicWorktrees, baseBranch);

  const tags = [];
  if (tagRes.ok) {
    for (const line of tagRes.stdout.split(/\r?\n/).slice(0, 60)) {
      if (!line.trim()) continue;
      const [tagName, head, date] = line.split('\x1f');
      if (tagName) tags.push({ name: tagName, head: head || '', date: date || null });
    }
  }

  const stashes = [];
  if (stashRes.ok) {
    for (const line of stashRes.stdout.split(/\r?\n/).slice(0, 40)) {
      if (!line.trim()) continue;
      const [ref, msg, date] = line.split('\x1f');
      const brMatch = /^(?:WIP on|On)\s+([^:]+):\s*(.*)$/.exec(msg || '');
      stashes.push({
        ref: ref || 'stash@{0}',
        branch: brMatch ? brMatch[1] : null,
        message: brMatch ? brMatch[2] : (msg || ''),
        date: date || null,
      });
    }
  }

  // Commits DAG log
  const limit = Math.min(Math.max(Number(options.limit) || 120, 20), 300);
  const logArgs = [
    '-C', activeWt ? activeWt.path : root,
    'log', '--date-order', `--max-count=${limit}`,
    '--format=%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%aI%x1f%s%x1f%D%x1e',
  ];
  if (options.branch && typeof options.branch === 'string' && !options.branch.startsWith('-')) {
    logArgs.push(options.branch);
  } else {
    logArgs.push('--all');
  }
  if (options.query && typeof options.query === 'string' && options.query.trim()) {
    const q = options.query.trim();
    if (/^[a-f0-9]{4,40}$/i.test(q)) {
      logArgs.push('-S', q); // or ignore and filter JS below; let's filter in JS + grep!
      logArgs.pop(); logArgs.pop();
    } else {
      logArgs.push('--fixed-strings', '--grep=' + q);
    }
  }

  const logRes = await runCli('git', logArgs, root, 10000);
  const rawCommits = [];
  if (logRes.ok) {
    const wtHeads = new Map();
    for (const wt of publicWorktrees) {
      if (!wt.head) continue;
      if (!wtHeads.has(wt.head)) wtHeads.set(wt.head, []);
      wtHeads.get(wt.head).push(wt.name);
    }
    const queryLower = typeof options.query === 'string' ? options.query.trim().toLowerCase() : '';
    for (const chunk of logRes.stdout.split('\x1e')) {
      const cleaned = chunk.replace(/^\s+/, '');
      if (!cleaned) continue;
      const [hash, shortHash, parentStr, author, email, date, subject, refStr] = cleaned.split('\x1f');
      if (!hash) continue;
      if (queryLower && /^[a-f0-9]{4,40}$/i.test(queryLower) &&
          !hash.toLowerCase().startsWith(queryLower) && !subject?.toLowerCase().includes(queryLower)) {
        continue;
      }
      const refs = parseRefsDecoration(refStr);
      for (const wtName of (wtHeads.get(hash) || [])) {
        refs.push({ kind: 'worktree', label: `wt:${wtName}` });
      }
      rawCommits.push({
        hash,
        shortHash: shortHash || hash.slice(0, 7),
        parents: parentStr ? parentStr.trim().split(/\s+/).filter(Boolean) : [],
        author: author || '',
        email: email || '',
        date: date || '',
        subject: subject || '',
        refs,
      });
    }
  }

  const commits = layoutCommitGraph(rawCommits);

  return {
    isGit: true,
    projectId,
    activeWorktreeId: activeWt?.id ?? null,
    baseBranch,
    remoteUrl,
    remoteRepo,
    worktrees: publicWorktrees,
    conflicts,
    branches: branchRows,
    tags,
    stashes,
    commits,
    changes,
    fetchedAt: new Date().toISOString(),
  };
}

async function inspectGitCommit(root, hash) {
  if (typeof hash !== 'string' || !/^[a-f0-9]{4,40}$/i.test(hash)) throw Error('PROJECT_GIT_FAILED');
  const [metaRes, numRes, showRes] = await Promise.all([
    runCli('git', ['-C', root, 'show', '-s', '--format=%H%x1f%h%x1f%P%x1f%an%x1f%aI%x1f%s%x1f%D%x1f%b', hash], root, 8000),
    runCli('git', ['-C', root, 'show', '-m', '--first-parent', '--numstat', '--format=', hash], root, 8000),
    runCli('git', ['-C', root, 'show', '-m', '--first-parent', '--format=', '--unified=3', hash], root, 10000),
  ]);
  if (!metaRes.ok || !metaRes.stdout.trim()) throw Error('PROJECT_GIT_FAILED');
  const [fullHash, shortHash, parentStr, author, date, subject, refStr, ...bodyParts] = metaRes.stdout.split('\x1f');
  const body = bodyParts.join('\x1f').trim();

  const files = [];
  if (numRes.ok) {
    for (const line of numRes.stdout.split(/\r?\n/)) {
      const m = /^(\d+|-)\t(\d+|-)\t(.+)$/.exec(line);
      if (!m) continue;
      files.push({
        path: m[3],
        status: 'edit',
        added: m[1] === '-' ? 0 : Number(m[1]),
        removed: m[2] === '-' ? 0 : Number(m[2]),
      });
    }
  }

  const rawDiff = showRes.ok ? showRes.stdout : '';
  const truncated = rawDiff.length > MAX_DIFF_BYTES;
  const diff = truncated ? rawDiff.slice(0, MAX_DIFF_BYTES) : rawDiff;

  return {
    hash: fullHash,
    shortHash: shortHash || fullHash.slice(0, 7),
    parents: parentStr ? parentStr.trim().split(/\s+/).filter(Boolean) : [],
    author: author || '',
    date: date || '',
    subject: subject || '',
    body,
    refs: refStr ? refStr.split(',').map(s => s.trim()).filter(Boolean) : [],
    files,
    diff,
    truncated,
  };
}

async function inspectGitFileDiff(root, filePath, options = {}) {
  const pathSegments = typeof filePath === 'string' ? filePath.replace(/\\/g, '/').split('/').filter(Boolean) : [];
  if (typeof filePath !== 'string' || !filePath.trim() || filePath.includes('..') || path.isAbsolute(filePath) || pathSegments.some(seg => seg === '.git' || isSensitiveName(seg))) {
    throw Error('PROJECT_PATH_REJECTED');
  }
  if (typeof options.commit === 'string' && options.commit.trim()) {
    const commit = options.commit.trim();
    if (!/^[a-f0-9]{4,40}$/i.test(commit)) throw Error('PROJECT_GIT_FAILED');
    const showRes = await runCli('git', ['-C', root, '-c', 'core.quotepath=false', 'show', '-m', '--first-parent', '--format=', '--unified=3', commit, '--', filePath], root, 8000);
    const rawCommitDiff = showRes.ok ? showRes.stdout : '';
    const truncatedCommit = rawCommitDiff.length > MAX_DIFF_BYTES;
    return {
      path: filePath,
      diff: truncatedCommit ? rawCommitDiff.slice(0, MAX_DIFF_BYTES) : rawCommitDiff,
      truncated: truncatedCommit,
    };
  }
  const args = ['-C', root, '-c', 'core.quotepath=false', 'diff', '--unified=3'];
  if (options.staged) args.push('--cached');
  args.push('--', filePath);
  const res = await runCli('git', args, root, 8000);
  let raw = res.ok ? res.stdout : '';
  let untrackedTruncated = false;
  if (!raw.trim() && !options.staged) {
    // Try reading untracked text file safely inside root
    try {
      const abs = safeResolveInside(root, filePath);
      const st = fs.statSync(abs);
      const fd = fs.openSync(abs, 'r');
      const cap = Math.min(st.size, MAX_DIFF_BYTES);
      const buf = Buffer.alloc(cap);
      try { fs.readSync(fd, buf, 0, cap, 0); } finally { fs.closeSync(fd); }
      if (!buf.includes(0)) {
        const text = buf.toString('utf8');
        const allLines = text.split(/\r?\n/);
        const maxLines = 2000;
        untrackedTruncated = st.size > MAX_DIFF_BYTES || allLines.length > maxLines;
        const lines = allLines.slice(0, maxLines);
        raw = `diff --git a/${filePath} b/${filePath}\nnew file mode 100644\n--- /dev/null\n+++ b/${filePath}\n@@ -0,0 +1,${lines.length} @@\n` + lines.map(l => '+' + l).join('\n');
      }
    } catch { }
  }
  const truncated = untrackedTruncated || raw.length > MAX_DIFF_BYTES;
  return {
    path: filePath,
    diff: raw.length > MAX_DIFF_BYTES ? raw.slice(0, MAX_DIFF_BYTES) : raw,
    truncated,
  };
}

async function gitFetch(root) {
  const res = await runCli('git', ['-C', root, 'fetch', '--all', '--prune'], root, 25000);
  if (!res.ok) throw Error('PROJECT_GIT_FAILED');
  return { message: (res.stderr || res.stdout || '已完成远程同步').trim() || '已完成远程同步' };
}

async function createWorktree(root, request = {}) {
  const branch = typeof request.branch === 'string' ? request.branch.trim() : '';
  if (!branch || branch.startsWith('-')) throw Error('PROJECT_BRANCH_INVALID');
  const validRef = await runCli('git', ['check-ref-format', '--branch', branch], root, 4000);
  if (!validRef.ok) throw Error('PROJECT_BRANCH_INVALID');

  const slug = (typeof request.dirName === 'string' && request.dirName.trim() ? request.dirName.trim() : branch)
    .replace(/[^a-zA-Z0-9._-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 48) || 'worktree';
  const baseName = path.basename(path.resolve(root));
  const parentDir = path.dirname(path.resolve(root));
  const targetPath = path.join(parentDir, `${baseName}-${slug}`);
  if (fs.existsSync(targetPath)) throw Error('PROJECT_PATH_REJECTED');

  const baseBranch = typeof request.baseBranch === 'string' && request.baseBranch.trim() && !request.baseBranch.startsWith('-')
    ? request.baseBranch.trim() : null;
  const branchExists = await runCli('git', ['-C', root, 'show-ref', '--verify', '--quiet', `refs/heads/${branch}`], root, 4000);
  const args = branchExists.ok
    ? ['-C', root, 'worktree', 'add', targetPath, branch]
    : ['-C', root, 'worktree', 'add', '-b', branch, targetPath, ...(baseBranch ? [baseBranch] : [])];
  const res = await runCli('git', args, root, 15000);
  if (!res.ok) throw Error('PROJECT_GIT_FAILED');
  return { worktreePath: targetPath };
}

async function removeWorktree(root, worktreePath, mainWorktreePath, force = false) {
  if (normalizePath(worktreePath) === normalizePath(mainWorktreePath)) throw Error('PROJECT_WORKTREE_MAIN');
  const args = ['-C', root, 'worktree', 'remove', ...(force ? ['--force'] : []), worktreePath];
  const res = await runCli('git', args, root, 15000);
  if (!res.ok) throw Error('PROJECT_GIT_FAILED');
}

async function inspectProjectGithub(root, options = {}) {
  const remoteRes = await runCli('git', ['-C', root, 'remote', 'get-url', 'origin'], root, 4000);
  let remoteUrl = remoteRes.ok ? remoteRes.stdout.trim() : null;
  if (!remoteUrl) {
    const allRemotes = await runCli('git', ['-C', root, 'remote', '-v'], root, 4000);
    if (allRemotes.ok) {
      const firstLine = allRemotes.stdout.split(/\r?\n/).find(Boolean);
      if (firstLine) remoteUrl = firstLine.split(/\s+/)[1] || null;
    }
  }
  const remoteRepo = parseGitRemoteRepo(remoteUrl);
  const authRes = await runCli('gh', ['auth', 'status'], root, 6000);
  const combinedAuth = `${authRes.stdout}\n${authRes.stderr}`;
  const loginMatch = /Logged in to github\.com account\s+([A-Za-z0-9-]+)|account\s+([A-Za-z0-9-]+)/i.exec(combinedAuth);
  const login = authRes.ok ? (loginMatch?.[1] || loginMatch?.[2] || null) : null;

  if (!authRes.ok || !login) {
    return {
      available: false, authSource: 'none', login: null, remoteRepo, repoInfo: null,
      myCommits: [], pullRequests: [], issues: [],
      error: '未检测到可用的 GitHub CLI 登录态，请先执行 gh auth login 或在设置页连接账号。',
      fetchedAt: new Date().toISOString(),
    };
  }
  if (!remoteRepo) {
    return {
      available: false, authSource: 'gh-cli', login, remoteRepo: null, repoInfo: null,
      myCommits: [], pullRequests: [], issues: [],
      error: '当前仓库未配置 GitHub 远程地址（origin）。',
      fetchedAt: new Date().toISOString(),
    };
  }

  const prState = ['open', 'closed', 'all'].includes(options.prState) ? options.prState : 'all';
  const issueState = ['open', 'closed', 'all'].includes(options.issueState) ? options.issueState : 'open';
  const branchParam = typeof options.branch === 'string' && options.branch.trim() && !options.branch.startsWith('-')
    ? `&sha=${encodeURIComponent(options.branch.trim())}` : '';

  const [repoRes, prRes, issueRes, commitRes] = await Promise.all([
    runCli('gh', ['repo', 'view', remoteRepo, '--json', 'nameWithOwner,description,isPrivate,defaultBranchRef,url,stargazerCount,forkCount,issues,pushedAt'], root, 12000),
    runCli('gh', ['pr', 'list', '--repo', remoteRepo, '--state', prState, '--limit', '30', '--json', 'number,title,state,isDraft,author,headRefName,baseRefName,createdAt,updatedAt,url,additions,deletions,reviewDecision,statusCheckRollup,body'], root, 12000),
    runCli('gh', ['issue', 'list', '--repo', remoteRepo, '--state', issueState, '--limit', '30', '--json', 'number,title,state,author,labels,comments,createdAt,updatedAt,url,body'], root, 12000),
    runCli('gh', ['api', `repos/${remoteRepo}/commits?author=${encodeURIComponent(login)}&per_page=25${branchParam}`], root, 12000),
  ]);

  let repoInfo = null;
  if (repoRes.ok) {
    try {
      const r = JSON.parse(repoRes.stdout);
      repoInfo = {
        fullName: r.nameWithOwner || remoteRepo,
        description: r.description || null,
        isPrivate: Boolean(r.isPrivate),
        defaultBranch: r.defaultBranchRef?.name || 'main',
        url: r.url || `https://github.com/${remoteRepo}`,
        stargazerCount: Number(r.stargazerCount || 0),
        forkCount: Number(r.forkCount || 0),
        openIssueCount: Number(r.issues?.totalCount || 0),
        pushedAt: r.pushedAt || null,
      };
    } catch { }
  }

  const pullRequests = [];
  if (prRes.ok) {
    try {
      for (const pr of JSON.parse(prRes.stdout)) {
        const rollup = Array.isArray(pr.statusCheckRollup) ? pr.statusCheckRollup : [];
        const failed = rollup.filter(c => c.conclusion === 'FAILURE' || c.state === 'FAILURE' || c.conclusion === 'ERROR').length;
        const pending = rollup.filter(c => c.status === 'IN_PROGRESS' || c.state === 'PENDING').length;
        const checksSummary = !rollup.length ? null : failed ? `${failed} 项检查失败` : pending ? `${pending} 项进行中` : `${rollup.length} 项检查通过`;
        pullRequests.push({
          number: pr.number,
          title: pr.title || '',
          state: pr.state || 'OPEN',
          isDraft: Boolean(pr.isDraft),
          author: pr.author?.login || '',
          headRef: pr.headRefName || '',
          baseRef: pr.baseRefName || '',
          createdAt: pr.createdAt || '',
          updatedAt: pr.updatedAt || '',
          url: pr.url || `https://github.com/${remoteRepo}/pull/${pr.number}`,
          additions: Number(pr.additions || 0),
          deletions: Number(pr.deletions || 0),
          reviewDecision: pr.reviewDecision || null,
          checksSummary,
          body: typeof pr.body === 'string' ? pr.body.slice(0, 16000) : '',
        });
      }
    } catch { }
  }

  const issues = [];
  if (issueRes.ok) {
    try {
      for (const issue of JSON.parse(issueRes.stdout)) {
        issues.push({
          number: issue.number,
          title: issue.title || '',
          state: issue.state || 'OPEN',
          author: issue.author?.login || '',
          labels: Array.isArray(issue.labels) ? issue.labels.map(l => l.name).filter(Boolean) : [],
          commentsCount: Array.isArray(issue.comments) ? issue.comments.length : Number(issue.comments?.totalCount || 0),
          createdAt: issue.createdAt || '',
          updatedAt: issue.updatedAt || '',
          url: issue.url || `https://github.com/${remoteRepo}/issues/${issue.number}`,
          body: typeof issue.body === 'string' ? issue.body.slice(0, 16000) : '',
        });
      }
    } catch { }
  }

  const myCommits = [];
  if (commitRes.ok) {
    try {
      for (const item of JSON.parse(commitRes.stdout)) {
        if (!item?.sha) continue;
        myCommits.push({
          sha: item.sha,
          shortSha: item.sha.slice(0, 7),
          message: String(item.commit?.message || '').split(/\r?\n/)[0],
          author: item.commit?.author?.name || login,
          login: item.author?.login || login,
          date: item.commit?.author?.date || '',
          url: item.html_url || `https://github.com/${remoteRepo}/commit/${item.sha}`,
        });
      }
    } catch { }
  }

  const error = !repoRes.ok && !prRes.ok && !issueRes.ok ? 'PROJECT_GITHUB_UNAVAILABLE' : null;
  return {
    available: !error,
    authSource: 'gh-cli',
    login,
    remoteRepo,
    repoInfo,
    myCommits,
    pullRequests,
    issues,
    error,
    fetchedAt: new Date().toISOString(),
  };
}

async function createGithubPr(root, request = {}) {
  const title = typeof request.title === 'string' ? request.title.trim() : '';
  const body = typeof request.body === 'string' ? request.body : '';
  const head = typeof request.head === 'string' ? request.head.trim() : '';
  const base = typeof request.base === 'string' ? request.base.trim() : '';
  if (!title || !head || !base || head.startsWith('-') || base.startsWith('-')) throw Error('PROJECT_PR_INVALID');

  const remoteRes = await runCli('git', ['-C', root, 'remote', 'get-url', 'origin'], root, 4000);
  const remoteRepo = parseGitRemoteRepo(remoteRes.ok ? remoteRes.stdout.trim() : null);
  if (!remoteRepo) throw Error('PROJECT_GITHUB_UNAVAILABLE');

  const args = ['pr', 'create', '--repo', remoteRepo, '--head', head, '--base', base, '--title', title, '--body', body];
  if (request.draft) args.push('--draft');
  const res = await runCli('gh', args, root, 25000);
  if (!res.ok) {
    throw Error(res.stderr.trim() || 'PROJECT_GITHUB_UNAVAILABLE');
  }
  const url = res.stdout.trim().split(/\r?\n/).pop() || `https://github.com/${remoteRepo}/pulls`;
  const m = /\/pull\/(\d+)/.exec(url);
  return { url, number: m ? Number(m[1]) : null };
}

module.exports = {
  isSensitiveName,
  safeResolveInside,
  parseGitRemoteRepo,
  gitConfigRemoteRepos,
  resolveRenamedRepoRoot,
  gitCommonDir,
  gitCommonDirSync,
  fastGitSummary,
  isSafeOpenableUrl,
  inspectProjectOverview,
  readProjectDoc,
  inspectProjectGit,
  detectWorktreeConflicts,
  layoutCommitGraph,
  inspectGitCommit,
  inspectGitFileDiff,
  gitFetch,
  createWorktree,
  removeWorktree,
  inspectProjectGithub,
  createGithubPr,
  worktreeIdForPath,
  normalizePath,
};
