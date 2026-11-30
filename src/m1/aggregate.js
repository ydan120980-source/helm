'use strict';
// One aggregate row: tokens add up, a field stays null once any record lacks it,
// and cost counts priced records only.
//
// Two rates, never one. "decode" is the time spent actually streaming the answer, so it
// only counts a record whose first-token time is known (duration minus that first token).
// "e2e" is the whole turn, first token included, and counts every record with a duration.
// Mixing the two numerators — subtracting the first token where it exists and using the
// full duration where it does not — makes Agents incomparable: a client that never
// records a first-token time would report its end-to-end rate as if it were streaming
// speed. Keep them apart so each rate is honest on its own and can be compared.
const PERF_FIELDS = ['durationMs', 'durationRecords', 'firstTokenMs', 'firstTokenRecords', 'decodeMs', 'decodeRecords', 'e2eMs', 'e2eRecords', 'decodeOutputTokens', 'e2eOutputTokens'];
function addPerf(perf, record) {
  const dur = record?.durationMs;
  if (!Number.isSafeInteger(dur) || dur < 1 || dur > 3_600_000) return;
  perf.durationMs = (perf.durationMs || 0) + dur;
  perf.durationRecords = (perf.durationRecords || 0) + 1;
  const ft = Number.isSafeInteger(record.firstTokenMs) && record.firstTokenMs >= 1 && record.firstTokenMs <= dur ? record.firstTokenMs : null;
  if (ft !== null) {
    perf.firstTokenMs = (perf.firstTokenMs || 0) + ft;
    perf.firstTokenRecords = (perf.firstTokenRecords || 0) + 1;
  }
  if (record.usageConflict || !Number.isFinite(record.output) || record.output < 100) return;
  const out = record.output;
  // End-to-end (primary): full turn including TTFT and reasoning tokens (>= 100 output tokens, >= 1s duration).
  if (dur >= 1000) {
    perf.e2eMs = (perf.e2eMs || 0) + dur;
    perf.e2eRecords = (perf.e2eRecords || 0) + 1;
    perf.e2eOutputTokens = (perf.e2eOutputTokens || 0) + out;
  }
  // Streaming (secondary): records with first-token timing and >= 1s decode span
  // (symmetric with e2e to filter sub-second tool-call bursts that skew decode speed).
  if (ft === null || dur - ft < 1000) return;
  perf.decodeMs = (perf.decodeMs || 0) + (dur - ft);
  perf.decodeRecords = (perf.decodeRecords || 0) + 1;
  perf.decodeOutputTokens = (perf.decodeOutputTokens || 0) + out;
}
function mergePerf(target, source) {
  if (!source || typeof source !== 'object') return;
  for (const key of PERF_FIELDS) {
    const val = source[key];
    if (Number.isFinite(val) && val > 0) target[key] = (target[key] || 0) + val;
  }
}
function add(map, key, base, record, estimate) {
  let row = map.get(key);
  if (!row) {
    row = { ...base, agent: record.agent, entry: record.entry, provider: record.provider, model: record.model, totalTokens: 0, inputUncached: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0, records: 0, pricedRecords: 0, pricedTokens: 0, estimatedCostUsd: 0, estimatedCostUpperUsd: 0, boundedTokens: 0, pricingReasons: {}, unpricedTokens: {}, incompleteTokens: {}, knownUsage: {}, knownRecords: {}, perf: {}, partialRecords: 0, costParts: { inputUncached: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, cacheSavingsUsd: 0 };
    map.set(key, row);
  }
  row.totalTokens += record.totalTokens; row.records++;
  if (record.quality !== 'measured' || record.usageConflict) row.partialRecords++;
  for (const field of ['inputUncached', 'output', 'cacheRead', 'cacheWrite', 'reasoning']) row[field] = row[field] === null || record[field] === null || record.usageConflict ? null : row[field] + record[field];
  for (const field of ['inputUncached', 'output', 'cacheRead', 'cacheWrite', 'reasoning', 'outputPlain']) {
    const count = field === 'outputPlain' ? record.output !== null && record.reasoning !== null && record.reasoning <= record.output ? record.output - record.reasoning : null : record[field];
    if (!record.usageConflict && Number.isFinite(count)) { row.knownUsage[field] = (row.knownUsage[field] || 0) + count; row.knownRecords[field] = (row.knownRecords[field] || 0) + 1; }
  }
  row.pricingReasons[estimate.reason] = (row.pricingReasons[estimate.reason] || 0) + 1;
  // Unpriced tokens by reason, and incomplete usage by its cause, so the pricing panel can
  // name the model and the missing field instead of one unexplained remainder.
  if (estimate.lower === null) {
    row.unpricedTokens[estimate.reason] = (row.unpricedTokens[estimate.reason] || 0) + record.totalTokens;
    if (estimate.cause) row.incompleteTokens[estimate.cause] = (row.incompleteTokens[estimate.cause] || 0) + record.totalTokens;
  }
  if (estimate.lower !== null) {
    row.estimatedCostUsd += estimate.lower; row.estimatedCostUpperUsd += estimate.upper; row.pricedRecords++; row.pricedTokens += record.totalTokens; if (estimate.upper > estimate.lower || estimate.lowerBound) row.boundedTokens += record.totalTokens;
    for (const field of Object.keys(row.costParts)) row.costParts[field] += estimate.parts[field]; row.cacheSavingsUsd += estimate.savings;
  }
  addPerf(row.perf, record);
}
module.exports = {add, addPerf, mergePerf, PERF_FIELDS};
