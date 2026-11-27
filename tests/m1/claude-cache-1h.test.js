'use strict';
// Anthropic 1-hour ephemeral cache writes cost 2.0x uncached input, while 5-minute writes
// cost 1.25x. Records that carry cache_creation.ephemeral_1h_input_tokens must preserve
// that split through snapshot deduplication and valuation.
const test = require('node:test');
const assert = require('node:assert/strict');
const { parseObjects } = require('../../src/m1/sources');
const { evaluate } = require('../../src/m1/pricing');
const { createPricing } = require('../../src/m1/valuation');

const row = (id, usage) => ({
  type: 'assistant', sessionId: 'sess-1h', timestamp: '2026-10-05T12:00:00Z',
  message: { id, model: 'claude-sonnet-4-5', usage },
});

test('claude 1h cache writes are priced at 2x input while 5m writes stay at 1.25x', () => {
  const records = parseObjects('claude', [
    row('m1', {
      input_tokens: 1_000_000, output_tokens: 0, cache_read_input_tokens: 0,
      cache_creation_input_tokens: 1_000_000,
      cache_creation: { ephemeral_5m_input_tokens: 400_000, ephemeral_1h_input_tokens: 600_000 },
    }),
  ], 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].cacheWrite, 1_000_000);
  assert.equal(records[0].cacheWrite1h, 600_000);

  // claude-sonnet-4-5: input=$3/M, 5m=$3.75/M, 1h=$6/M.
  // Expected: 1M*3 + 0.4M*3.75 + 0.6M*6 = 3 + 1.5 + 3.6 = 8.1
  const rates = { inputUncached: 3e-6, output: 15e-6, cacheRead: 3e-7, cacheWrite: 3.75e-6, provenance: 'official' };
  const ev = evaluate(records[0], {}, rates);
  assert.equal(ev.reason, 'exact');
  assert(Math.abs(ev.lower - 8.1) < 1e-9, `expected 8.1, got ${ev.lower}`);

  const pricing = createPricing({ overrides: {}, modelCatalog: { 'anthropic/claude-sonnet-4-5': rates }, billing: { autoSync: false, defaults: {}, mappings: {} } });
  const est = pricing.estimate(records[0]);
  assert(Math.abs(est.lower - 8.1) < 1e-9);
  assert(Math.abs(est.parts.cacheWrite - 5.1) < 1e-9, 'parts.cacheWrite must reflect 5m + 1h cost');
  const sumParts = Object.values(est.parts).reduce((a, b) => a + b, 0);
  assert(Math.abs(sumParts - est.lower) < 1e-9);
});

test('manual price overrides do not get an implicit 2x multiplier for 1h writes', () => {
  const records = parseObjects('claude', [
    row('m2', {
      input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0,
      cache_creation_input_tokens: 1_000_000,
      cache_creation: { ephemeral_5m_input_tokens: 0, ephemeral_1h_input_tokens: 1_000_000 },
    }),
  ], 'salt', 'fb');
  const ev = evaluate(records[0], { 'anthropic/claude-sonnet-4-5': { inputUncached: 3e-6, output: 15e-6, cacheRead: 3e-7, cacheWrite: 4e-6 } });
  assert(Math.abs(ev.lower - 4.0) < 1e-9);
});
