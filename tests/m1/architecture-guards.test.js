'use strict';
// Machine-enforceable architecture guards (ADR-001 through ADR-011).
// Prevents circular dependencies, layer inversions, cross-stack SSOT drift,
// uncached Rust regexes, bare JSON state writes, IPC contract drift, brand drift,
// duplicate body MutationObservers, and CSS debt growth.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');

function walkFiles(dir, predicate) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walkFiles(full, predicate));
    else if (!predicate || predicate(full)) out.push(full);
  }
  return out;
}

function stripJsComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:\\])\/\/[^\n]*/g, '$1');
}

function findSccs(nodes, edges) {
  let nextIndex = 0;
  const index = new Map();
  const low = new Map();
  const onStack = new Set();
  const stack = [];
  const cycles = [];

  function visit(node) {
    index.set(node, nextIndex);
    low.set(node, nextIndex);
    nextIndex += 1;
    stack.push(node);
    onStack.add(node);

    for (const target of edges.get(node) || []) {
      if (!index.has(target)) {
        visit(target);
        low.set(node, Math.min(low.get(node), low.get(target)));
      } else if (onStack.has(target)) {
        low.set(node, Math.min(low.get(node), index.get(target)));
      }
    }

    if (low.get(node) === index.get(node)) {
      const component = [];
      let member;
      do {
        member = stack.pop();
        onStack.delete(member);
        component.push(member);
      } while (member !== node);
      if (component.length > 1) cycles.push(component.sort());
    }
  }

  for (const node of nodes) {
    if (!index.has(node)) visit(node);
  }
  return cycles;
}

function extractRustCrateDeps(source, modSet, selfMod) {
  const clean = source.replace(/\/\/[^\n]*/g, '').replace(/\/\*[\s\S]*?\*\//g, '');
  const deps = new Set();
  for (const match of clean.matchAll(/(?:crate|super)::([a-z0-9_]+)/g)) {
    if (modSet.has(match[1]) && match[1] !== selfMod) deps.add(match[1]);
  }
  const groupRe = /(?:crate|super)::\{/g;
  let match;
  while ((match = groupRe.exec(clean)) !== null) {
    let i = match.index + match[0].length;
    let depth = 1;
    let token = '';
    while (i < clean.length && depth > 0) {
      const ch = clean[i++];
      if (ch === '{') {
        depth += 1;
      } else if (ch === '}') {
        depth -= 1;
        if (depth === 0) {
          const hit = token.trim().match(/^([a-z0-9_]+)/);
          if (hit && modSet.has(hit[1]) && hit[1] !== selfMod) deps.add(hit[1]);
        }
      } else if (ch === ',' && depth === 1) {
        const hit = token.trim().match(/^([a-z0-9_]+)/);
        if (hit && modSet.has(hit[1]) && hit[1] !== selfMod) deps.add(hit[1]);
        token = '';
      } else if (depth === 1) {
        token += ch;
      }
    }
  }
  return [...deps].sort();
}

function rustModuleCycles(dir) {
  const entries = fs.readdirSync(dir, { withFileTypes: true });
  const modSet = new Set();
  const filesByMod = new Map();
  for (const entry of entries) {
    if (entry.isFile() && entry.name.endsWith('.rs') && entry.name !== 'lib.rs' && entry.name !== 'main.rs') {
      const mod = entry.name.slice(0, -3);
      modSet.add(mod);
      filesByMod.set(mod, [path.join(dir, entry.name)]);
    } else if (entry.isDirectory() && fs.existsSync(path.join(dir, entry.name, 'mod.rs'))) {
      modSet.add(entry.name);
      filesByMod.set(
        entry.name,
        walkFiles(path.join(dir, entry.name), file => file.endsWith('.rs'))
      );
    }
  }
  const edges = new Map();
  for (const [mod, files] of filesByMod) {
    const deps = new Set();
    for (const file of files) {
      for (const dep of extractRustCrateDeps(fs.readFileSync(file, 'utf8'), modSet, mod)) {
        deps.add(dep);
      }
    }
    edges.set(mod, [...deps].sort());
  }
  return findSccs([...modSet].sort(), edges);
}

function resolveJsTarget(fromFile, spec) {
  if (!spec.startsWith('.')) return null;
  const base = path.resolve(path.dirname(fromFile), spec);
  for (const candidate of [base, `${base}.js`, `${base}.json`, path.join(base, 'index.js')]) {
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) return candidate;
  }
  return null;
}

function resolveTsTarget(fromFile, spec) {
  const uiSrc = path.join(ROOT, 'ui/src');
  let base;
  if (spec.startsWith('.')) {
    base = path.resolve(path.dirname(fromFile), spec);
  } else if (spec.startsWith('@ui/')) {
    base = path.join(uiSrc, spec.slice(4));
  } else if (spec.startsWith('@/')) {
    base = path.join(uiSrc, 'vendor/fluid', spec.slice(2));
  } else {
    return null;
  }
  const extensions = ['', '.ts', '.tsx', '.mts', '/index.ts', '/index.tsx'];
  for (const ext of extensions) {
    const candidate = base + ext;
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) return candidate;
  }
  return null;
}

