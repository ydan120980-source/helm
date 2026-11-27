'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const zlib = require('node:zlib');
const { DatabaseSync } = require('node:sqlite');
const { policy, normalize } = (() => ({
  policy: require('../../src/m1/policy'),
  normalize: require('../../src/m1/normalize'),
}))();
const { scanSources, refreshCache } = require('../../src/m1/sources');
const { Store } = require('../../src/m1/store');
const transcript = require('../../src/m1/transcript');
const { remove } = require('./temp');

function tmpDir(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'codex-zst-state-'));
  t.after(() => remove(dir));
  return dir;
}

function writeZstJsonl(file, rows) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const text = rows.map(row => JSON.stringify(row)).join('\n') + '\n';
  fs.writeFileSync(file, zlib.zstdCompressSync(Buffer.from(text, 'utf8')));
}

test('Codex reads .jsonl.zst rollouts, dedupes canonical files, recovers state_<N>.sqlite without double counting, and keeps refreshCache idle', async t => {
  const root = tmpDir(t);
  const codexHome = path.join(root, '.codex');
  const sessionsDir = path.join(codexHome, 'sessions', '2026', '08');
  const archivedDir = path.join(codexHome, 'archived_sessions');
  const uuid1 = '11111111-1111-4111-8111-111111111111';
  const uuid2 = '22222222-2222-4222-8222-222222222222';
  const uuidMissing = '33333333-3333-4333-8333-333333333333';

  const rows1 = [
    { timestamp: '2026-08-05T10:00:00.000Z', type: 'session_meta', payload: { id: uuid1, model_provider: 'openai', originator: 'codex_vscode', cwd: root } },
    { timestamp: '2026-08-05T10:00:01.000Z', type: 'turn_context', payload: { model: 'gpt-5.4' } },
    { timestamp: '2026-08-05T10:00:02.000Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'hello' }] } },
    { timestamp: '2026-08-05T10:00:05.000Z', type: 'event_msg', payload: { type: 'token_count', info: { last_token_usage: { input_tokens: 100, cached_input_tokens: 40, output_tokens: 20, reasoning_output_tokens: 3, total_tokens: 120 }, total_token_usage: { input_tokens: 100, cached_input_tokens: 40, output_tokens: 20, reasoning_output_tokens: 3, total_tokens: 120 } } } },
  ];
  const file1Zst = path.join(sessionsDir, `rollout-2026-08-05T10-00-00-${uuid1}.jsonl.zst`);
  const file1Jsonl = path.join(sessionsDir, `rollout-2026-08-05T10-00-00-${uuid1}.jsonl`);
  writeZstJsonl(file1Zst, rows1);
  // Coexisting uncompressed .jsonl must canonical-dedupe against .jsonl.zst rather than counting twice.
  fs.writeFileSync(file1Jsonl, rows1.map(r => JSON.stringify(r)).join('\n') + '\n');

  const rows2 = [
    { timestamp: '2026-09-01T10:00:00.000Z', type: 'session_meta', payload: { id: uuid2, model_provider: 'openai', originator: 'codex_cli_rs', cwd: root } },
    { timestamp: '2026-09-01T10:00:01.000Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'archived task' }] } },
    { timestamp: '2026-09-01T10:00:02.000Z', type: 'response_item', payload: { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'done' }] } },
    { timestamp: '2026-09-01T10:00:03.000Z', type: 'token_usage_record', payload: { response_id: 'resp-archived-1', model: 'gpt-5.4', usage: { input_tokens: 60, cached_input_tokens: 10, output_tokens: 15, reasoning_output_tokens: 5, total_tokens: 75 } } },
  ];
  writeZstJsonl(path.join(archivedDir, `rollout-2026-09-01T10-00-00-${uuid2}.jsonl.zst`), rows2);

  // Older state_4.sqlite should be superseded completely by state_5.sqlite.
  const db4 = new DatabaseSync(path.join(codexHome, 'state_4.sqlite'));
  db4.exec('CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER)');
  db4.prepare('INSERT INTO threads VALUES (?, ?, ?)').run('44444444-4444-4444-8444-444444444444', 999999, 1774104512);
  db4.close();

  const db5 = new DatabaseSync(path.join(codexHome, 'state_5.sqlite'));
  db5.exec('CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER, updated_at INTEGER, model TEXT, model_provider TEXT, source TEXT, originator TEXT, cwd TEXT, title TEXT)');
  db5.prepare('INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)').run(uuid1, 999, 1785924000, 1785924005, 'gpt-5.4', 'openai', 'vscode', null, root, 'Existing rollout');
  db5.prepare('INSERT INTO threads VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)').run(uuidMissing, 5000, 1774104512, 1780272000, 'gpt-5.4', 'openai', 'vscode', null, root, 'March thread');
  db5.close();

  const roots = policy.roots(root, {});
  assert.deepEqual(policy.codexStateDbs(roots.codex), [path.join(codexHome, 'state_5.sqlite')]);

  const cache = { salt: 'test-salt', files: new Map(), fingerprints: new Map(), listing: null };
  const scan = await scanSources(roots, 'test-salt', { reads: 0 }, { cache });
  const codex = scan.codex;
  assert.equal(codex.errors.length, 0);
  assert.equal(codex.records.length, 3);
  assert.equal(codex.records.reduce((s, r) => s + r.totalTokens, 0), 120 + 75 + 5000);

  const agg = codex.records.find(r => r.accountingKind === 'session-aggregate');
  assert(agg);
  assert.equal(agg.totalTokens, 5000);
  assert.equal(agg.model, 'gpt-5.4');
  assert.equal(agg.entry, 'desktop');
  assert.equal(agg.quality, 'partial');
  assert.equal(agg.inputUncached, null);
  assert.equal(agg.timestamp.slice(0, 7), '2026-03');

  const aggSession = codex.sessions.find(s => s.id === uuidMissing);
  assert(aggSession);
  assert.equal(aggSession.title, 'March thread');

  // Seed refreshCache listing, then verify an idle second tick is a complete no-op.
  await refreshCache(roots, 'test-salt', { reads: 0 }, cache);
  const idle = await refreshCache(roots, 'test-salt', { reads: 0 }, cache);
  assert.equal(idle.changed, false);
  assert.equal(idle.failures, 0);
});

