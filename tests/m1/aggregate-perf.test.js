'use strict';
// Two rates from one aggregate, never one blended rate.
//   decode — the span from the first streamed token to the end, only for records that
//            recorded a first token. This is streaming speed.
//   e2e    — the whole turn including the first token, for every record with a duration.
//            This is wall-clock speed.
// A client that never records a first token must contribute to e2e only. Mixing the two
// numerators (subtracting the first token where it exists, using the full duration where it
// does not) is exactly what made Agents incomparable before.
const test = require('node:test');
const assert = require('node:assert/strict');
const {addPerf, mergePerf} = require('../../src/m1/aggregate');
const rec = (durationMs, output, firstTokenMs) => ({
  durationMs, output, ...(firstTokenMs === undefined ? {} : {firstTokenMs}),
});

test('a record with a first token feeds both rates', () => {
  const perf = {};
  addPerf(perf, rec(10000, 500, 2000));
  assert.equal(perf.e2eMs, 10000);
  assert.equal(perf.e2eRecords, 1);
  assert.equal(perf.e2eOutputTokens, 500);
  assert.equal(perf.decodeMs, 8000, 'the first token is excluded from streaming time');
  assert.equal(perf.decodeRecords, 1);
  assert.equal(perf.decodeOutputTokens, 500);
  assert.equal(perf.firstTokenMs, 2000);
});

test('a record without a first token feeds end-to-end only', () => {
  const perf = {};
  addPerf(perf, rec(10000, 500));
  assert.equal(perf.e2eMs, 10000, 'the whole turn still counts end to end');
  assert.equal(perf.e2eOutputTokens, 500);
  assert.equal(perf.decodeMs, undefined, 'no first token means no streaming rate at all');
  assert.equal(perf.decodeRecords, undefined);
  assert.equal(perf.decodeOutputTokens, undefined);
});

test('the two rates cover different record sets when sources differ', () => {
  const perf = {};
  addPerf(perf, rec(10000, 500, 2000));   // both
  addPerf(perf, rec(6000, 300));          // end-to-end only
  assert.equal(perf.e2eRecords, 2, 'both records have a duration');
  assert.equal(perf.decodeRecords, 1, 'only one recorded a first token');
  assert.equal(perf.e2eMs, 16000);
  assert.equal(perf.decodeMs, 8000);
  assert.equal(perf.e2eOutputTokens, 800);
  assert.equal(perf.decodeOutputTokens, 500);
});

test('a first token at the very end contributes nothing to the streaming rate', () => {
  const perf = {};
  addPerf(perf, rec(5000, 100, 5000));
  assert.equal(perf.e2eMs, 5000, 'the turn still counts end to end');
  assert.equal(perf.decodeMs, undefined, 'a zero-length stream is not a rate');
});

test('a first token beyond the duration is discarded, keeping end-to-end', () => {
  const perf = {};
  addPerf(perf, rec(5000, 100, 9000));
  assert.equal(perf.firstTokenMs, undefined, 'contradictory first token is not recorded');
  assert.equal(perf.e2eMs, 5000);
  assert.equal(perf.decodeMs, undefined);
});

test('zero output contributes to neither rate', () => {
  const perf = {};
  addPerf(perf, rec(5000, 0, 1000));
  assert.equal(perf.durationMs, 5000, 'the duration itself is still counted');
  assert.equal(perf.firstTokenMs, 1000, 'and the first token');
  assert.equal(perf.e2eMs, undefined, 'but a rate needs tokens');
  assert.equal(perf.decodeMs, undefined);
});

test('a conflicting record contributes to neither rate', () => {
  const perf = {};
  addPerf(perf, {...rec(5000, 100, 1000), usageConflict: true});
  assert.equal(perf.e2eMs, undefined);
  assert.equal(perf.decodeMs, undefined);
});

test('an out-of-range duration is ignored entirely', () => {
  for (const durationMs of [0, -1, 3_600_001, 1.5, null, undefined]) {
    const perf = {};
    addPerf(perf, rec(durationMs, 100, 10));
    assert.deepEqual(perf, {}, `duration ${durationMs} must not be aggregated`);
  }
});

test('merging adds both rates without blending them', () => {
  const a = {}, b = {};
  addPerf(a, rec(10000, 500, 2000));
  addPerf(b, rec(6000, 300));
  mergePerf(a, b);
  assert.equal(a.e2eMs, 16000);
  assert.equal(a.e2eRecords, 2);
  assert.equal(a.decodeMs, 8000, 'the record without a first token stays out of decode');
  assert.equal(a.decodeRecords, 1);
  assert.equal(a.decodeOutputTokens, 500);
});

test('merge ignores non-perf keys and non-positive values', () => {
  const target = {};
  mergePerf(target, {decodeMs: 100, bogus: 50, e2eMs: 0, decodeRecords: -3});
  assert.deepEqual(target, {decodeMs: 100}, 'only real, positive perf counters merge');
});