function extractBalancedBrackets(text, marker) {
  const start = text.indexOf(marker);
  if (start < 0) return null;
  let i = start + marker.length;
  let depth = 1;
  while (i < text.length && depth > 0) {
    if (text[i] === '[') depth += 1;
    else if (text[i] === ']') depth -= 1;
    i += 1;
  }
  return depth === 0 ? text.slice(start + marker.length, i - 1) : null;
}

test('JS backend (src/m1 + src/quota) has zero circular dependencies and strict downward layering', () => {
  const files = [
    ...walkFiles(path.join(ROOT, 'src/m1'), f => f.endsWith('.js')),
    ...walkFiles(path.join(ROOT, 'src/quota'), f => f.endsWith('.js')),
  ];
  const rel = file => path.relative(ROOT, file).replace(/\\/g, '/');
  const nodeSet = new Set(files.map(rel));
  const edges = new Map();
  const layerViolations = [];

  for (const file of files) {
    const from = rel(file);
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    const deps = new Set();
    for (const match of text.matchAll(/\brequire\(\s*['"]([^'"]+)['"]\s*\)/g)) {
      const target = resolveJsTarget(file, match[1]);
      if (!target) continue;
      const to = rel(target);
      if (nodeSet.has(to) && to !== from) deps.add(to);
      if (from.startsWith('src/m1/') && to.startsWith('src/quota/')) {
        layerViolations.push(`${from} -> ${to} (src/m1 must never depend on src/quota)`);
      }
      if (/^(design|ui|scripts)\//.test(to)) {
        layerViolations.push(`${from} -> ${to} (backend must never depend on UI/scripts)`);
      }
    }
    edges.set(from, [...deps].sort());
  }

  assert.deepEqual(layerViolations, [], 'JS backend layer boundary violations found');
  assert.deepEqual(
    findSccs([...nodeSet].sort(), edges),
    [],
    'Circular require() detected in JS backend; extract shared leaf symbols instead'
  );
});

test('React UI (ui/src) has zero circular imports', () => {
  const uiSrc = path.join(ROOT, 'ui/src');
  const files = walkFiles(uiSrc, f => /\.(tsx?|mts)$/.test(f));
  const rel = file => path.relative(uiSrc, file).replace(/\\/g, '/');
  const nodeSet = new Set(files.map(rel));
  const edges = new Map();

  for (const file of files) {
    const from = rel(file);
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    const deps = new Set();
    for (const match of text.matchAll(/\b(?:import|export)\s+(?:type\s+)?(?:[\s\S]*?\s+from\s+)?['"]([^'"]+)['"]/g)) {
      const target = resolveTsTarget(file, match[1]);
      if (!target) continue;
      const to = rel(target);
      if (nodeSet.has(to) && to !== from) deps.add(to);
    }
    edges.set(from, [...deps].sort());
  }

  assert.deepEqual(
    findSccs([...nodeSet].sort(), edges),
    [],
    'Circular import detected in ui/src/'
  );
});

test('Rust workspace crates have zero intra-crate circular module dependencies', () => {
  const dirs = [
    'crates/project-workspace/src',
    'crates/helm-governance/src',
    'crates/usage-engine/src',
    'crates/quota-engine/src',
    'src-tauri/src',
  ];
  const found = {};
  for (const dir of dirs) {
    const cycles = rustModuleCycles(path.join(ROOT, dir));
    if (cycles.length) found[dir] = cycles;
  }
  assert.deepEqual(
    found,
    {},
    'Circular Rust crate module dependency detected; extract a leaf model/bus module to keep a DAG'
  );
});

