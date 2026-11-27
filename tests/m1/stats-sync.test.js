'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');

const syncSource = fs.readFileSync(path.join(__dirname, '../../ui/src/pages/stats/sync-model.ts'), 'utf8');
const syncCode = ts.transpileModule(syncSource, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
}).outputText;
const syncExports = {};
new Function('exports', syncCode)(syncExports);
const { monthRange, diffUsageToCost, diffCostToUsage } = syncExports;

const baseUsage = (over = {}) => ({
  period: 'all', metric: 'tokens', agent: 'all', source: 'all', model: 'all', mode: 'flow',
  display: 'daily', grain: 'auto', trendRange: null, selectedDay: null, heatRange: '365', palette: 'orange', slot: null, hidden: [],
  ...over
});

const baseCost = (over = {}) => ({
  period: 'all', month: null, custom: null, agents: null, gapsOnly: false, cal: null, by: 'model', sort: 'tokens', open: null,
  all: false, query: '', monthsAll: false, trend: 'daily', hidden: new Set(), compBy: 'agent', ring: 'full', bars: 'stacked',
  panel: 'both', panelTab: 'composition', grain: 'auto', chartView: 'area', heroSlide: 'range',
  ...over
});

test('monthRange computes clamped calendar boundaries for current and past months', () => {
  assert.deepEqual(monthRange('2026-10', '2026-11-22'), { start: '2026-10-01', end: '2026-10-31' });
  assert.deepEqual(monthRange('2026-11', '2026-11-22'), { start: '2026-11-01', end: '2026-11-22' });
  assert.deepEqual(monthRange('2024-02', '2026-11-22'), { start: '2024-02-01', end: '2024-02-29' });
});

test('diffUsageToCost synchronizes period, trendRange, agent, model, grain, and display without clobbering manual search', () => {
  const prevU = baseUsage();
  const nextU = baseUsage({ period: '30', agent: 'claude', model: 'claude-sonnet-4-5', grain: 'week', display: 'total' });
  const plan = diffUsageToCost(prevU, nextU, baseCost(), '');
  assert.ok(plan);
  assert.equal(plan.period, '30');
  assert.equal(plan.patch.query, 'claude-sonnet-4-5');
  assert.equal(plan.patch.grain, 'week');
  assert.equal(plan.patch.trend, 'cumulative');
  assert.deepEqual([...plan.patch.agents], ['claude']);
  assert.equal(plan.nextSyncedModelQuery, 'claude-sonnet-4-5');

  // Unrelated Usage state change (e.g. selectedDay / palette) emits no Cost patch.
  const passive = diffUsageToCost(nextU, { ...nextU, selectedDay: '2026-11-20', palette: 'blue' }, baseCost({
    period: '30', agents: new Set(['claude']), query: 'claude-sonnet-4-5', grain: 'week', trend: 'cumulative'
  }), 'claude-sonnet-4-5');
  assert.equal(passive, null);

  // Clearing model clears synced query only if user has not edited Cost search manually.
  const clearSynced = diffUsageToCost(nextU, { ...nextU, model: 'all' }, baseCost({ query: 'claude-sonnet-4-5' }), 'claude-sonnet-4-5');
  assert.equal(clearSynced.patch.query, '');
  const keepManual = diffUsageToCost(nextU, { ...nextU, model: 'all' }, baseCost({ query: 'gpt-' }), 'claude-sonnet-4-5');
  assert.equal(keepManual, null);
});

test('diffCostToUsage mirrors Cost period/custom/month/agent/grain/trend back to Usage cleanly with zero ping-pong', () => {
  const prevC = baseCost();
  const nextC = baseCost({ custom: { from: '2026-11-01', to: '2026-11-10' }, agents: new Set(['codex']), grain: 'day', trend: 'cumulative' });
  const patch = diffCostToUsage(prevC, nextC, baseUsage(), '2026-11-22');
  assert.deepEqual(patch, {
    agent: 'codex',
    trendRange: { start: '2026-11-01', end: '2026-11-10' },
    grain: 'day',
    display: 'total',
  });

  // Once applied, applying diffUsageToCost returns null (idempotent / zero loop).
  const appliedU = baseUsage(patch);
  assert.equal(diffUsageToCost(baseUsage(), appliedU, nextC, ''), null);

  // Selecting a month bar in Cost updates Usage trendRange to that clamped month.
  const monthPatch = diffCostToUsage(prevC, baseCost({ month: '2026-11' }), baseUsage(), '2026-11-22');
  assert.deepEqual(monthPatch, { trendRange: { start: '2026-11-01', end: '2026-11-22' } });
});
