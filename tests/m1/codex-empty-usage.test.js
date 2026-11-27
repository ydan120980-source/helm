'use strict';
// Codex emits estimate token_count snapshots whose five token buckets are all zero
// while total_tokens carries an earlier cumulative figure. Those snapshots are empty
// observations (CodexRawUsage::is_empty in ccusage) and must be dropped rather than
// recorded as zero-token total-mismatch rows or turned into fake reported totals.
const test = require('node:test');
const assert = require('node:assert/strict');
const { parseObjects } = require('../../src/m1/sources');

const time = '2026-10-05T12:00:00Z';
const tc = (ts, total, last) => ({
  type: 'event_msg', timestamp: ts,
  payload: { type: 'token_count', info: { total_token_usage: { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: total }, last_token_usage: last } },
});

test('all-zero Codex token_count snapshot with positive total_tokens is dropped', () => {
  const objects = [
    { type: 'session_meta', timestamp: time, payload: { id: 'sess-codex', model_provider: 'openai' } },
    { type: 'turn_context', timestamp: '2026-10-05T12:00:00.000Z', payload: { model: 'gpt-5.5' } },
    tc('2026-10-05T12:00:01.000Z', 5416, { input_tokens: 0, cached_input_tokens: 0, cache_write_input_tokens: 0, output_tokens: 0, reasoning_output_tokens: 0, total_tokens: 5416 }),
    tc('2026-10-05T12:00:05.000Z', 5536, { input_tokens: 100, cached_input_tokens: 0, output_tokens: 20, total_tokens: 120 }),
  ];
  const records = parseObjects('codex', objects, 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].totalTokens, 120);
  assert.equal(records[0].quality, 'measured');
  assert.equal(records[0].durationMs, 5000, 'empty snapshot must not consume the turn start anchor');
});

test('all-zero token_usage_record is dropped', () => {
  const objects = [
    { type: 'session_meta', timestamp: time, payload: { id: 'sess-tur', model_provider: 'openai' } },
    { type: 'token_usage_record', timestamp: time, payload: { model: 'gpt-5.5', response_id: 'r1', usage: { input_tokens: 0, cached_input_tokens: 0, cache_write_input_tokens: 0, output_tokens: 0, reasoning_output_tokens: 0, total_tokens: 999 } } },
  ];
  const records = parseObjects('codex', objects, 'salt', 'fb');
  assert.equal(records.length, 0);
});
