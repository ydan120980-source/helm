'use strict';
// Codex tracks service_tier across thread_settings_applied events (keeping the prior tier
// when thread_settings omits service_tier, clearing it when unrecognized), applies
// asymmetric merging (standard > ultrafast > fast > flex) across duplicate observations,
// scales cost by tier multipliers, and routes codex-auto-review by UTC release date.
const test = require('node:test');
const assert = require('node:assert/strict');
const { parseObjects } = require('../../src/m1/sources');
const { selectUsageSnapshot } = require('../../src/m1/usage-snapshot');
const { evaluate } = require('../../src/m1/pricing');
const { createPricing } = require('../../src/m1/valuation');

const tc = (ts, total, last) => ({
  type: 'event_msg', timestamp: ts,
  payload: { type: 'token_count', info: { total_token_usage: { input_tokens: 100, output_tokens: 20, total_tokens: total }, last_token_usage: last } },
});

test('thread_settings_applied tracks fast/priority and keeps prior tier when key is absent', () => {
  const objects = [
    { type: 'session_meta', timestamp: '2026-10-05T12:00:00Z', payload: { id: 's-tier', model_provider: 'openai' } },
    { type: 'turn_context', timestamp: '2026-10-05T12:00:01Z', payload: { model: 'gpt-5.5' } },
    { type: 'event_msg', timestamp: '2026-10-05T12:00:02Z', payload: { type: 'thread_settings_applied', thread_settings: { service_tier: 'priority' } } },
    tc('2026-10-05T12:00:03Z', 120, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
    // Missing service_tier key keeps 'fast'
    { type: 'event_msg', timestamp: '2026-10-05T12:00:04Z', payload: { type: 'thread_settings_applied', thread_settings: { model: 'gpt-5.4' } } },
    tc('2026-10-05T12:00:05Z', 240, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
    // default -> standard
    { type: 'event_msg', timestamp: '2026-10-05T12:00:06Z', payload: { type: 'thread_settings_applied', thread_settings: { service_tier: 'default' } } },
    tc('2026-10-05T12:00:07Z', 360, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
  ];
  const records = parseObjects('codex', objects, 'salt', 'fb');
  assert.equal(records.length, 3);
  assert.equal(records[0].serviceTier, 'fast');
  assert.equal(records[1].serviceTier, 'fast');
  assert.equal(records[2].serviceTier, 'standard');

  // Pricing multipliers: gpt-5.5 fast = 2.5x, gpt-5.4 fast = 2.0x, standard = 1.0x
  const r55 = { inputUncached: 5e-6, output: 30e-6, cacheRead: 5e-7, cacheWrite: 0, provenance: 'official' };
  const r54 = { inputUncached: 2.5e-6, output: 15e-6, cacheRead: 2.5e-7, cacheWrite: 0, provenance: 'official' };
  const pricing = createPricing({ overrides: {}, modelCatalog: { 'openai/gpt-5.5': r55, 'openai/gpt-5.4': r54 }, billing: { autoSync: false, defaults: {}, mappings: {} } });
  const base55 = (100 * 5e-6) + (20 * 30e-6);
  const base54 = (100 * 2.5e-6) + (20 * 15e-6);
  assert(Math.abs(pricing.estimate(records[0]).lower - base55 * 2.5) < 1e-12);
  assert(Math.abs(pricing.estimate(records[1]).lower - base54 * 2.0) < 1e-12);
  assert(Math.abs(evaluate(records[2], {}, r54).lower - base54) < 1e-12);
});

test('asymmetric service_tier merge never downgrades standard to fast', () => {
  const base = { id: 'id', agent: 'codex', entry: 'cli', provider: 'openai', model: 'gpt-5.5', timestamp: '2026-10-05T12:00:00Z', inputUncached: 100, output: 20, cacheRead: 0, cacheWrite: 0, reasoning: null, totalTokens: 120, quality: 'measured' };
  const merged = selectUsageSnapshot({ ...base, serviceTier: 'fast' }, { ...base, serviceTier: 'standard' });
  assert.equal(merged.record.serviceTier, 'standard');
  const mergedRev = selectUsageSnapshot({ ...base, serviceTier: 'standard' }, { ...base, serviceTier: 'fast' });
  assert.equal(mergedRev.record.serviceTier, 'standard');
});

test('codex-auto-review routes to dated fallback model by UTC timestamp', () => {
  const objects = [
    { type: 'session_meta', timestamp: '2026-08-15T12:00:00Z', payload: { id: 's-auto', model_provider: 'openai' } },
    { type: 'turn_context', timestamp: '2026-08-15T12:00:01Z', payload: { model: 'codex-auto-review' } },
    tc('2026-08-15T12:00:02Z', 120, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
    tc('2026-04-01T12:00:02Z', 240, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
  ];
  const records = parseObjects('codex', objects, 'salt', 'fb');
  assert.equal(records.length, 2);
  assert.equal(records[0].model, 'gpt-5.6-luna');
  assert.equal(records[1].model, 'gpt-5.4');
});
