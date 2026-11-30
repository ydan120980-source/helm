'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const { resolveReleaseRepo } = require('../../src/quota/release-repo');
const { configuration: signingConfiguration } = require('../../scripts/m1/signing-profile');
const { selectSnapshot } = require('../../src/m1/local-snapshot');
const { selectSessions } = require('../../src/m1/session-list');
const policy = require('../../src/m1/policy');
const systemTools = require('../../src/quota/system-tools');
const { fromProvider } = require('../../src/quota/provider-resources');
const { readClientCredential } = require('../../src/quota/provider-client-login');
const { cursorCredential } = require('../../src/quota/cursor-client');
const { fromCodex } = require('../../src/quota/codex-resources');
const antigravityDaemon = require('../../src/quota/antigravity-daemon');
const usageModel = require('../../design/desktop-reference/usage-model');

test('release-repo single source supports fork override and signing-profile derives from it', () => {
  const custom = resolveReleaseRepo({ QUOTADOCK_RELEASE_REPO: 'open-org/quotadock-oss' });
  assert.equal(custom.owner, 'open-org');
  assert.equal(custom.repo, 'quotadock-oss');
  assert.equal(custom.releasesBase, 'https://github.com/open-org/quotadock-oss/releases/');
  assert.equal(custom.latestApiUrl, 'https://api.github.com/repos/open-org/quotadock-oss/releases/latest');

  const cfg = signingConfiguration({ publisher: 'Open Source Maintainer' }, {
    build: { win: {}, publish: [{ provider: 'github', owner: 'fork-owner', repo: 'fork-repo' }] },
  });
  assert.equal(cfg.publish[0].owner, 'fork-owner');
  assert.equal(cfg.publish[0].repo, 'fork-repo');

  // Dot-segments must be rejected and fall back safely to default repo.
  const dotAttempt = resolveReleaseRepo({ QUOTADOCK_RELEASE_REPO: '../evil' });
  assert.notEqual(dotAttempt.owner, '..');
  const dotAttempt2 = resolveReleaseRepo({ QUOTADOCK_RELEASE_REPO: 'owner/.' });
  assert.notEqual(dotAttempt2.repo, '.');
});

test('local-snapshot and session-list fall back to system/TZ timezone rather than Asia/Shanghai', () => {
  const prevTz = process.env.TZ;
  try {
    process.env.TZ = 'America/New_York';
    const snap = selectSnapshot({
      schemaVersion: 'UsageSnapshotV1',
      sequence: 1,
      daily: [],
      sources: [],
    });
    const list = selectSessions({
      schemaVersion: 'SessionListV1',
      sequence: 1,
      sessions: [],
    });
    assert.notEqual(snap.timezone, 'Asia/Shanghai');
    assert.notEqual(list.timezone, 'Asia/Shanghai');
    assert.ok(typeof snap.timezone === 'string' && snap.timezone.length > 0);
    assert.equal(snap.timezone, list.timezone);
  } finally {
    if (prevTz === undefined) delete process.env.TZ;
    else process.env.TZ = prevTz;
  }
});