test('workspace versions and lint inheritance stay single-sourced across JS, Rust, and Tauri', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  const tauriConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8'));
  const rootCargo = fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8');
  const workspaceVersion = rootCargo.match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/)?.[1];

  assert.ok(workspaceVersion, 'root Cargo.toml must define [workspace.package].version');
  assert.equal(workspaceVersion, pkg.version, 'Cargo workspace version must match package.json');
  assert.equal(tauriConf.version, pkg.version, 'src-tauri/tauri.conf.json version must match package.json');
  assert.equal(
    Boolean(pkg.dependencies && pkg.dependencies['lucide-react']),
    false,
    'lucide-react is unreachable and must stay removed (use tablerIcons)'
  );

  for (const member of [
    'crates/project-workspace/Cargo.toml',
    'crates/helm-governance/Cargo.toml',
    'crates/usage-engine/Cargo.toml',
    'crates/quota-engine/Cargo.toml',
    'src-tauri/Cargo.toml',
  ]) {
    const text = fs.readFileSync(path.join(ROOT, member), 'utf8');
    assert.match(text, /version\.workspace\s*=\s*true/, `${member} must inherit version.workspace = true`);
    assert.match(text, /\[lints\]\s*\r?\nworkspace\s*=\s*true/, `${member} must inherit [lints] workspace = true`);
  }
});