test('Retained Codex detailed records survive rollout pruning and suppress state_5.sqlite duplicate across restart', async t => {
  const root = tmpDir(t);
  const codexHome = path.join(root, '.codex');
  const uuid = '55555555-5555-4555-8555-555555555555';
  const rollout = path.join(codexHome, 'sessions', '2026', '10', `rollout-2026-10-01T00-00-00-${uuid}.jsonl.zst`);
  writeZstJsonl(rollout, [
    { timestamp: '2026-10-01T00:00:00.000Z', type: 'session_meta', payload: { id: uuid, model_provider: 'openai', originator: 'codex_cli_rs', cwd: root } },
    { timestamp: '2026-10-01T00:00:02.000Z', type: 'token_usage_record', payload: { response_id: 'r1', model: 'gpt-5.4', usage: { input_tokens: 200, cached_input_tokens: 50, output_tokens: 100, reasoning_output_tokens: 10, total_tokens: 300 } } },
  ]);
  const db5 = new DatabaseSync(path.join(codexHome, 'state_5.sqlite'));
  db5.exec('CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER, model TEXT)');
  db5.prepare('INSERT INTO threads VALUES (?, ?, ?, ?)').run(uuid, 300, 1790812800, 'gpt-5.4');
  db5.close();

  const roots = policy.roots(root, {});
  const usageDir = path.join(root, 'usage');
  let store = new Store(usageDir, roots);
  store.ingest(await scanSources(roots, store.state.salt, { reads: 0 }), { status: 'passed' });
  assert.equal(store.records().filter(r => r.agent === 'codex').length, 1);
  assert.equal(store.records().filter(r => r.agent === 'codex').reduce((s, r) => s + r.totalTokens, 0), 300);

  // Prune the rollout from disk and restart Store.
  fs.unlinkSync(rollout);
  store = new Store(usageDir, roots);
  store.ingest(await scanSources(roots, store.state.salt, { reads: 0 }), { status: 'passed' });
  const retained = store.records().filter(r => r.agent === 'codex');
  assert.equal(retained.length, 1);
  assert.equal(retained[0].accountingKind, 'token-usage-record');
  assert.equal(retained[0].totalTokens, 300);

  // Even if both were stored in statistics.json, Store load reconciliation repairs the duplicate.
  const aggRecord = normalize.normalize('codex', { total_tokens: 300 }, { id: 'aggregate:' + uuid, session: uuid, time: '2026-10-01T00:00:00.000Z', model: 'gpt-5.4' }, store.state.salt, 'inclusive');
  aggRecord.accountingKind = 'session-aggregate';
  store.state.records[aggRecord.id] = aggRecord;
  fs.writeFileSync(path.join(usageDir, 'statistics.json'), JSON.stringify(store.state));
  store = new Store(usageDir, roots);
  assert.equal(store.records().filter(r => r.agent === 'codex').length, 1);
});

test('Codex transcript reader opens and searches .jsonl.zst by UUID filename and split-UUID session_meta header', async t => {
  const root = tmpDir(t);
  const codexHome = path.join(root, '.codex');
  const uuidMain = '66666666-6666-4666-8666-666666666666';
  const uuidSplit = '77777777-7777-4777-8777-777777777777';
  const uuidTail = '88888888-8888-4888-8888-888888888888';

  writeZstJsonl(path.join(codexHome, 'sessions', '2026', '08', `rollout-2026-08-05T10-00-00-${uuidMain}.jsonl.zst`), [
    { timestamp: '2026-08-05T10:00:00.000Z', type: 'session_meta', payload: { id: uuidMain, cwd: root } },
    { timestamp: '2026-08-05T10:00:01.000Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'check zstd needle alpha' }] } },
    { timestamp: '2026-08-05T10:00:02.000Z', type: 'response_item', payload: { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'verified compressed rollout' }] } },
  ]);
  writeZstJsonl(path.join(codexHome, 'archived_sessions', `rollout-2026-08-06T10-00-00-${uuidMain}_${uuidTail}.jsonl.zst`), [
    { timestamp: '2026-08-06T10:00:00.000Z', type: 'session_meta', payload: { id: uuidSplit, cwd: root } },
    { timestamp: '2026-08-06T10:00:01.000Z', type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text: 'split filename header match' }] } },
  ]);

  const codexRoots = policy.roots(root, {}).codex;
  const viewMain = await transcript.transcript('codex', uuidMain, codexRoots);
  assert.equal(viewMain.turns, 1);
  assert(viewMain.items.some(item => item.text && item.text.includes('check zstd needle alpha')));

  const viewSplit = await transcript.transcript('codex', uuidSplit, codexRoots);
  assert(viewSplit.items.some(item => item.text && item.text.includes('split filename header match')));

  const found = await transcript.search([{ key: 'k1', agent: 'codex', id: uuidMain }], () => codexRoots, 'needle alpha');
  assert.equal(found.results.length, 1);
  assert.equal(found.results[0].hits, 1);
});
