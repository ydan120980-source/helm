'use strict';
// DeepSeek Harness compaction summaries are real spend, not bookkeeping. A summary's
// tokens belong to the compaction itself: they do not overlap the loop steps around it,
// they never open a turn, and their identity must not collide with the step that
// triggered the compaction.
const test = require('node:test');
const assert = require('node:assert/strict');
const {deepseek} = require('../../src/m1/extended-sources');
const time = '2026-10-05T12:00:00Z';
const SENTINEL = 'M1_PRIVATE_SENTINEL_BODY_EMAIL_SECRET';
const header = {type: 'session', version: 4, id: 'session-cmp', isSeeded: false, createdAt: Date.parse(time), cwd: '/workspace'};
const message = (seq, turn, step, usage) => ({
  type: 'assistant/message', seq, time,
  data: {turn, step, message: {role: 'assistant', content: SENTINEL, source: {model: 'deepseek-v4-pro', provider: 'deepseek'}}, usage},
});
const summary = (seq, usage, extra = {}) => ({
  type: 'compaction/summary', seq, time, data: {usage, ...extra},
});
const run = events => deepseek([header, ...events], 'salt', 'session.v4.jsonl');
const totals = records => records.reduce((sum, r) => sum + r.totalTokens, 0);
const usage = (input, output, cacheRead = 0) => ({inputTokens: input, outputTokens: output, cacheReadTokens: cacheRead, totalTokens: input + output + cacheRead});

test('a compaction summary counts as its own usage', () => {
  const records = run([summary(0, usage(35058, 4042))]);
  assert.equal(records.length, 1, 'the summary produced a record');
  assert.equal(records[0].totalTokens, 39100);
  assert.equal(records[0].inputUncached, 35058);
  assert.equal(records[0].output, 4042);
});

test('a summary adds to the loop steps rather than replacing them', () => {
  const records = run([message(0, 1, 1, usage(100, 20)), summary(1, usage(35058, 4042)), message(2, 1, 2, usage(50, 10))]);
  assert.equal(records.length, 3, 'both steps and the summary are counted');
  assert.equal(totals(records), 120 + 39100 + 60);
});

test('a summary is never folded onto the step that shares its coordinates', () => {
  // The compaction is triggered by a step; both carry the same turn/step implicitly. Without
  // a separate identity the second would overwrite the first and the spend would vanish.
  const records = run([
    {type: 'step/start', seq: 0, time, data: {turn: 1, step: 1}},
    message(1, 1, 1, usage(100, 20)),
    summary(2, usage(35058, 4042), {turn: 1, step: 1}),
  ]);
  assert.equal(records.length, 2, 'the step and the summary stay distinct records');
  assert.equal(totals(records), 120 + 39100);
});

test('two summaries in one turn keep separate identities', () => {
  const records = run([summary(0, usage(1000, 100)), summary(1, usage(2000, 200))]);
  assert.equal(records.length, 2);
  assert.equal(totals(records), 1100 + 2200);
});

test('a summary without a compaction id still gets a stable identity from its sequence', () => {
  const records = run([summary(0, usage(1000, 100)), summary(1, usage(2000, 200))]);
  assert.notEqual(records[0].id, records[1].id, 'sequence keeps them apart when no id exists');
});

test('a summary with no usage is not invented into a record', () => {
  const records = run([{type: 'compaction/summary', seq: 1, time, data: {}}]);
  assert.equal(records.length, 0, 'bookkeeping-only summaries contribute nothing');
});

test('summaries inherit the recorded route when they carry none', () => {
  const records = deepseek([header,
    {type: 'request/context', seq: 0, time, data: {model: 'deepseek-v4-pro', provider: 'deepseek'}},
    summary(1, usage(1000, 100)),
  ], 'salt', 'session.v4.jsonl');
  assert.equal(records[0].model, 'deepseek-v4-pro');
  assert.equal(records[0].provider, 'deepseek');
});
