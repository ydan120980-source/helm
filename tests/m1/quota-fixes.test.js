'use strict';
require('./experimental-on');
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { EventEmitter } = require('node:events');
const { fromProvider } = require('../../src/quota/provider-resources');
const { readProvider } = require('../../src/quota/provider-http');
const { cursorCredential, decryptWindowsSafeStorage } = require('../../src/quota/cursor-client');
const { readClientCredential, createClientLogin } = require('../../src/quota/provider-client-login');
const { remove } = require('./temp');

const at = '2026-10-23T00:00:00.000Z';

test('claude-web parses weekly_scoped (excluding all-models) and degrades gracefully on null window', () => {
  const res = fromProvider('claude-web', {
    five_hour: { utilization: 15, resets_at: '2026-10-23T05:00:00.000Z' },
    seven_day_sonnet: { utilization: null },
    seven_day_oauth_apps: { utilization: 12 },
    limits: [
      { kind: 'weekly_scoped', percent: 94, scope: { model: { slug: 'claude-opus-5-5', display_name: 'Opus 5.5' } }, resets_at: '2026-10-30T00:00:00.000Z' },
      { kind: 'weekly_scoped', percent: 94, scope: { model: { slug: 'claude-opus-5-5', display_name: 'Opus 5.5' } } },
      { kind: 'weekly_scoped', percent: 50, scope: { model: { slug: 'all-models', display_name: 'All models' } } },
    ],
  }, at);
  assert.deepEqual(res.pools.map(p => p.id), ['five_hour', 'seven_day_oauth_apps', 'weekly-scoped-claude-opus-5-5']);
  assert.equal(res.pools[2].windows[0].usedPercent, 94);
  assert.equal(res.incomplete, true);
});

test('cursor-web skips disabled onDemand and empty null-limit personal-cap, keeping resetsAt null', () => {
  const res = fromProvider('cursor-web', {
    membershipType: 'pro',
    individualUsage: {
      plan: { totalPercentUsed: 10, used: 0, limit: 2000 },
      overall: { enabled: true, used: 0, limit: null, remaining: null },
      onDemand: { enabled: false, used: 0, limit: null, remaining: null },
    },
  }, at);
  assert.deepEqual(res.pools.map(p => p.id), ['reported-total', 'plan-budget']);
  assert.equal(res.pools[0].windows[0].resetsAt, null);
  assert.equal(res.pools[1].windows[0].total, '20');
});

test('cursor-client decrypts Windows cursor-safe-storage:v1 AES-256-GCM JWT and rejects opaque curs tokens', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cursor-gcm-'));
  t.after(() => remove(dir));
  const masterKey = crypto.randomBytes(32);
  const fakeDpapiBlob = Buffer.from('FAKE_DPAPI_KEY_PAYLOAD');
  const encryptedKeyB64 = Buffer.concat([Buffer.from('DPAPI'), fakeDpapiBlob]).toString('base64');
  const localStatePath = path.join(dir, 'Local State');
  fs.writeFileSync(localStatePath, JSON.stringify({ os_crypt: { encrypted_key: encryptedKeyB64 } }));

  const header = Buffer.from(JSON.stringify({ alg: 'HS256', typ: 'JWT' })).toString('base64url');
  const payload = Buffer.from(JSON.stringify({ sub: 'google-oauth2|user_01SYNTHETIC', exp: Math.floor((Date.now() + 3600_000) / 1000) })).toString('base64url');
  const jwt = `${header}.${payload}.sig`;

  const iv = crypto.randomBytes(12);
  const cipher = crypto.createCipheriv('aes-256-gcm', masterKey, iv);
  const ct = Buffer.concat([cipher.update(jwt, 'utf8'), cipher.final()]);
  const tag = cipher.getAuthTag();
  const safeStorageValue = 'cursor-safe-storage:v1:' + Buffer.concat([Buffer.from('v10'), iv, ct, tag]).toString('base64');

  const decrypted = decryptWindowsSafeStorage(safeStorageValue, {
    localStatePath,
    unprotectDpapi: blob => { assert.deepEqual(blob, fakeDpapiBlob); return masterKey; },
  });
  assert.equal(decrypted, jwt);

  const cred = cursorCredential(safeStorageValue, Date.now(), { localStatePath, unprotectDpapi: () => masterKey });
  assert.equal(cred.context.cursor.subject, 'user_01SYNTHETIC');
  assert(cred.credential.startsWith('WorkosCursorSessionToken=user_01SYNTHETIC%3A%3A'));
  assert.throws(() => cursorCredential('curs_opaque_token_12345'), /PROVIDER_CREDENTIAL_UNSUPPORTED/);
});

test('zai-cn maps 401/403 errors, decodes 5h/weekly units, and prefers CREDIT_LIMIT over TOKENS_LIMIT', () => {
  assert.throws(() => fromProvider('zai-cn', { code: 401, data: { limits: [] } }, at), /PROVIDER_AUTH_REQUIRED/);
  assert.throws(() => fromProvider('zai-cn', { code: 403, data: { limits: [] } }, at), /PROVIDER_ACCESS_DENIED/);
  const res = fromProvider('zai-cn', {
    code: 200,
    data: {
      planName: 'Pro',
      limits: [
        { type: 'TOKENS_LIMIT', unit: 3, number: 5, percentage: 12 },
        { type: 'CREDIT_LIMIT', unit: 3, number: 5, percentage: 25, nextResetTime: 1792731600000 },
        { type: 'TOKENS_LIMIT', unit: 6, number: 1, percentage: 40 },
        { type: 'TOKENS_LIMIT', unit: 9, number: 99, percentage: 5 },
      ],
    },
  }, at);
  assert.equal(res.incomplete, true);
  assert.equal(res.pools.length, 2);
  assert.equal(res.pools[0].id, 'five_hour');
  assert.equal(res.pools[0].windows[0].label, 'CREDIT_LIMIT');
  assert.equal(res.pools[0].windows[0].usedPercent, 25);
  assert.equal(res.pools[0].windows[0].durationMins, 300);
  assert.equal(res.pools[1].id, 'weekly');
  assert.equal(res.pools[1].windows[0].durationMins, 10080);
});

