'use strict';
// Claude Code writes synthetic error, refusal and interrupt records with null speed and zero
// tokens, and can also emit real answers whose top-level counters stay at zero while the
// counts sit in usage.iterations[]. Synthetic rows must be dropped before consuming the turn
// anchor; iteration-backed rows must survive with their full token counts.
const test = require('node:test');
const assert = require('node:assert/strict');
const { parseObjects } = require('../../src/m1/sources');

const row = (type, ts, message) => ({ type, sessionId: 'sess-claude', timestamp: ts, ...(message ? { message } : {}) });

test('synthetic model and null-speed rows are dropped before consuming the turn anchor', () => {
  const objects = [
    row('user', '2026-10-05T12:00:00.000Z'),
    row('assistant', '2026-10-05T12:00:02.000Z', {
      id: 'syn-1', model: '<synthetic>',
      usage: { input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, speed: null },
    }),
    row('assistant', '2026-10-05T12:00:04.000Z', {
      id: 'syn-2', model: 'claude-opus-5-5',
      usage: { input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, speed: null },
    }),
    row('assistant', '2026-10-05T12:00:08.000Z', {
      id: 'real-1', model: 'claude-opus-5-5',
      usage: { input_tokens: 10, output_tokens: 20, cache_read_input_tokens: 30, cache_creation_input_tokens: 5, speed: 'standard' },
    }),
  ];
  const records = parseObjects('claude', objects, 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].model, 'claude-opus-5-5');
  assert.equal(records[0].durationMs, 8000, 'synthetic rows must not steal the user anchor');
});

test('all-zero assistant row without iterations is dropped even with standard speed', () => {
  const objects = [
    row('user', '2026-10-05T12:00:00.000Z'),
    row('assistant', '2026-10-05T12:00:01.000Z', {
      id: 'zero-1', model: 'claude-opus-5-5',
      usage: { input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, speed: 'standard' },
    }),
    row('assistant', '2026-10-05T12:00:05.000Z', {
      id: 'real-1', model: 'claude-opus-5-5',
      usage: { input_tokens: 10, output_tokens: 5, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, speed: 'standard' },
    }),
  ];
  const records = parseObjects('claude', objects, 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].durationMs, 5000);
});

test('zero top-level counters fall back to summed iterations including nested cache_creation', () => {
  const objects = [
    row('user', '2026-10-05T12:00:00.000Z'),
    row('assistant', '2026-10-05T12:00:06.000Z', {
      id: 'iter-1', model: 'claude-opus-5-5',
      usage: {
        input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0, cache_creation_input_tokens: 0, speed: 'standard',
        iterations: [
          { type: 'message', input_tokens: 2, output_tokens: 300, cache_read_input_tokens: 1000, cache_creation: { ephemeral_5m_input_tokens: 10, ephemeral_1h_input_tokens: 90 } },
          { type: 'message', input_tokens: 3, output_tokens: 442, cache_read_input_tokens: 2000, cache_creation_input_tokens: 50 },
        ],
      },
    }),
  ];
  const records = parseObjects('claude', objects, 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].inputUncached, 5);
  assert.equal(records[0].output, 742);
  assert.equal(records[0].cacheRead, 3000);
  assert.equal(records[0].cacheWrite, 150);
  assert.equal(records[0].totalTokens, 3897);
  assert.equal(records[0].durationMs, 6000);
});

test('non-zero top-level usage takes precedence over iterations', () => {
  const objects = [
    row('assistant', '2026-10-05T12:00:06.000Z', {
      id: 'top-1', model: 'claude-opus-5-5',
      usage: {
        input_tokens: 10, output_tokens: 20, cache_read_input_tokens: 30, cache_creation_input_tokens: 40, speed: 'standard',
        iterations: [{ type: 'message', input_tokens: 999, output_tokens: 999, cache_read_input_tokens: 999, cache_creation_input_tokens: 999 }],
      },
    }),
  ];
  const records = parseObjects('claude', objects, 'salt', 'fb');
  assert.equal(records.length, 1);
  assert.equal(records[0].totalTokens, 100);
});