test('policy.roots honors upstream env overrides and discovers multi-IDE globalStorage hosts', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'qd-oss-roots-'));
  try {
    const appData = path.join(tmp, 'AppData', 'Roaming');
    const insidersCline = path.join(appData, 'Code - Insiders', 'User', 'globalStorage', 'saoudrizwan.claude-dev', 'tasks');
    const windsurfKilo = path.join(appData, 'Windsurf', 'User', 'globalStorage', 'kilocode.kilo-code', 'tasks');
    fs.mkdirSync(insidersCline, { recursive: true });
    fs.mkdirSync(windsurfKilo, { recursive: true });

    const env = {
      APPDATA: appData,
      XDG_DATA_HOME: path.join(tmp, 'xdg-data'),
      GEMINI_CLI_HOME: path.join(tmp, 'custom-gemini'),
      QWEN_DATA_DIR: path.join(tmp, 'custom-qwen-projects'),
      CLINE_DATA_DIR: path.join(tmp, 'custom-cline-data'),
      PI_CODING_AGENT_DIR: path.join(tmp, 'custom-pi'),
      CONTINUE_GLOBAL_DIR: path.join(tmp, 'custom-continue'),
      KIMI_SHARE_DIR: path.join(tmp, 'custom-kimi'),
    };
    const roots = policy.roots(tmp, env);
    assert.ok(roots.opencode.includes(path.join(tmp, 'xdg-data', 'opencode')));
    assert.ok(roots.mimo.includes(path.join(tmp, 'xdg-data', 'mimocode')));
    assert.ok(roots.kilo.includes(path.join(tmp, 'xdg-data', 'kilo', 'kilo.db')));
    assert.ok(roots.kilo.includes(windsurfKilo));
    assert.ok(roots.cline.includes(insidersCline));
    assert.ok(roots.cline.includes(path.join(tmp, 'custom-cline-data', 'sessions')));
    assert.ok(roots.gemini.includes(path.join(tmp, 'custom-gemini', 'tmp')));
    assert.ok(roots.qwen.includes(path.join(tmp, 'custom-qwen-projects')));
    assert.ok(roots.pi.includes(path.join(tmp, 'custom-pi', 'sessions')));
    assert.ok(roots.continue.includes(path.join(tmp, 'custom-continue', 'dev_data', 'devdata.sqlite')));
    assert.ok(roots.kimi.includes(path.join(tmp, 'custom-kimi', 'sessions')));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('system-tools builds dynamic Claude CLI UA and honors env version/signature overrides', () => {
  assert.equal(
    systemTools.claudeOAuthUserAgent({ QUOTADOCK_CLAUDE_CLI_VERSION: '2.3.4' }),
    'claude-cli/2.3.4 (external, cli)',
  );
  assert.equal(systemTools.detectZCodeVersion({ QUOTADOCK_ZCODE_VERSION: '3.15.0' }), '3.15.0');
  assert.equal(
    systemTools.geminiWebQuerySignature({ QUOTADOCK_GEMINI_WEB_SIGNATURE: 'customSig1234567890==' }),
    'customSig1234567890==',
  );
});

test('kilo-api adapter parses prepaid balance, coding plan windows, and discovers credentials', () => {
  const fetchedAt = '2026-11-24T08:00:00.000Z';
  const res = fromProvider('kilo-api', {
    balance: 18.5,
    currency: 'USD',
    planName: 'Kilo Pass',
    windows: [
      { id: 'five_hour', label: '5h Window', remainingPercent: 72.5, resetsAt: '2026-11-24T13:00:00Z', period: { unit: 'hour', value: 5 } },
    ],
  }, fetchedAt);
  assert.equal(res.provider, 'kilo');
  assert.equal(res.entitlement.plan, 'Kilo Pass');
  assert.equal(res.pools.length, 2);
  assert.equal(res.pools[0].balances[0].remaining, '18.5');
  assert.equal(res.pools[1].windows[0].usedPercent, 27.5);
  assert.equal(res.pools[1].windows[0].durationMins, 300);

  // Edge cases: negative/NaN rejected, zero balance is unavailable (not null), workspace scope, period overflow safe.
  assert.throws(() => fromProvider('kilo-api', { balance: -1 }, fetchedAt), /PROVIDER_RESPONSE_INVALID/);
  assert.throws(() => fromProvider('kilo-api', { balance: Number.NaN }, fetchedAt), /PROVIDER_RESPONSE_INVALID/);
  const zeroWs = fromProvider('kilo-api', { balance: 0, organizationId: 'org-42' }, fetchedAt);
  assert.equal(zeroWs.pools[0].scope, 'workspace');
  assert.equal(zeroWs.pools[0].balances[0].remaining, '0');
  assert.equal(zeroWs.pools[0].balances[0].availability, 'unavailable');
  const hugePeriod = fromProvider('kilo-api', { balance: 5, windows: [{ id: 'w1', remainingPercent: 50, period: { unit: 'week', value: 1e30 } }] }, fetchedAt);
  assert.equal(hugePeriod.pools[1].windows[0].durationMins, null);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'qd-kilo-cred-'));
  try {
    const authDir = path.join(tmp, 'xdg', 'kilo');
    fs.mkdirSync(authDir, { recursive: true });
    fs.writeFileSync(path.join(authDir, 'auth.json'), JSON.stringify({ kilo: { type: 'api', key: 'kilo_test_key_123456' } }));
    const found = readClientCredential('kilo-api', tmp, { XDG_DATA_HOME: path.join(tmp, 'xdg') });
    assert.equal(found?.credential, 'kilo_test_key_123456');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('claude-web / claude-oauth parses multi-key routines and extra_usage in cents', () => {
  const fetchedAt = '2026-11-24T08:00:00.000Z';
  const res = fromProvider('claude-oauth', {
    five_hour: { utilization: 25, resets_at: '2026-11-24T13:00:00Z' },
    seven_day_cowork: { utilization: 40, resets_at: '2026-11-30T00:00:00Z' },
    extra_usage: { is_enabled: true, used_credits: 1250, monthly_limit: 5000, currency: 'USD' },
  }, fetchedAt);
  assert.ok(res.pools.some(p => p.id === 'seven_day_routines' && p.windows[0].usedPercent === 40));
  const extra = res.pools.find(p => p.id === 'extra-usage');
  assert.ok(extra);
  assert.equal(extra.windows[0].used, '12.5');
  assert.equal(extra.windows[0].total, '50');
  assert.equal(extra.windows[0].currency, 'USD');
});

test('cursor-web supports teamUsage.onDemand and cursor-client reports UNSUPPORTED for locked safe-storage', () => {
  const fetchedAt = '2026-11-24T08:00:00.000Z';
  const res = fromProvider('cursor-web', {
    membershipType: 'enterprise',
    billingCycleEnd: '2026-12-01T00:00:00Z',
    teamUsage: { onDemand: { enabled: true, used: 4200, limit: 10000 } },
  }, fetchedAt);
  const teamOd = res.pools.find(p => p.id === 'team-on-demand');
  assert.ok(teamOd);
  assert.equal(teamOd.windows[0].used, '42');
  assert.equal(teamOd.windows[0].total, '100');

  assert.throws(
    () => cursorCredential('cursor-safe-storage:v1:' + Buffer.concat([Buffer.from('v10'), Buffer.alloc(32, 1)]).toString('base64'), Date.now(), { localStatePath: null }),
    /PROVIDER_CREDENTIAL_UNSUPPORTED/,
  );
});

test('codex-resources D18 extracts spendControl individualLimit and normalizes composite planType', () => {
  const res = fromCodex({
    planType: 'enterprise_cbp_usage_based',
    rateLimits: {
      primary: { usedPercent: 10, windowDurationMins: 300, resetsAt: 1893456000 },
    },
    spendControl: {
      reached: true,
      individualLimit: { used: 1000, limit: 1000, reset_at: 1893456000 },
    },
  }, '2026-11-24T08:00:00.000Z');
  assert.equal(res.entitlement.plan, 'Enterprise');
  const sc = res.pools.find(p => p.id === 'spend-control');
  assert.ok(sc);
  assert.equal(sc.windows[0].usedPercent, 100);
  assert.equal(sc.windows[0].availability, 'unavailable');

  // Negative usage must never be clamped to 0% used; empty planType must fall through.
  const neg = fromCodex({
    planType: '',
    plan_type: 'pro_lite_usage_based',
    rateLimits: { primary: { usedPercent: 10, windowDurationMins: 300, resetsAt: 1893456000 } },
    spendControl: { individualLimit: { used: -20, limit: 100 } },
  }, '2026-11-24T08:00:00.000Z');
  assert.equal(neg.entitlement.plan, 'Pro Lite');
  assert.equal(neg.pools.find(p => p.id === 'spend-control'), undefined);
});

test('antigravity-daemon D13 decodes local hub quota, truncates/dedups buckets, skips dead PIDs, and falls back to status', async () => {
  const longId = 'b'.repeat(140);
  const built = antigravityDaemon.buildDaemonQuota(
    {
      response: {
        groups: [{
          displayName: 'Gemini Pro',
          buckets: [
            { bucketId: longId, displayName: '5h', remainingFraction: 0.6, resetTime: '2026-11-24T12:00:00Z' },
            { bucketId: longId, displayName: '5h dup', remainingFraction: 0.2, resetTime: '2026-11-24T12:00:00Z' },
          ],
        }],
      },
    },
    {
      userStatus: {
        userTier: { name: 'Google AI Pro' },
        cascadeModelConfigData: {
          clientModelConfigs: [{
            label: 'Gemini 3.8 Pro',
            modelOrAlias: { model: 'MODEL_PLACEHOLDER_M77' },
            quotaInfo: { remainingFraction: 0.6, resetTime: '2026-11-24T12:00:00Z' },
          }],
        },
      },
    },
    '2026-11-24T08:00:00.000Z',
  );
  assert.equal(built.quota.provider, 'antigravity');
  assert.equal(built.quota.entitlement.plan, 'Google AI Pro');
  assert.equal(built.quota.pools[0].windows.length, 1);
  assert.equal(built.quota.pools[0].windows[0].id.length, 100);
  assert.equal(built.quota.pools[0].windows[0].usedPercent, 40);
  assert.equal(built.modelLabels.MODEL_PLACEHOLDER_M77, 'Gemini 3.8 Pro');

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'qd-agy-hub-'));
  try {
    const dir = path.join(tmp, '.gemini', 'antigravity', 'daemon');
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'hub_60100.json'), JSON.stringify({ pid: 4321, httpsPort: 60101, httpPort: 60100, lsVersion: '2.35.0', csrfToken: 'tok-live' }));
    fs.writeFileSync(path.join(dir, 'hub_60200.json'), JSON.stringify({ pid: 9999, httpsPort: 60201, csrfToken: 'tok-dead' }));
    const probed = await antigravityDaemon.probeLocalDaemon({
      home: tmp,
      checkPid: pid => pid === 4321,
      rpc: async (_port, _tls, pathName) => pathName === antigravityDaemon.STATUS_PATH
        ? { userStatus: { cascadeModelConfigData: { clientModelConfigs: [{ label: 'Gemini Flash', modelOrAlias: { model: 'M1' }, quotaInfo: { remainingFraction: 0.9 } }] } } }
        : null,
      fetchedAt: '2026-11-24T08:00:00.000Z',
    });
    assert.equal(probed.pid, 4321);
    assert.equal(probed.quota.pools[0].id, 'daemon:models');
    assert.equal(probed.modelLabels.M1, 'Gemini Flash');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('usage-model formatPerf prioritizes e2e as primary speed, retains decode as secondary, and returns null without timing', () => {
  assert.equal(usageModel.formatPerf({ outputTokens: 5000 }), null);
  const dualView = usageModel.formatPerf({
    decodeOutputTokens: 1000,
    decodeMs: 5000,
    decodeRecords: 12,
    e2eOutputTokens: 1000,
    e2eMs: 10000,
    e2eRecords: 15,
    firstTokenMs: 12000,
    firstTokenRecords: 12,
    durationMs: 30000,
    durationRecords: 15,
  });
  assert.equal(dualView.speedKind, 'e2e');
  assert.equal(dualView.speed, '≈ 100 tok/s');
  assert.equal(dualView.e2eSpeed, '≈ 100 tok/s');
  assert.equal(dualView.decodeSpeed, '≈ 200 tok/s');
  assert.equal(dualView.decodeRecords, 12);
  assert.equal(dualView.e2eRecords, 15);
  assert.equal(dualView.firstTokenRecords, 12);
  assert.equal(dualView.durationRecords, 15);

  const e2eOnly = usageModel.formatPerf({
    e2eOutputTokens: 500,
    e2eMs: 5000,
    e2eRecords: 4,
    durationMs: 20000,
    durationRecords: 4,
  });
  assert.equal(e2eOnly.speedKind, 'e2e');
  assert.equal(e2eOnly.decodeSpeed, null);
  assert.equal(e2eOnly.e2eSpeed, '≈ 100 tok/s');

  const decodeFallback = usageModel.formatPerf({
    decodeOutputTokens: 600,
    decodeMs: 3000,
    decodeRecords: 2,
  });
  assert.equal(decodeFallback.speedKind, 'decode');
  assert.equal(decodeFallback.speed, '≈ 200 tok/s');
  assert.equal(decodeFallback.e2eSpeed, null);
});
