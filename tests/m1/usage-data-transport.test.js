'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '../../design/desktop-reference/usage-data.js'), 'utf8');
function load(transport) {
  let decodes = 0;
  const window = { usageTransport: transport, snapshotCodec: { unpack(value) { decodes++; return value.snapshot; } } };
  vm.runInNewContext(source, { window, TextDecoder, performance: { now: () => 0, clearMeasures() {}, measure() {} } });
  return { bridge: window.usageBridge, decodes: () => decodes };
}
function packed(snapshotRevision, baseRevision) {
  const encoded = {
    codec: baseRevision === undefined ? 'LocalUsageColumnsV1' : 'LocalUsageDeltaV1',
    baseRevision, snapshot: { revision: snapshotRevision },
  };
  return { snapshotRevision, snapshotBytes: new TextEncoder().encode(JSON.stringify(encoded)).buffer };
}

test('manual refresh and push share an already decoded revision and ignore delayed old bytes', async () => {
  let reply = packed(2);
  const { bridge, decodes } = load({ get: async () => reply, refresh: async () => reply });
  const [manual, pushed] = await Promise.all([bridge.refresh(1), bridge.get(1)]);
  assert.equal(manual.snapshot, pushed.snapshot);
  assert.equal(decodes(), 1);
  reply = packed(1);
  assert.equal((await bridge.get(2)).snapshot, null);
  reply = { snapshotRevision: 2, snapshotBytes: null };
  assert.equal((await bridge.get(2)).snapshot, null);
  assert.equal(decodes(), 1);
});

test('concurrent deltas without their base share one full snapshot recovery', async () => {
  let fullRequests = 0, resolve;
  const full = new Promise(done => { resolve = done; });
  const { bridge, decodes } = load({
    get: async revision => {
      if (revision !== null) return packed(3, 2);
      fullRequests++;
      return full;
    },
    refresh: async () => packed(3, 2),
  });
  const manual = bridge.refresh(1), pushed = bridge.get(1);
  await new Promise(setImmediate);
  resolve(packed(3));
  const [a, b] = await Promise.all([manual, pushed]);
  assert.equal(a.snapshot, b.snapshot);
  assert.equal(a.snapshot.revision, 3);
  assert.equal(fullRequests, 1);
  assert.equal(decodes(), 1);
});

function packedObject(snapshotRevision, baseRevision) {
  return {
    snapshotRevision,
    snapshotPacked: {
      codec: baseRevision === undefined ? 'LocalUsageColumnsV1' : 'LocalUsageDeltaV1',
      baseRevision,
      snapshot: { revision: snapshotRevision },
    },
  };
}

test('tauri snapshotPacked decodes full, unchanged null, delta, and recovers base mismatches', async () => {
  let reply = packedObject(2);
  let fullRequests = 0;
  const { bridge, decodes } = load({
    get: async revision => {
      if (revision === null) {
        fullRequests++;
        return packedObject(6);
      }
      return reply;
    },
    refresh: async () => reply,
  });

  const initial = await bridge.get(null);
  assert.equal(initial.snapshot.revision, 6);
  assert.equal(Object.hasOwn(initial, 'snapshotPacked'), false);
  assert.equal(fullRequests, 1);
  assert.equal(decodes(), 1);

  // Unchanged revision returns null without re-decoding.
  reply = { snapshotRevision: 6, snapshotPacked: null };
  assert.equal((await bridge.get(6)).snapshot, null);
  assert.equal(decodes(), 1);

  // Matching delta advances cached revision in-place.
  reply = packedObject(7, 6);
  const next = await bridge.get(6);
  assert.equal(next.snapshot.revision, 7);
  assert.equal(decodes(), 2);

  // Base-mismatched delta triggers full snapshot recovery to the newer revision cleanly.
  let fullRevision = 6;
  const { bridge: bridge2, decodes: decodes2 } = load({
    get: async revision => {
      if (revision === null) {
        fullRequests++;
        return packedObject(fullRevision);
      }
      return reply;
    },
    refresh: async () => reply,
  });
  await bridge2.get(null);
  fullRevision = 8;
  reply = packedObject(8, 99);
  const recovered = await bridge2.refresh(6);
  assert.equal(recovered.snapshot.revision, 8);
  assert.equal(decodes2(), 2);
});

test('tauri snapshotPacked handles real snapshot-codec/delta frames and undefined safely', async () => {
  const { pack, unpack } = require('../../src/m1/snapshot-codec');
  const { snapshotDelta } = require('../../src/m1/snapshot-delta');
  const { selectSnapshot } = require('../../src/m1/local-snapshot');
  const baseRow = {
    date: '2026-10-30', agent: 'codex', entry: 'cli', provider: 'openai', model: 'gpt-4.1',
    totalTokens: 1000, records: 2, pricedTokens: 1000,
    inputUncached: 600, output: 400, cacheRead: null, cacheWrite: 0, reasoning: null,
    estimatedCostUsd: 0.02, estimatedCostUpperUsd: null, cacheSavingsUsd: -0.005,
  };
  const raw1 = { schemaVersion: 'UsageSnapshotV1', sequence: 1, today: '2026-10-30', daily: [baseRow], hourly: [{ ...baseRow, hour: 9 }], sources: [] };
  const raw2 = { ...raw1, sequence: 2, daily: [raw1.daily[0], { ...baseRow, model: 'o3', totalTokens: 500 }], hourly: [raw1.hourly[0], { ...baseRow, hour: 10 }] };
  const snap1 = selectSnapshot(raw1);
  const snap2 = selectSnapshot(raw2);
  let reply = { snapshotRevision: 1, snapshotPacked: JSON.parse(JSON.stringify(pack(snap1))) };
  const win = {
    usageTransport: { get: async rev => (rev === null ? { snapshotRevision: 2, snapshotPacked: JSON.parse(JSON.stringify(pack(snap2))) } : reply), refresh: async () => reply },
    snapshotCodec: { unpack },
  };
  vm.runInNewContext(source, { window: win, TextDecoder, performance: { now: () => 0, clearMeasures() {}, measure() {} } });

  const first = await win.usageBridge.get(0);
  assert.deepEqual(first.snapshot, snap1);
  assert.equal(first.snapshot.daily[0].cacheSavingsUsd, -0.005);

  // Undefined snapshotPacked must never throw TypeError.
  reply = { snapshotRevision: 1, snapshotPacked: undefined };
  assert.equal((await win.usageBridge.get(1)).snapshot, null);

  // Real LocalUsageDeltaV1 incremental update decodes to exact snap2 while preserving row identity.
  const delta = JSON.parse(JSON.stringify(snapshotDelta(raw1, raw2, 1)));
  assert.equal(delta.codec, 'LocalUsageDeltaV1');
  reply = { snapshotRevision: 2, snapshotPacked: delta };
  const second = await win.usageBridge.get(1);
  assert.deepEqual(second.snapshot, snap2);
  assert.equal(second.snapshot.daily[0], first.snapshot.daily[0]);
});