test('cross-stack builtin Agent SSOT parity across JS catalog, Rust, CSS tokens, React kit, and SVGs', () => {
  const catalog = require(path.join(ROOT, 'src/m1/agent-catalog.js'));
  const builtin = Object.keys(catalog.agents).sort();

  const rustCatalog = fs.readFileSync(path.join(ROOT, 'crates/usage-engine/src/agent_catalog.rs'), 'utf8');
  for (const id of builtin) {
    assert.ok(rustCatalog.includes(`"${id}"`), `crates/usage-engine/src/agent_catalog.rs missing builtin agent "${id}"`);
  }

  const tones = fs.readFileSync(path.join(ROOT, 'ui/src/kit/charts/tones.ts'), 'utf8');
  const agentTones = [...tones.matchAll(/"agent:([a-z0-9-]+)"/g)].map(m => m[1]).sort();
  const seriesTones = [...tones.matchAll(/"series:([a-z0-9-]+)"/g)].map(m => m[1]).filter(x => x !== 'other').sort();
  assert.deepEqual(agentTones, builtin, 'ui/src/kit/charts/tones.ts agent:* entries must match agent-catalog.js');
  assert.deepEqual(seriesTones, builtin, 'ui/src/kit/charts/tones.ts series:* entries must match agent-catalog.js');

  const agentMark = fs.readFileSync(path.join(ROOT, 'ui/src/kit/agent-mark.tsx'), 'utf8');
  const dotIds = [...agentMark.matchAll(/["']?([a-z0-9]+)["']?:\s*"bg-agent-([a-z0-9-]+)"/g)]
    .filter(m => m[1] === m[2])
    .map(m => m[1])
    .sort();
  assert.deepEqual(dotIds, builtin, 'ui/src/kit/agent-mark.tsx AgentMark dots map must match agent-catalog.js');

  const tokensCss = fs.readFileSync(path.join(ROOT, 'design/desktop-reference/tokens.css'), 'utf8');
  const indexCss = fs.readFileSync(path.join(ROOT, 'ui/src/theme/index.css'), 'utf8');
  for (const id of builtin) {
    assert.ok(tokensCss.includes(`--agent-${id}:`), `tokens.css missing --agent-${id}`);
    assert.ok(indexCss.includes(`--color-agent-${id}:`), `ui/src/theme/index.css missing --color-agent-${id}`);
  }

  const svgs = fs.readdirSync(path.join(ROOT, 'design/desktop-reference/assets/agents'))
    .filter(f => f.endsWith('.svg'))
    .map(f => f.slice(0, -4))
    .sort();
  const missingSvgs = builtin.filter(id => !svgs.includes(id));
  const extraSvgs = svgs.filter(id => !builtin.includes(id) && id !== 'codebuddy');
  assert.deepEqual(missingSvgs, [], 'Missing agent SVG icon(s) in design/desktop-reference/assets/agents/');
  assert.deepEqual(extraSvgs, [], 'Unexpected orphan agent SVG icon(s) outside builtin catalog + codebuddy');
});

test('protocol defaults and provider catalog stay single-sourced with zero hardcoded User-Agent literals', () => {
  assert.equal(
    fs.existsSync(path.join(ROOT, 'crates/quota-engine/data/provider-catalog.json')),
    false,
    'Duplicate crates/quota-engine/data/provider-catalog.json must not exist; use src/quota/provider-catalog.json'
  );
  assert.equal(
    fs.existsSync(path.join(ROOT, 'src/quota/provider-catalog.json')),
    true,
    'Canonical src/quota/provider-catalog.json must exist'
  );

  const catalog = JSON.parse(fs.readFileSync(path.join(ROOT, 'src/quota/provider-catalog.json'), 'utf8'));
  const routedProviders = new Set(Object.values(catalog.routes || {}).map(route => route.provider));
  const stalePlanned = (catalog.planned || []).filter(provider => routedProviders.has(provider));
  assert.deepEqual(
    stalePlanned,
    [],
    'src/quota/provider-catalog.json "planned" must only list providers with zero live routes (ADR-009)'
  );

  const hardcodedUa = [];
  for (const dir of ['src', 'crates/project-workspace/src', 'crates/helm-governance/src', 'crates/usage-engine/src', 'crates/quota-engine/src', 'src-tauri/src']) {
    for (const file of walkFiles(path.join(ROOT, dir), f => /\.(js|rs)$/.test(f))) {
      const text = fs.readFileSync(file, 'utf8');
      if (text.includes('AgentUsage-Quota/1')) {
        hardcodedUa.push(path.relative(ROOT, file).replace(/\\/g, '/'));
      }
    }
  }
  assert.deepEqual(
    hardcodedUa,
    [],
    'Hardcoded "AgentUsage-Quota/1" literal found; read from src/quota/protocol-defaults.json / protocol_defaults::current()'
  );
});

test('Rust production code caches static Regex::new calls via LazyLock or OnceLock', () => {
  const uncached = [];
  for (const dir of ['crates/project-workspace/src', 'crates/helm-governance/src', 'crates/usage-engine/src', 'crates/quota-engine/src', 'src-tauri/src']) {
    for (const file of walkFiles(path.join(ROOT, dir), f => f.endsWith('.rs'))) {
      const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
      lines.forEach((line, idx) => {
        if (!/Regex::new\(/.test(line)) return;
        const window = lines.slice(Math.max(0, idx - 3), idx + 2).join(' ');
        if (/LazyLock|OnceLock|&format!|macro_rules/.test(window)) return;
        uncached.push(`${path.relative(ROOT, file).replace(/\\/g, '/')}:${idx + 1}: ${line.trim()}`);
      });
    }
  }
  assert.deepEqual(
    uncached,
    [],
    'Uncached static Regex::new() found in Rust code; hoist into std::sync::LazyLock<Regex>'
  );
});

test('Tauri IPC commands invoked by ui/src/data/bridges.ts exist in src-tauri/src/reader.rs generate_handler!', () => {
  const bridges = fs.readFileSync(path.join(ROOT, 'ui/src/data/bridges.ts'), 'utf8');
  const reader = fs.readFileSync(path.join(ROOT, 'src-tauri/src/reader.rs'), 'utf8');
  const block = extractBalancedBrackets(reader, 'tauri::generate_handler![');
  assert.ok(block, 'Failed to parse tauri::generate_handler![...] in src-tauri/src/reader.rs');

  const handlers = new Set(
    [...block.matchAll(/(?:[a-z0-9_]+::)*([a-z0-9_]+)\s*,/g)].map(m => m[1])
  );
  const invoked = [...new Set([...bridges.matchAll(/\binvoke\(\s*["']([a-z0-9_]+)["']/g)].map(m => m[1]))].sort();
  assert.ok(invoked.length >= 50, `Expected >=50 Tauri invokes in bridges.ts, found ${invoked.length}`);

  const missing = invoked.filter(cmd => !handlers.has(cmd));
  assert.deepEqual(
    missing,
    [],
    'ui/src/data/bridges.ts invokes Tauri command(s) missing from src-tauri/src/reader.rs generate_handler![]'
  );
});

test('JS backend persists state files through src/m1/fs-atomic.js (no unapproved bare writeFileSync)', () => {
  // Explicit allowlist of non-state-JSON writeFileSync sites (fd stream flush, exclusive temp files,
  // encrypted vault temp+rename, and user-dialog export path).
  const allowedFiles = new Set([
    'src/m1/fs-atomic.js',
    'src/m1/native.js',
    'src/quota/agent-install-engine.js',
    'src/quota/config-manager.js',
    'src/quota/main.js',
    'src/quota/provider-secret-store.js',
  ]);
  const violations = [];
  for (const dir of ['src/m1', 'src/quota']) {
    for (const file of walkFiles(path.join(ROOT, dir), f => f.endsWith('.js'))) {
      const rel = path.relative(ROOT, file).replace(/\\/g, '/');
      if (allowedFiles.has(rel)) continue;
      const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
      lines.forEach((line, idx) => {
        if (/\bwriteFileSync\b/.test(line)) {
          violations.push(`${rel}:${idx + 1}: ${line.trim()}`);
        }
      });
    }
  }
  assert.deepEqual(
    violations,
    [],
    'Unapproved fs.writeFileSync found in JS backend; use src/m1/fs-atomic.js (writeJsonAtomic/writeTextAtomic)'
  );
});

test('CSS theme layer debt ratchet prevents new !important or raw hex literals in ui/src/theme/', () => {
  // Monotonic upper bounds established after B0-B7 cleanup; debt may only decrease.
  const MAX_IMPORTANT = 20;
  const MAX_HEX = 24;
  let importantCount = 0;
  let hexCount = 0;
  for (const file of walkFiles(path.join(ROOT, 'ui/src/theme'), f => f.endsWith('.css'))) {
    const clean = fs.readFileSync(file, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
    importantCount += (clean.match(/!important/g) || []).length;
    hexCount += (clean.match(/#[0-9a-fA-F]{3,8}\b/g) || []).length;
  }
  assert.ok(
    importantCount <= MAX_IMPORTANT,
    `ui/src/theme !important count grew (${importantCount} > ${MAX_IMPORTANT}); fix specificity instead of adding !important`
  );
  assert.ok(
    hexCount <= MAX_HEX,
    `ui/src/theme raw hex literal count grew (${hexCount} > ${MAX_HEX}); use design tokens from tokens.css`
  );
});

function extractObjectKeys(source, anchor) {
  const at = source.indexOf(anchor);
  assert.ok(at >= 0, `Anchor not found: ${anchor}`);
  const open = source.indexOf('{', at + anchor.length);
  assert.ok(open >= 0, `Opening brace not found after: ${anchor}`);
  let i = open + 1;
  let depth = 1;
  while (i < source.length && depth > 0) {
    if (source[i] === '{') depth += 1;
    else if (source[i] === '}') depth -= 1;
    i += 1;
  }
  const body = source.slice(open + 1, i - 1);
  // Extract top-level property names at brace depth 0.
  const keys = [];
  let brace = 0;
  let paren = 0;
  let bracket = 0;
  let current = '';
  for (let idx = 0; idx < body.length; idx += 1) {
    const ch = body[idx];
    if (ch === '{') brace += 1;
    else if (ch === '}') brace -= 1;
    else if (ch === '(') paren += 1;
    else if (ch === ')') paren -= 1;
    else if (ch === '[') bracket += 1;
    else if (ch === ']') bracket -= 1;
    else if (ch === ',' && brace === 0 && paren === 0 && bracket === 0) {
      const m = current.trim().match(/^([A-Za-z_][A-Za-z0-9_]*)\s*(?::|$)/);
      if (m) keys.push(m[1]);
      current = '';
      continue;
    }
    if (brace === 0 && paren === 0 && bracket === 0) current += ch;
  }
  const tail = current.trim().match(/^([A-Za-z_][A-Za-z0-9_]*)\s*(?::|$)/);
  if (tail) keys.push(tail[1]);
  return keys.sort();
}

test('Electron preload IPC channels match src/quota handlers and Tauri-only bridge delta stays locked (ADR-011)', () => {
  const preload = stripJsComments(fs.readFileSync(path.join(ROOT, 'src/quota/preload.js'), 'utf8'));
  const invoked = [...new Set([...preload.matchAll(/ipcRenderer\.invoke\(\s*'([^']+)'/g)].map(m => m[1]))].sort();
  assert.ok(invoked.length >= 80, `Expected >=80 literal preload IPC channels, found ${invoked.length}`);

  const registered = new Set();
  for (const file of walkFiles(path.join(ROOT, 'src/quota'), f => f.endsWith('.js'))) {
    const rel = path.relative(ROOT, file).replace(/\\/g, '/');
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    for (const m of text.matchAll(/\b(?:ipcMain\.handle|usageHandle|handle)\(\s*'([a-zA-Z0-9]+:[a-zA-Z0-9:]+)'/g)) {
      registered.add(m[1]);
    }
    for (const m of text.matchAll(/\bgithubHandle\(\s*'([^']+)'/g)) registered.add('github:' + m[1]);
    for (const m of text.matchAll(/\bupdateHandle\(\s*'([^']+)'/g)) registered.add('update:' + m[1]);
    for (const m of text.matchAll(/\[\s*'(usage:(?:agentSetup|agentSetupAction|transcriptPart|transcriptFind))'/g)) {
      registered.add(m[1]);
    }
    if (rel === 'src/quota/project-service.js') {
      for (const m of text.matchAll(/\bhandle\(\s*'([a-zA-Z0-9]+)'/g)) registered.add('project:' + m[1]);
    }
    if (rel === 'src/quota/config-health-service.js') {
      for (const key of extractObjectKeys(text, 'const methods =')) registered.add('usage:config:' + key);
    }
  }

  const missingHandlers = invoked.filter(ch => !registered.has(ch));
  assert.deepEqual(missingHandlers, [], 'src/quota/preload.js invokes IPC channel(s) with no handler in src/quota/');

  const mainJs = stripJsComments(fs.readFileSync(path.join(ROOT, 'src/quota/main.js'), 'utf8'));
  assert.equal(/\busageHandle\(\s*'usage:(?:get|refresh)'/.test(mainJs), false, 'Dead usage:get/usage:refresh handlers must stay removed');

  const bridges = stripJsComments(fs.readFileSync(path.join(ROOT, 'ui/src/data/bridges.ts'), 'utf8'));
  const specs = [
    ['windowBridge', "exposeInMainWorld('windowBridge',Object.freeze(", 'const windowBridge: WindowBridge ='],
    ['usageTransport', "exposeInMainWorld('usageTransport', Object.freeze(", 'const transport ='],
    ['shellBridge', "exposeInMainWorld('shellBridge', Object.freeze(", 'const shellBridge: ShellBridge ='],
    ['githubBridge', "exposeInMainWorld('githubBridge', Object.freeze(", 'const githubBridge: NonNullable<Window["githubBridge"]> ='],
    ['updateBridge', "exposeInMainWorld('updateBridge', Object.freeze(", 'const updateBridge: NonNullable<Window["updateBridge"]> ='],
    ['quotaBridge', "exposeInMainWorld('quotaBridge', Object.freeze(", 'const quotaBridge: QuotaBridge ='],
    ['projectBridge', "exposeInMainWorld('projectBridge', Object.freeze(", 'const projectBridge: ProjectBridge ='],
  ];
  const electronOnly = [];
  const tauriOnly = [];
  for (const [name, eAnchor, tAnchor] of specs) {
    const eKeys = new Set(extractObjectKeys(preload, eAnchor));
    const tKeys = new Set(extractObjectKeys(bridges, tAnchor));
    for (const k of eKeys) if (!tKeys.has(k)) electronOnly.push(`${name}.${k}`);
    for (const k of tKeys) if (!eKeys.has(k)) tauriOnly.push(`${name}.${k}`);
  }
  assert.deepEqual(electronOnly, [], 'Electron preload exposes method(s) missing from Tauri bridges.ts');
  assert.deepEqual(
    tauriOnly.sort(),
    [
      'githubBridge.connectGh',
      'githubBridge.connectToken',
      'githubBridge.createRepo',
      'githubBridge.inspectRemoteRepo',
      'githubBridge.remoteFile',
      'githubBridge.repoOverview',
      'githubBridge.searchRepos',
      'projectBridge.cloneGithub',
      'projectBridge.governanceCancel',
      'projectBridge.governanceClearContract',
      'projectBridge.governanceInitReview',
      'projectBridge.governanceRun',
      'projectBridge.governanceSaveBudget',
      'projectBridge.governanceSaveContract',
      'projectBridge.governanceSavePolicy',
      'projectBridge.governanceState',
      'projectBridge.governanceSyncHooks',
      'projectBridge.openWith',
      'projectBridge.openWithApps',
      'projectBridge.readFile',
      'projectBridge.readImage',
      'projectBridge.storageClean',
      'projectBridge.storageInspect',
      'usageTransport.openWith',
      'usageTransport.requestLogs',
      'windowBridge.toggleMini',
    ],
    'Tauri-only bridge delta changed unexpectedly; update graceful fallbacks and ADR-011 intentionally'
  );
});

test('Helm user-facing brand stays unified while backward-compatibility storage/AppId keys stay frozen (ADR-010)', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  const tauriConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8'));
  assert.equal(tauriConf.productName, 'Helm', 'src-tauri/tauri.conf.json productName must stay Helm');
  assert.equal(tauriConf.identifier, 'dev.quotadock.reader', 'Tauri identifier must stay frozen to preserve user data dir');
  assert.equal(pkg.build && pkg.build.appId, 'local.agentusage.quota', 'Electron appId must stay frozen for NSIS upgrades');

  for (const rel of ['src/quota/desktop-shell.js', 'src/quota/window-shell.js']) {
    const text = stripJsComments(fs.readFileSync(path.join(ROOT, rel), 'utf8'));
    assert.equal(text.includes('QuotaDock'), false, `${rel} must use Helm for user-facing desktop shell copy`);
  }
});

test('React UI uses a single shared document.body MutationObserver per observed attribute (ADR-011)', () => {
  const uiSrc = path.join(ROOT, 'ui/src');
  const classObservers = [];
  const motionObservers = [];
  for (const file of walkFiles(uiSrc, f => /\.(tsx?|mts)$/.test(f))) {
    const rel = path.relative(uiSrc, file).replace(/\\/g, '/');
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    if (!/observe\(\s*document\.body/.test(text)) continue;
    if (/attributeFilter\s*:\s*\[\s*["']class["']\s*\]/.test(text)) classObservers.push(rel);
    if (/attributeFilter\s*:\s*\[\s*["']data-motion["']\s*\]/.test(text)) motionObservers.push(rel);
  }
  assert.deepEqual(
    classObservers,
    ['kit/body-class.ts'],
    'Only ui/src/kit/body-class.ts may observe document.body[class]; subscribe via subscribeBodyClass'
  );
  assert.deepEqual(
    motionObservers,
    ['kit/motion-mode.ts'],
    'Only ui/src/kit/motion-mode.ts may observe document.body[data-motion]; subscribe via useMotionMode/useKitMotion'
  );
});

test('speed metric PERF_FIELDS and 1000ms decode/e2e thresholds stay single-sourced across JS, Rust, and UI', () => {
  const canonical = [
    'durationMs',
    'durationRecords',
    'firstTokenMs',
    'firstTokenRecords',
    'decodeMs',
    'decodeRecords',
    'e2eMs',
    'e2eRecords',
    'decodeOutputTokens',
    'e2eOutputTokens',
  ];
  const { PERF_FIELDS } = require(path.join(ROOT, 'src/m1/aggregate.js'));
  assert.deepEqual(PERF_FIELDS, canonical, 'src/m1/aggregate.js PERF_FIELDS must match canonical 10-key schema');

  const extractList = (rel, pattern) => {
    const text = fs.readFileSync(path.join(ROOT, rel), 'utf8');
    const match = text.match(pattern);
    assert.ok(match, `Failed to locate perf field list in ${rel}`);
    return [...match[1].matchAll(/["']([A-Za-z0-9]+)["']/g)].map(m => m[1]);
  };
  assert.deepEqual(extractList('src/m1/cost-table.js', /const PERF_KEYS\s*=\s*\[([^\]]+)\]/), canonical);
  assert.deepEqual(extractList('src/m1/session-list.js', /const PERF_FIELDS\s*=\s*\[([^\]]+)\]/), canonical);
  assert.deepEqual(extractList('design/desktop-reference/display-values.js', /const PERF_FIELDS\s*=\s*Object\.freeze\(\[([^\]]+)\]\)/), canonical);
  assert.deepEqual(extractList('crates/usage-engine/src/aggregate.rs', /pub const PERF_FIELDS:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/), canonical);
  assert.deepEqual(extractList('ui/src/data/types.ts', /export type PerfField\s*=\s*([^;]+);/), canonical);

  const jsAgg = stripJsComments(fs.readFileSync(path.join(ROOT, 'src/m1/aggregate.js'), 'utf8'));
  const rsAgg = fs.readFileSync(path.join(ROOT, 'crates/usage-engine/src/aggregate.rs'), 'utf8');
  const rsStore = fs.readFileSync(path.join(ROOT, 'crates/usage-engine/src/store.rs'), 'utf8');
  assert.match(jsAgg, /dur - ft < 1000\b/, 'src/m1/aggregate.js decode threshold must stay >= 1000ms');
  assert.match(rsAgg, /dur - ft < 1000\.0\b/, 'crates/usage-engine/src/aggregate.rs decode threshold must stay >= 1000ms');
  assert.match(rsStore, /d - f >= 1000\.0\b/, 'crates/usage-engine/src/store.rs request_logs decode_tps threshold must stay >= 1000ms');

  // Speed tooltip semantics must stay single-sourced in perf-logic.ts and key off
  // firstTokenRecords vs durationRecords (never !decodeSpeed, which misfires on <1s spans
  // or mixed-source aggregates).
  const perfLogic = stripJsComments(fs.readFileSync(path.join(ROOT, 'ui/src/pages/perf-logic.ts'), 'utf8'));
  assert.match(perfLogic, /firstTokenRecords/, 'perf-logic.ts must check firstTokenRecords before claiming TTFT presence/absence');
  assert.match(perfLogic, /durationRecords/, 'perf-logic.ts must compare firstTokenRecords against durationRecords for mixed-source aggregates');
  assert.equal(/!perf\.decodeSpeed/.test(perfLogic), false, 'perf-logic.ts must not equate missing decodeSpeed with missing firstTokenMs');

  const requestLogs = stripJsComments(fs.readFileSync(path.join(ROOT, 'ui/src/pages/stats/request-logs.tsx'), 'utf8'));
  assert.equal(requestLogs.includes('Decode 流式速度'), false, 'request-logs.tsx must not retain legacy "Decode 流式速度" headline');

  const straySpeedCopy = [];
  const barePerfSpeed = [];
  for (const file of walkFiles(path.join(ROOT, 'ui/src/pages'), f => /\.(tsx?|mts)$/.test(f))) {
    const rel = path.relative(ROOT, file).replace(/\\/g, '/');
    if (rel === 'ui/src/pages/perf-card.tsx' || rel === 'ui/src/pages/perf-logic.ts') continue;
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    if (/含首字等待|未记录首字/.test(text)) {
      straySpeedCopy.push(rel);
    }
    if (/\b(?:perf\??\.speed|e2eSpeed|decodeSpeed)\b/.test(text) && !/\b(?:speedMeta|speedTooltip)\b/.test(text)) {
      barePerfSpeed.push(rel);
    }
  }
  assert.deepEqual(
    straySpeedCopy,
    [],
    'Per-metric TTFT/speed copy must live only in ui/src/pages/perf-logic.ts helpers'
  );
  assert.deepEqual(
    barePerfSpeed,
    [],
    'Pages rendering perf.speed/e2eSpeed/decodeSpeed must pair it with speedMeta/speedTooltip from perf-card.tsx'
  );

  // CI runs on Node 22.15 (before default TS type-stripping in Node 22.18+):
  // JS test files must transpile TS via typescript.transpileModule rather than calling import() on .ts URLs.
  const directTsImports = [];
  for (const file of walkFiles(path.join(ROOT, 'tests/m1'), f => f.endsWith('.test.js'))) {
    const rel = path.relative(ROOT, file).replace(/\\/g, '/');
    const text = stripJsComments(fs.readFileSync(file, 'utf8'));
    if (/\bimport\s*\([^)]*\.tsx?['"`]/.test(text) || (/pathToFileURL\([^)]*\.tsx?['"`]/.test(text) && /\bawait\s+import\s*\(/.test(text))) {
      directTsImports.push(rel);
    }
  }
  assert.deepEqual(
    directTsImports,
    [],
    'tests/m1/*.test.js must load .ts modules via ts.transpileModule + vm.runInNewContext for Node 22.15 CI compatibility'
  );
});
