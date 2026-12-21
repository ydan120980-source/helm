'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const { agents } = require('../../src/m1/agent-catalog');
const { TRACES, HOMES } = require('../../src/m1/agent-traces');
const { roots, allowedFile } = require('../../src/m1/policy');
const { scanSources, parseDatabase } = require('../../src/m1/sources');
const extra = require('../../src/m1/batch1-extra-sources');
const { Store } = require('../../src/m1/store');
const { selectSnapshot } = require('../../src/m1/local-snapshot');
const { transcript, facts, READERS } = require('../../src/m1/transcript');
const { scanInventory } = require('../../src/m1/agent-inventory');
const { ConfigManager } = require('../../src/quota/config-manager');
const { routes, capabilities, experimental } = require('../../src/quota/provider-catalog');
const { fromProvider } = require('../../src/quota/provider-resources');
const { normalizeCredential } = require('../../src/quota/provider-credentials');
const { sites } = require('../../src/quota/provider-website-login');
const { remove } = require('./temp');

const TIME = '2026-11-25T10:00:00.000Z';
const TIME_AFTER = '2026-11-25T10:00:03.250Z';
const PRIVATE = 'SYNTHETIC_QODER_SECRET_BODY';

function writeJsonl(file, rows) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, rows.map(row => JSON.stringify(row)).join('\n') + '\n');
}

function makeTemp(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'qoder-test-'));
  t.after(() => remove(dir));
  return dir;
}

