'use strict';
// Runtime behavioral tests for ui/src/pages/perf-logic.ts:
// verifies formatTps, 3-state TTFT coverage in speedMeta/speedTooltip, and request-level tooltips.
// Uses typescript.transpileModule so tests stay compatible with CI Node 22.15 without strip-types.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const logicFile = path.resolve(__dirname, '../../ui/src/pages/perf-logic.ts');
const transpiled = ts.transpileModule(fs.readFileSync(logicFile, 'utf8'), {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const logic = {};
vm.runInNewContext(transpiled, { exports: logic, module: { exports: logic } });
const {
  formatTps,
  speedMeta,
  speedTooltip,
  requestSpeedTooltip,
  requestE2eTileTooltip,
  requestDecodeTileTooltip,
} = logic;

function perfView(overrides) {
  return {
    speed: '≈ 100 tok/s',
    speedKind: 'e2e',
    decodeSpeed: null,
    e2eSpeed: '≈ 100 tok/s',
    ttft: null,
    duration: '5.0s',
    rate: 100,
    decodeRate: null,
    e2eRate: 100,
    ttftMs: null,
    durationMs: 5000,
    decodeRecords: 0,
    e2eRecords: 10,
    firstTokenRecords: 0,
    durationRecords: 10,
    ...overrides,
  };
}

test('formatTps formats sub-1, normal, thousands-grouped, and invalid rates consistently', () => {
  assert.equal(formatTps(null), null);
  assert.equal(formatTps(undefined), null);
  assert.equal(formatTps(0), null);
  assert.equal(formatTps(-5), null);
  assert.equal(formatTps(NaN), null);
  assert.equal(formatTps(Infinity), null);
  assert.equal(formatTps(0.028), '< 0.1 tok/s');
  assert.equal(formatTps(0.099), '< 0.1 tok/s');
  assert.equal(formatTps(0.333), '≈ 0.3 tok/s');
  assert.equal(formatTps(1), '≈ 1 tok/s');
  assert.equal(formatTps(91.4), '≈ 91 tok/s');
  assert.equal(formatTps(2863), '≈ 2,863 tok/s');
});

test('speedMeta distinguishes all-TTFT, partial-TTFT (mixed sources), and no-TTFT honestly', () => {
  // 1. All records have TTFT + valid decodeSpeed
  const fullWithDecode = speedMeta(perfView({
    decodeSpeed: '≈ 180 tok/s',
    decodeRate: 180,
    decodeRecords: 10,
    firstTokenRecords: 10,
    durationRecords: 10,
  }));
  assert.equal(fullWithDecode.label, '端到端速度');
  assert.equal(fullWithDecode.tag, 'E2E');
  assert.equal(fullWithDecode.sub, '流式 ≈ 180 tok/s');
  assert.equal(fullWithDecode.decodeDetail, '流式（去首字） ≈ 180 tok/s');
  assert.match(fullWithDecode.tip, /含首字等待与推理 token/);
  assert.match(fullWithDecode.tip, /流式（去首字） ≈ 180 tok\/s/);

  // 2. All records have TTFT, but every decode span < 1000ms (Bug 1 regression)
  const fullSubSecondDecode = speedMeta(perfView({
    decodeSpeed: null,
    decodeRecords: 0,
    e2eRecords: 16,
    firstTokenRecords: 16,
    durationRecords: 16,
  }));
  assert.equal(fullSubSecondDecode.decodeDetail, null);
  assert.match(fullSubSecondDecode.tip, /流式段不足 1s/);
  assert.doesNotMatch(fullSubSecondDecode.tip, /未记录首字/);

  // 3. Mixed sources: 50 no-TTFT Claude records + 1 short TTFT Antigravity record (P0-2 regression)
  const mixedNoDecode = speedMeta(perfView({
    decodeSpeed: null,
    decodeRecords: 0,
    e2eRecords: 50,
    firstTokenRecords: 1,
    durationRecords: 51,
  }));
  assert.equal(mixedNoDecode.decodeDetail, null);
  assert.match(mixedNoDecode.tip, /部分记录含首字等待（1\/51）/);
  assert.doesNotMatch(mixedNoDecode.tip, /（含首字等待与推理 token；流式段不足 1s/);

  // 4. Mixed sources: 100 no-TTFT Claude + 5 TTFT Antigravity with decodeSpeed
  const mixedWithDecode = speedMeta(perfView({
    decodeSpeed: '≈ 200 tok/s',
    decodeRate: 200,
    decodeRecords: 5,
    e2eRecords: 105,
    firstTokenRecords: 5,
    durationRecords: 105,
  }));
  assert.match(mixedWithDecode.tip, /部分记录含首字等待（5\/105）/);
  assert.match(mixedWithDecode.tip, /流式（去首字） ≈ 200 tok\/s（基于 5 条）/);
  assert.match(mixedWithDecode.decodeDetail, /基于 5 条/);

  // 5. No TTFT recorded at all (even if anomalous decodeSpeed is present, never contradict!)
  const noTtftAnomalous = speedMeta(perfView({
    decodeSpeed: '≈ 150 tok/s',
    firstTokenRecords: 0,
    durationRecords: 20,
    e2eRecords: 20,
  }));
  assert.equal(noTtftAnomalous.decodeDetail, null);
  assert.match(noTtftAnomalous.tip, /该来源未记录首字时刻/);
  assert.doesNotMatch(noTtftAnomalous.tip, /流式（去首字）/);
  assert.doesNotMatch(noTtftAnomalous.tip, /含首字等待/);

  // 6. Legacy decode-only fallback
  const decodeFallback = speedMeta(perfView({
    speed: '≈ 120 tok/s',
    speedKind: 'decode',
    e2eSpeed: null,
    e2eRate: null,
    decodeSpeed: '≈ 120 tok/s',
    decodeRate: 120,
    decodeRecords: 3,
    firstTokenRecords: 3,
    durationRecords: 3,
  }));
  assert.equal(decodeFallback.label, '流式速度');
  assert.equal(decodeFallback.tag, 'Decode');
  assert.equal(speedTooltip(perfView({ speed: null, e2eSpeed: null, speedKind: null })), undefined);
});

test('request-level tooltips reflect firstTokenMs presence, formatted decodeTps, and missing reasons', () => {
  assert.equal(requestSpeedTooltip({ firstTokenMs: 1000, decodeTps: 200, e2eTps: null }), undefined);
  assert.equal(
    requestSpeedTooltip({ firstTokenMs: 1000, decodeTps: 2863, e2eTps: 100 }),
    '端到端速度（含首字等待与推理 token） · 流式（去首字） ≈ 2,863 tok/s'
  );
  assert.match(
    requestSpeedTooltip({ firstTokenMs: 3000, decodeTps: null, e2eTps: 2863 }),
    /含首字等待与推理 token；流式段不足 1s/
  );
  const claudeTip = requestSpeedTooltip({ firstTokenMs: null, decodeTps: null, e2eTps: 0.333 });
  assert.match(claudeTip, /该来源未记录首字时刻/);
  assert.doesNotMatch(claudeTip, /含首字等待/);

  assert.match(requestE2eTileTooltip({ firstTokenMs: 500 }), /含首字等待与推理 token/);
  assert.match(requestE2eTileTooltip({ firstTokenMs: null }), /该来源未记录首字时刻/);
  assert.doesNotMatch(requestE2eTileTooltip({ firstTokenMs: null }), /含首字等待/);

  assert.match(requestDecodeTileTooltip({ firstTokenMs: null, decodeTps: null }), /未记录首字时刻/);
  assert.match(requestDecodeTileTooltip({ firstTokenMs: 500, decodeTps: null }), /不足 100 token 或流式段不足 1s/);
  assert.match(requestDecodeTileTooltip({ firstTokenMs: 500, decodeTps: 0.333 }), /扣除首字等待后的流式生成速度/);
});
