'use strict';
// Cache-counter spelling precedence. Clients disagree about which key carries the
// cache read/write count, and a key can be present with a zero while another key
// holds the real figure (WorkBuddy writes rawUsage.cache_read_input_tokens: 0 next
// to the true prompt_cache_hit_tokens). Two rules must hold at once:
//   - an unrecorded counter stays unknown (null), never zero;
//   - a counter the source recorded as zero stays zero, never unknown.
const test = require('node:test');
const assert = require('node:assert/strict');
const { normalize, counter } = require('../../src/m1/normalize');
const time = '2026-10-05T12:00:00Z';
const info = { id: 'cache-counter', time, session: 'session' };
const record = (usage, semantics = 'inclusive') => normalize('workbuddy', usage, info, 'salt', semantics);

test('a zero spelling never shadows a later positive spelling', () => {
  // The real WorkBuddy shape: cache_read_input_tokens is always 0, the figure lives in
  // prompt_cache_hit_tokens (and prompt_tokens_details.cached_tokens) with the same value.
  const usage = {
    prompt_tokens: 36096, completion_tokens: 1132, total_tokens: 37228,
    cache_read_input_tokens: 0,
    prompt_cache_hit_tokens: 12736,
    prompt_tokens_details: { cached_tokens: 12736 }
  };
  const r = record(usage);
  assert.equal(r.cacheRead, 12736, 'the positive spelling wins over the zero one');
  assert.equal(r.inputUncached, 36096 - 12736, 'uncached input excludes the cache read');
  assert.equal(r.totalTokens, 37228, 'the reported total is unchanged');
});

test('a recorded zero stays zero when no spelling is positive', () => {
  // 17 rows in real WorkBuddy data look like this: every spelling present, all zero.
  const usage = {
    prompt_tokens: 100, completion_tokens: 20, total_tokens: 120,
    cache_read_input_tokens: 0, prompt_cache_hit_tokens: 0,
    prompt_tokens_details: { cached_tokens: 0 }
  };
  const r = record(usage);
  assert.equal(r.cacheRead, 0, 'a recorded zero is an observation, not an absence');
  assert.equal(r.inputUncached, 100, 'no cache was read, so the whole prompt is uncached');
});

test('an absent counter stays unknown', () => {
  const r = record({ prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 });
  assert.equal(r.cacheRead, null, 'nothing recorded the cache read');
  assert.equal(r.inputUncached, 100, 'uncached input remains the whole prompt');
});

test('an explicit null spelling does not count as a recorded zero', () => {
  const r = record({ prompt_tokens: 100, completion_tokens: 20, total_tokens: 120, cache_read_input_tokens: null });
  assert.equal(r.cacheRead, null);
});

test('cache write follows the same precedence', () => {
  const r = record({ prompt_tokens: 100, completion_tokens: 20, total_tokens: 120, cache_creation_input_tokens: 0, cache_write_tokens: 30 });
  assert.equal(r.cacheWrite, 30);
});

test('counter prefers the first positive value and reports zero only when all are zero', () => {
  assert.equal(counter(0, 5, 9), 5, 'the first positive wins, not the maximum');
  assert.equal(counter(0, 0), 0, 'all present but zero');
  assert.equal(counter(undefined, null), null, 'nothing present');
  assert.equal(counter(7, 0), 7);
  assert.equal(counter(), null);
});