test('Qoder is registered as a first-class built-in Agent with official logo asset and tokens', () => {
  assert.ok(agents.qoder);
  assert.equal(agents.qoder.name, 'Qoder');
  assert.equal(agents.qoder.icon, 'agents/qoder');
  assert.equal(agents.qoder.usageOnly, undefined);
  assert.ok(!TRACES.some(entry => entry.id === 'qoder'), 'qoder promoted out of unsupported TRACES');
  assert.ok(Array.isArray(HOMES.qoder) && HOMES.qoder.includes('~/.qoder'));
  assert.ok(READERS.has('qoder'));

  const svg = fs.readFileSync(path.resolve(__dirname, '../../design/desktop-reference/assets/agents/qoder.svg'), 'utf8');
  assert.match(svg, /^<svg\b/);
  assert.match(svg, /viewBox="0 0 206 206"/);

  const tokens = fs.readFileSync(path.resolve(__dirname, '../../design/desktop-reference/tokens.css'), 'utf8');
  assert.match(tokens, /--agent-qoder:\s*#00a497;/);
  assert.match(tokens, /--agent-qoder:\s*#4dcfc1;/);
  assert.match(tokens, /--series-qoder:\s*var\(--agent-qoder\);/);
});

test('Qoder policy whitelist accepts global/CN JSONL and local.db while rejecting auth, checkpoints and subagent journals', () => {
  const selected = roots('C:\\fixture-home', { QODER_CONFIG_DIR: 'C:\\custom-qoder', QODERCN_CONFIG_DIR: 'C:\\custom-qoder-cn', APPDATA: 'C:\\fixture-appdata' });
  assert.ok(selected.qoder.some(r => r.endsWith(path.join('.qoder', 'projects'))));
  assert.ok(selected.qoder.some(r => r.endsWith(path.join('.qoder-cn', 'projects'))));
  assert.ok(selected.qoder.some(r => r.endsWith(path.join('custom-qoder', 'projects'))));
  assert.ok(selected.qoder.some(r => r.endsWith(path.join('custom-qoder-cn', 'projects'))));
  assert.ok(selected.qoder.some(r => r.endsWith(path.join('Qoder', 'SharedClientCache', 'cache', 'db', 'local.db'))));

  assert.equal(allowedFile('qoder', path.join('proj', 'sess-1.jsonl')), true);
  assert.equal(allowedFile('qoder', path.join('proj', 'sess-1', 'subagents', 'agent-a1.jsonl')), true);
  assert.equal(allowedFile('qoder', path.join('db', 'local.db')), true);
  assert.equal(allowedFile('qoder', path.join('proj', 'sess-1.checkpoints.jsonl')), false);
  assert.equal(allowedFile('qoder', path.join('proj', 'sess-1', 'subagents', 'journal.jsonl')), false);
  for (const blocked of ['auth.json', 'credentials.json', 'settings.json', 'config.json', 'tokens.json']) {
    assert.equal(allowedFile('qoder', blocked), false, blocked);
  }
});

test('Qoder usage collector parses Anthropic/OpenAI/Gemini JSONL, deduplicates streaming chunks, and never fabricates scrubbed usage', async t => {
  const dir = makeTemp(t);
  const home = path.join(dir, 'home');
  const selected = roots(home);
  const globalFile = path.join(selected.qoder[0], 'demo-proj', 'qoder-s1.jsonl');
  writeJsonl(globalFile, [
    { type: 'workspace-directories', sessionId: 'qoder-s1', directories: ['C:\\synthetic\\repo'] },
    { type: 'runtime-config', sessionId: 'qoder-s1', model: 'qoder/claude-sonnet-4-20250514', provider: 'anthropic', timestamp: TIME },
    { type: 'ai-title', sessionId: 'qoder-s1', aiTitle: 'Synthetic Qoder Refactor' },
    { type: 'user', uuid: 'u1', sessionId: 'qoder-s1', timestamp: TIME, businessModelKey: 'auto', message: { role: 'user', content: PRIVATE } },
    // Streaming chunk 1 then final chunk with same message.id
    { type: 'assistant', uuid: 'a1a', sessionId: 'qoder-s1', timestamp: TIME_AFTER, message: { id: 'msg-1', model: 'auto', content: [{ type: 'text', text: PRIVATE }], usage: { input_tokens: 100, output_tokens: 10, cache_read_input_tokens: 40, cache_creation_input_tokens: 20 } } },
    { type: 'assistant', uuid: 'a1b', sessionId: 'qoder-s1', timestamp: TIME_AFTER, message: { id: 'msg-1', model: 'auto', content: [{ type: 'text', text: PRIVATE }], usage: { input_tokens: 100, output_tokens: 30, cache_read_input_tokens: 40, cache_creation_input_tokens: 20 } } },
    // Scrubbed managed-model assistant row (only credits/context ratio, no tokens): MUST NOT fabricate or zero-fill
    { type: 'assistant', uuid: 'a2', sessionId: 'qoder-s1', timestamp: TIME_AFTER, credits: 1.5, context_usage_ratio: 0.42, message: { id: 'msg-scrubbed', model: 'qoder-auto', content: [{ type: 'text', text: 'x'.repeat(400) }] } },
  ]);

  // China edition JSONL with model.response.completed
  const cnFile = path.join(selected.qoder[1], 'cn-proj', 'qoder-cn-1.jsonl');
  writeJsonl(cnFile, [
    { type: 'model.response.completed', session_id: 'qoder-cn-1', request_id: 'req-cn-1', timestamp: TIME, data: { model: 'qoder-cn/qwen3-coder-plus', provider: 'alibaba', prompt_tokens: 120, completion_tokens: 40, cached_tokens: 20 } },
  ]);

  // IDE SQLite local.db directly inside cache/db/local.db (bypassing SKIPPED_DIRECTORIES 'cache')
  const dbPath = selected.qoder[2];
  fs.mkdirSync(path.dirname(dbPath), { recursive: true });
  const db = new DatabaseSync(dbPath);
  db.exec('CREATE TABLE chat_message (id TEXT, session_id TEXT, role TEXT, token_info TEXT, model_info TEXT, gmt_create INTEGER)');
  db.prepare('INSERT INTO chat_message VALUES (?, ?, ?, ?, ?, ?)').run(
    'ide-msg-1', 'qoder-ide-1', 'assistant',
    JSON.stringify({ prompt_tokens: 200, cached_tokens: 50, completion_tokens: 60 }),
    JSON.stringify({ model_key: 'qoder/gpt-4.1' }),
    Date.parse(TIME)
  );
  // Zeroed/scrubbed IDE row must be skipped with USAGE_UNREPORTED
  db.prepare('INSERT INTO chat_message VALUES (?, ?, ?, ?, ?, ?)').run(
    'ide-msg-zero', 'qoder-ide-1', 'assistant',
    JSON.stringify({ prompt_tokens: 0, completion_tokens: 0 }),
    JSON.stringify({ model_key: 'qoder/auto' }),
    Date.parse(TIME)
  );
  db.close();

  const scan = await scanSources(selected, 'salt', { reads: 0 });
  assert.equal(scan.qoder.detected, true);
  assert.equal(scan.qoder.records.length, 3);
  assert.ok(scan.qoder.errors.includes('USAGE_UNREPORTED'));

  const cliRec = scan.qoder.records.find(r => r.model === 'claude-sonnet-4-20250514');
  assert.ok(cliRec);
  assert.equal(cliRec.inputUncached, 100);
  assert.equal(cliRec.output, 30);
  assert.equal(cliRec.cacheRead, 40);
  assert.equal(cliRec.cacheWrite, 20);
  assert.equal(cliRec.totalTokens, 190);
  assert.equal(cliRec.durationMs, 3250);

  const cnRec = scan.qoder.records.find(r => r.model === 'qwen3-coder-plus');
  assert.ok(cnRec);
  assert.equal(cnRec.inputUncached, 100);
  assert.equal(cnRec.output, 40);
  assert.equal(cnRec.cacheRead, 20);
  assert.equal(cnRec.totalTokens, 160);

  const ideRec = scan.qoder.records.find(r => r.entry === 'desktop');
  assert.ok(ideRec);
  assert.equal(ideRec.model, 'gpt-4.1');
  assert.equal(ideRec.inputUncached, 150);
  assert.equal(ideRec.cacheRead, 50);
  assert.equal(ideRec.output, 60);
  assert.equal(ideRec.totalTokens, 260);

  // Privacy & persistence round-trip
  const store = new Store(path.join(dir, 'app'), selected);
  store.ingestCollection(scan, { status: 'passed' }, {});
  const snap = selectSnapshot(store.snapshot());
  assert.equal(snap.daily.reduce((s, r) => s + r.totalTokens, 0), 190 + 160 + 260);
  assert.ok(!JSON.stringify(store.state).includes(PRIVATE));
  assert.ok(!JSON.stringify(snap).includes(home));

  // Direct parseDatabase sanity
  const dbRows = await parseDatabase('qoder', dbPath, 'salt', { reads: 0 });
  assert.equal(dbRows.length, 1);
  assert.ok(dbRows.warnings.includes('USAGE_UNREPORTED'));

  // Direct extra.qoder Gemini-shape check
  const gem = extra.qoder([{
    type: 'assistant', sessionId: 'g1', timestamp: TIME,
    message: { id: 'gm1', model: 'gemini-2.5-pro', usage: { promptTokenCount: 100, candidatesTokenCount: 20, cachedContentTokenCount: 30, thoughtsTokenCount: 5, totalTokenCount: 125 } }
  }], 'salt');
  assert.equal(gem.length, 1);
  assert.equal(gem[0].output, 25);
  assert.equal(gem[0].totalTokens, 125);
});

test('Qoder session reader preserves turns, tool calls, subagents, quiet bookkeeping, and unknown rows', async t => {
  const dir = makeTemp(t);
  const home = path.join(dir, 'home');
  const selected = roots(home);
  const projectDir = path.join(selected.qoder[0], 'reader-proj');
  const mainFile = path.join(projectDir, 'qoder-sess-42.jsonl');
  const subFile = path.join(projectDir, 'qoder-sess-42', 'subagents', 'agent-sub1.jsonl');
  const journalFile = path.join(projectDir, 'qoder-sess-42', 'subagents', 'journal.jsonl');

  writeJsonl(mainFile, [
    { type: 'workspace-directories', sessionId: 'qoder-sess-42', directories: ['C:\\synthetic\\reader'] },
    { type: 'runtime-config', sessionId: 'qoder-sess-42', model: 'claude-sonnet-4-20250514', timestamp: '2026-11-25T10:00:00.000Z' },
    { type: 'user', uuid: 'u1', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:01.000Z', message: { role: 'user', content: 'Inspect src/app.js' } },
    { type: 'assistant', uuid: 'a1', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:02.000Z', message: { id: 'm1', content: [
      { type: 'thinking', thinking: 'Checking file first' },
      { type: 'tool_use', id: 'call-1', name: 'Read', input: { file_path: 'src/app.js' } }
    ], usage: { input_tokens: 50, output_tokens: 20 } } },
    { type: 'user', uuid: 'u2', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:03.000Z', message: { role: 'user', content: [
      { type: 'tool_result', tool_use_id: 'call-1', content: 'console.log(1);', is_error: false }
    ] } },
    { type: 'qoder-custom-event', timestamp: '2026-11-25T10:00:05.000Z', detail: 'preserved-unknown' },
    { type: 'assistant', uuid: 'a2', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:06.000Z', message: { id: 'm2', content: [{ type: 'text', text: 'Done reading.' }] } },
  ]);
  writeJsonl(subFile, [
    { type: 'assistant', uuid: 'sa1', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:04.000Z', message: { id: 'sm1', content: [{ type: 'text', text: 'Subagent finding' }] } },
  ]);
  writeJsonl(journalFile, [
    { type: 'assistant', uuid: 'j1', sessionId: 'qoder-sess-42', timestamp: '2026-11-25T10:00:04.500Z', message: { id: 'jm1', content: [{ type: 'text', text: 'MUST_NOT_APPEAR' }] } },
  ]);

  const view = await transcript('qoder', 'qoder-sess-42', selected.qoder);
  assert.equal(view.schemaVersion, 'TranscriptV2');
  assert.equal(view.agent, 'qoder');
  assert.equal(view.turns, 1);
  assert.equal(view.tools, 1);
  assert.ok(view.items.some(item => item.kind === 'user' && item.text.includes('Inspect src/app.js')));
  assert.ok(view.items.some(item => item.kind === 'thinking'));
  assert.ok(view.items.some(item => item.kind === 'tool' && item.tool.name === 'Read' && item.tool.output.includes('console.log(1)')));
  assert.ok(view.items.some(item => item.kind === 'assistant' && item.side === 'sub1' && item.text.includes('Subagent finding')));
  assert.ok(view.items.some(item => item.kind === 'context' && /未识别的记录.*qoder-custom-event/.test(item.label || '')));
  assert.ok(!view.items.some(item => (item.text || '').includes('MUST_NOT_APPEAR')), 'subagents/journal.jsonl excluded');
  assert.ok(!view.items.some(item => (item.label || '').includes('workspace-directories')), 'bookkeeping rows stay quiet');

  const f = await facts('qoder', 'qoder-sess-42', selected.qoder);
  assert.equal(f.turns, 1);
  assert.equal(f.tools, 1);
  assert.equal(f.subagents, 1);
});

test('Qoder quota routes (qoder-web & qoder-cn-web) meter separate credit pools, enforce experimental gate, and preserve unknown', () => {
  assert.ok(routes['qoder-web'] && routes['qoder-cn-web']);
  assert.equal(experimental(routes['qoder-web']), true);
  assert.equal(experimental(routes['qoder-cn-web']), true);
  assert.ok(sites['qoder-web'] && sites['qoder-cn-web']);

  const cap = capabilities().find(entry => entry.provider === 'qoder');
  assert.ok(cap);
  assert.deepEqual(cap.adapters.map(a => a.id).sort(), ['qoder-cn-web', 'qoder-web']);
  assert.equal(normalizeCredential('qoder-web', 'qoder_sid=abc123def456; other=ok'), 'qoder_sid=abc123def456; other=ok');

  const parsed = fromProvider('qoder-web', {
    code: 0,
    data: {
      plan: 'Pro',
      next_reset_at: '2026-12-01T00:00:00Z',
      quota_summary: { limit_value: 2000, used_value: 300, remaining_value: 1700, usage_percentage: 15 },
      shared_quota: { limit_value: 500, remaining_value: 500 },
    },
  }, TIME);
  assert.equal(parsed.provider, 'qoder');
  assert.equal(parsed.entitlement.plan, 'Pro');
  assert.equal(parsed.pools.length, 2);
  assert.equal(parsed.pools[0].id, 'personal');
  assert.equal(parsed.pools[0].balances[0].unit, 'credits');
  assert.equal(parsed.pools[0].balances[0].remaining, '1700');
  assert.equal(parsed.pools[0].windows[0].remainingPercent, 85);
  assert.equal(parsed.pools[1].id, 'shared');
  assert.equal(parsed.pools[1].balances[0].used, null, 'unknown used stays null, never 0');

  // Personal plan (userQuota) + add-on resource pack (addOnQuota) keeps addon as balance-only pool with independent expiry
  const withAddon = fromProvider('qoder-web', {
    code: 0,
    data: {
      plan: 'Pro',
      next_reset_at: '2026-12-18T00:00:00Z',
      userQuota: { total: 2000, used: 2000, remaining: 0, percentage: 100 },
      addOnQuota: { total: 1300, used: 794, remaining: 506, percentage: 62 },
    },
  }, TIME);
  assert.equal(withAddon.pools.length, 2);
  assert.equal(withAddon.pools[0].id, 'personal');
  assert.equal(withAddon.pools[0].windows[0].remainingPercent, 0);
  assert.equal(withAddon.pools[0].balances[0].remaining, '0');
  assert.equal(withAddon.pools[1].id, 'addon');
  assert.equal(withAddon.pools[1].label, '资源包');
  assert.equal(withAddon.pools[1].windows.length, 0, 'balance-backed addon stays out of window meters so card shows it in extra slot');
  assert.equal(withAddon.pools[1].balances[0].kind, 'purchased');
  assert.equal(withAddon.pools[1].balances[0].total, '1300');
  assert.equal(withAddon.pools[1].balances[0].used, '794');
  assert.equal(withAddon.pools[1].balances[0].remaining, '506');
  assert.equal(withAddon.pools[1].balances[0].expiresAt, null, 'addon must not inherit plan next_reset_at');

  // Three pools: personal + orgResourcePackage + resource_packages array
  const threePools = fromProvider('qoder-cn-web', {
    code: 0,
    data: {
      plan_name: 'Teams',
      next_reset_at: '2026-12-18T00:00:00Z',
      personal_quota: { limit_value: 2000, used_value: 680, usage_percentage: 34 },
      orgResourcePackage: { total: 5000, used: 900, percentage: 18 },
      resource_packages: [
        { name: '历史补充包', total: 100, remaining: 0, status: 'expired', expires_at: '2026-11-01T00:00:00Z' },
        { name: '1300 积分包', total: 1300, used: 794, status: 'active', expires_at: '2027-01-15T00:00:00Z' },
      ],
    },
  }, TIME);
  assert.deepEqual(threePools.pools.map(p => p.id), ['personal', 'shared', 'addon']);
  assert.equal(threePools.pools[2].balances.length, 2);
  assert.equal(threePools.pools[2].balances[0].availability, 'unavailable');
  assert.equal(threePools.pools[2].balances[1].remaining, '506');
  assert.equal(threePools.pools[2].balances[1].expiresAt, '2027-01-15T00:00:00.000Z');

  // Percentage-only addon falls back to a window; oversized package array fails strictly
  const pctOnlyAddon = fromProvider('qoder-web', {
    code: 0,
    data: { add_on_quota: { usage_percentage: 62 } },
  }, TIME);
  assert.equal(pctOnlyAddon.pools[0].id, 'addon');
  assert.equal(pctOnlyAddon.pools[0].windows[0].remainingPercent, 38);
  assert.throws(() => fromProvider('qoder-web', {
    code: 0,
    data: { resource_packages: Array.from({ length: 65 }, () => ({ total: 10, remaining: 5 })) },
  }, TIME), /PROVIDER_RESPONSE_INVALID/);

  // Nested live Qoder CN/Global response shape: plan_quota.quota_summary + resource_package_quota.quota_detail
  // + dedicated_resource_package_quota.quota_detail + shared_quota (limit_value: -1 unlimited) + empty zero placeholders
  const liveNested = fromProvider('qoder-cn-web', {
    plan_quota: {
      quota_summary: { used_value: 120, limit_value: 2000, remaining_value: 1880, usage_percentage: 6, unit: 'credits' },
      quota_detail: [],
    },
    resource_package_quota: {
      quota_summary: { used_value: 0, limit_value: 500, remaining_value: 500, usage_percentage: 0, unit: 'credits' },
      quota_detail: [
        { id: 'rp-1', source: 'RESOURCE_PACKAGE_SOURCE_BONUS', status: 'ACTIVE', limit_value: 500, used_value: 0, remaining_value: 500, expires_at: '2027-01-15T00:00:00Z' },
        { id: 'rp-2', source: 'RESOURCE_PACKAGE_SOURCE_PURCHASED', status: 'SUSPENDED', limit_value: 200, used_value: 50, remaining_value: 150 },
      ],
    },
    dedicated_resource_package_quota: {
      quota_summary: { used_value: 50, limit_value: 300, remaining_value: 250, usage_percentage: 17 },
      quota_detail: [
        { id: 'drp-1', name: '专属积分包', status: 'ACTIVE', limit_value: 300, used_value: 50, remaining_value: 250, expires_at: '2027-02-01T00:00:00Z' },
      ],
    },
    shared_quota: {
      quota_summary: { used_value: 42, limit_value: -1, remaining_value: 0, usage_percentage: 0 },
      quota_detail: [],
    },
  }, TIME);
  assert.deepEqual(liveNested.pools.map(p => p.id), ['personal', 'shared', 'addon']);
  assert.equal(liveNested.pools[0].balances[0].total, '2000');
  assert.equal(liveNested.pools[0].balances[0].remaining, '1880');
  assert.equal(liveNested.pools[0].windows[0].remainingPercent, 94);
  assert.equal(liveNested.pools[1].balances[0].availability, 'unlimited');
  assert.equal(liveNested.pools[1].balances[0].total, null);
  assert.equal(liveNested.pools[1].balances[0].used, '42');
  assert.equal(liveNested.pools[2].balances.length, 3);
  assert.equal(liveNested.pools[2].balances[0].label, '赠送资源包');
  assert.equal(liveNested.pools[2].balances[1].label, '购买资源包');
  assert.equal(liveNested.pools[2].balances[1].availability, 'unavailable');
  assert.equal(liveNested.pools[2].balances[2].label, '专属积分包');

  // Empty zero-placeholder secondary pools are omitted when plan_quota is present
  const liveMinimal = fromProvider('qoder-cn-web', {
    plan_quota: { quota_summary: { used_value: 10, limit_value: 1000, remaining_value: 990, usage_percentage: 1 }, quota_detail: [] },
    resource_package_quota: { quota_summary: { used_value: 0, limit_value: 0, remaining_value: 0, usage_percentage: 0 }, quota_detail: [] },
    dedicated_resource_package_quota: { quota_summary: { used_value: 0, limit_value: 0, remaining_value: 0, usage_percentage: 0 }, quota_detail: [] },
    shared_quota: { quota_summary: { used_value: 0, limit_value: -1, remaining_value: 0, usage_percentage: 0 }, quota_detail: [] },
  }, TIME);
  assert.deepEqual(liveMinimal.pools.map(p => p.id), ['personal']);

  // Expired membership (0-credit personal pool + usage_percentage: 0) must NOT emit a fake 100% cycle window
  const expiredWithPacks = fromProvider('qoder-cn-web', {
    plan_quota: { quota_summary: { used_value: 0, limit_value: 0, remaining_value: 0, usage_percentage: 0 }, quota_detail: [] },
    resource_package_quota: {
      quota_detail: [
        { id: 'daily', name: '每日资源包', status: 'ACTIVE', limit_value: 100, used_value: 65, remaining_value: 35 },
        { id: 'pack-a', name: '赠送资源包', status: 'ACTIVE', limit_value: 500, used_value: 100, remaining_value: 400 },
        { id: 'pack-b', name: '购买资源包', status: 'ACTIVE', limit_value: 1000, used_value: 0, remaining_value: 1000 },
        { id: 'pack-old', name: '已到期资源包', status: 'EXPIRED', limit_value: 200, used_value: 0, remaining_value: 200 },
      ],
    },
  }, TIME);
  assert.deepEqual(expiredWithPacks.pools.map(p => p.id), ['personal', 'addon']);
  assert.equal(expiredWithPacks.pools[0].windows.length, 0, 'expired 0-credit membership must not fabricate a 100% window');
  assert.equal(expiredWithPacks.pools[0].balances[0].availability, 'unavailable');
  assert.equal(expiredWithPacks.pools[1].balances.length, 4);

  assert.throws(() => fromProvider('qoder-web', { code: 500, data: {} }, TIME), /PROVIDER_RESPONSE_INVALID/);
  assert.throws(() => fromProvider('qoder-web', { code: 0, data: {} }, TIME), /PROVIDER_QUOTA_UNAVAILABLE/);
});

test('Qoder config inventory discovers MCP, Hooks, Skills, Instructions, and supports reversible Skill toggle', t => {
  const dir = makeTemp(t);
  const home = path.join(dir, 'home');
  const proj = path.join(dir, 'project');
  fs.mkdirSync(path.join(home, '.qoder', 'skills', 'code-review'), { recursive: true });
  fs.writeFileSync(path.join(home, '.qoder', 'settings.json'), JSON.stringify({
    mcpServers: { docs: { command: 'node', args: ['server.js'] } },
    hooks: { PreToolUse: [{ matcher: 'Bash', hooks: [{ type: 'command', command: 'node' }] }] },
    enabledPlugins: { 'qoder-lint@official': true },
  }));
  fs.writeFileSync(path.join(home, '.qoder', 'skills', 'code-review', 'SKILL.md'), '---\nname: code-review\ndescription: Review diffs\n---\nBody\n');
  fs.writeFileSync(path.join(home, '.qoder', 'AGENTS.md'), '# Qoder global rules\n');
  fs.mkdirSync(path.join(proj, '.qoder'), { recursive: true });
  fs.writeFileSync(path.join(proj, '.qoder', 'AGENTS.md'), '# Project rules\n');

  const inv = scanInventory({ home, projects: [proj], env: { path: '', names: [] } });
  const agentRow = inv.agents.find(a => a.id === 'qoder');
  assert.ok(agentRow && agentRow.found);
  const qItems = inv.items.filter(item => item.agent === 'qoder');
  assert.ok(qItems.some(item => item.kind === 'mcp' && item.name === 'docs'));
  assert.ok(qItems.some(item => item.kind === 'hook'));
  assert.ok(qItems.some(item => item.kind === 'plugin' && item.name === 'qoder-lint@official'));
  assert.ok(qItems.some(item => item.kind === 'skill' && item.name === 'code-review' && item.actions.includes('toggle')));
  assert.ok(qItems.some(item => item.kind === 'instruction' && item.scope === 'user'));
  assert.ok(qItems.some(item => item.kind === 'instruction' && item.scope === 'project'));

  // Reversible skill toggle via ConfigManager
  const vault = { isEncryptionAvailable: () => true, encryptString: s => Buffer.from(s, 'utf8'), decryptString: b => b.toString('utf8') };
  const manager = new ConfigManager(path.join(dir, 'backups'), vault);
  const listed = manager.list(home, 'qoder', 'home', 'skills');
  assert.equal(listed.rows.length, 1);
  assert.equal(listed.rows[0].enabled, true);
  const draft = manager.prepare(listed.id, { action: 'toggle', row: 0, enabled: false });
  manager.apply(draft.id);
  assert.equal(fs.existsSync(path.join(home, '.qoder', 'skills', 'code-review')), false);
  assert.equal(fs.existsSync(path.join(home, '.agent-usage', 'disabled-skills', 'qoder', 'code-review', 'SKILL.md')), true);
  manager.undo(home);
  assert.equal(fs.existsSync(path.join(home, '.qoder', 'skills', 'code-review', 'SKILL.md')), true);
});

test('Qoder CN zero-usage sessions remain listed and .qoder-cn inventory is discovered', async t => {
  const dir = makeTemp(t);
  const home = path.join(dir, 'home');
  const selected = roots(home);
  const cnFile = path.join(selected.qoder[1], 'cn-only-proj', 'qoder-cn-zero.jsonl');
  writeJsonl(cnFile, [
    { type: 'workspace-directories', sessionId: 'qoder-cn-zero', directories: ['C:\\synthetic\\cn-repo'] },
    { type: 'ai-title', sessionId: 'qoder-cn-zero', aiTitle: 'Qoder CN Scrubbed Session' },
    { type: 'user', uuid: 'u1', sessionId: 'qoder-cn-zero', timestamp: TIME, message: { role: 'user', content: 'Hello' } },
    { type: 'assistant', uuid: 'a1', sessionId: 'qoder-cn-zero', timestamp: TIME_AFTER, message: { id: 'm-zero', model: 'auto', content: [{ type: 'text', text: 'Done' }] } },
  ]);

  const scan = await scanSources(selected, 'salt', { reads: 0 });
  assert.equal(scan.qoder.detected, true);
  assert.equal(scan.qoder.records.length, 0);
  assert.ok(scan.qoder.errors.includes('USAGE_UNREPORTED'));
  assert.equal(scan.qoder.sessions.length, 1);
  assert.equal(scan.qoder.sessions[0].id, 'qoder-cn-zero');
  assert.equal(scan.qoder.sessions[0].title, 'Qoder CN Scrubbed Session');
  assert.equal(scan.qoder.sessions[0].at, TIME_AFTER);

  // .qoder-cn inventory discovery even when ~/.qoder does not exist
  fs.mkdirSync(path.join(home, '.qoder-cn', 'skills', 'cn-skill'), { recursive: true });
  fs.writeFileSync(path.join(home, '.qoder-cn', 'skills', 'cn-skill', 'SKILL.md'), '---\nname: cn-skill\ndescription: CN edition skill\n---\nBody\n');
  fs.writeFileSync(path.join(home, '.qoder-cn', 'AGENTS.md'), '# Qoder CN rules\n');
  const inv = scanInventory({ home, projects: [], env: { path: '', names: [] } });
  const agentRow = inv.agents.find(a => a.id === 'qoder');
  assert.ok(agentRow && agentRow.found);
  const qItems = inv.items.filter(item => item.agent === 'qoder');
  assert.ok(qItems.some(item => item.kind === 'skill' && item.name === 'cn-skill'));
  assert.ok(qItems.some(item => item.kind === 'instruction' && item.scope === 'user'));
});