test('provider-http sends claude-cli UA for claude-oauth and bare Authorization for zai-global', async () => {
  const seen = [];
  const mockGet = (url, opts, cb) => {
    seen.push({ url, headers: opts.headers });
    const req = new EventEmitter();
    req.destroy = () => {};
    process.nextTick(() => {
      const res = new EventEmitter();
      res.statusCode = 200;
      res.destroy = () => {};
      cb(res);
      res.emit('data', Buffer.from('{"five_hour":{"utilization":10}}'));
      res.emit('end');
    });
    return req;
  };
  await readProvider('claude-oauth', 'tok_synthetic_1234', { get: mockGet });
  await readProvider('zai-global', 'key_synthetic_1234', { get: mockGet });
  assert.match(seen[0].headers['User-Agent'], /^claude-cli\/\d+\.\d+\.\d+ \(external, cli\)$/);
  assert.equal(seen[0].headers.Authorization, 'Bearer tok_synthetic_1234');
  assert.equal(seen[1].headers.Authorization, 'key_synthetic_1234');
});

test('copilot-api drops entitlement=0 and unlimited snapshots and computes usedPercent', async () => {
  const res = fromProvider('copilot-api', {
    copilot_plan: 'individual',
    quota_reset_date: '2026-12-01',
    quota_snapshots: {
      chat: { percent_remaining: 100, entitlement: 200, unlimited: false },
      completions: { percent_remaining: 97.8, entitlement: 2000, unlimited: false },
      premium_interactions: { percent_remaining: 0, entitlement: 0, unlimited: false },
    },
  }, at);
  assert.equal(res.entitlement.plan, 'individual');
  assert.deepEqual(res.pools.map(p => p.id), ['chat', 'completions']);
  assert.equal(res.pools[0].windows[0].usedPercent, 0);
  assert.equal(res.pools[1].windows[0].usedPercent, 2.2);
  assert.equal(res.pools[1].windows[0].cadence, 'calendar');
  assert.equal(res.pools[1].windows[0].resetsAt, '2026-12-01T00:00:00.000Z');

  const client = createClientLogin({
    root: os.tmpdir(), toolsRoot: os.tmpdir(), environment: () => ({ home: os.tmpdir() }),
    ghToken: async () => ({ credential: 'gho_synthetic_cli_token', expiresAt: null, context: null }),
  });
  const login = await client.login('copilot-api', new AbortController().signal);
  assert.equal(login.credential, 'gho_synthetic_cli_token');
});

test('cline-api and kimi-cli parse usage windows and read bounded local credentials', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cline-kimi-'));
  t.after(() => remove(dir));

  const cline = fromProvider('cline-api', {
    success: true,
    data: { plan: 'Pro', limits: [{ type: 'five_hour', percentUsed: 35, resetsAt: '2026-10-23T05:00:00.000Z' }] },
  }, at);
  assert.equal(cline.pools[0].windows.length, 1);
  assert.equal(cline.pools[0].windows[0].usedPercent, 35);
  assert.equal(cline.incomplete, true);

  const kimi = fromProvider('kimi-cli', {
    membership: { level: 'LEVEL_INTERMEDIATE' },
    usage: { limit: 100, remaining: 25, resetTime: 1792731600 },
    limits: [{ window: { duration: 300, timeUnit: 'TIME_UNIT_MINUTE' }, detail: { limit: 50, used: 10, resetTime: '2026-10-23T05:00:00.000Z' } }],
  }, at);
  assert.equal(kimi.entitlement.plan, 'Intermediate');
  assert.equal(kimi.pools.length, 2);
  assert.equal(kimi.pools[0].windows[0].usedPercent, 75);
  assert.equal(kimi.pools[1].windows[0].durationMins, 300);

  fs.mkdirSync(path.join(dir, '.cline/data/settings'), { recursive: true });
  fs.writeFileSync(path.join(dir, '.cline/data/settings/providers.json'), JSON.stringify({ providers: { cline: { settings: { auth: { accessToken: 'tok_cline_1234' } } } } }));
  assert.equal(readClientCredential('cline-api', dir).credential, 'workos:tok_cline_1234');

  fs.mkdirSync(path.join(dir, '.kimi-code/credentials'), { recursive: true });
  fs.writeFileSync(path.join(dir, '.kimi-code/credentials/kimi-code.json'), JSON.stringify({ access_token: 'tok_kimi_1234', expires_at: Math.floor((Date.now() + 3600_000) / 1000) }));
  assert.equal(readClientCredential('kimi-cli', dir).credential, 'tok_kimi_1234');

  const kimiMs = fromProvider('kimi-cli', {
    usage: { limit: 100, remaining: 50, resetTime: 1792731600000 },
  }, at);
  assert.equal(kimiMs.pools[0].windows[0].resetsAt, '2026-10-23T05:00:00.000Z');
  const kimiOverflow = fromProvider('kimi-cli', {
    usage: { limit: 100, remaining: 50, resetTime: 9e16 },
  }, at);
  assert.equal(kimiOverflow.pools[0].windows[0].resetsAt, null);
});
