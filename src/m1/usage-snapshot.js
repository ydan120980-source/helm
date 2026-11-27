'use strict';
const FIELDS = ['inputUncached','output','cacheRead','cacheWrite','reasoning'];
const CONFLICT = 'SOURCE_USAGE_CONFLICT', REGRESSION = 'SOURCE_USAGE_REGRESSION';
const rank = record => (record.measurementQuality || record.quality) === 'measured' ? 2 : (record.measurementQuality || record.quality) === 'partial' ? 1 : 0;
const valid = record => rank(record) > 0;
// a keeps every bucket b knows and adds a bucket or known model/provider metadata.
function informs(a, b) {
  const keeps = FIELDS.every(field => !Number.isFinite(b[field]) || Number.isFinite(a[field]));
  const fills = FIELDS.some(field => !Number.isFinite(b[field]) && Number.isFinite(a[field]));
  const metadata = b.model === 'unknown' && a.model !== 'unknown' || b.provider === 'unknown' && a.provider !== 'unknown';
  return keeps && (fills || metadata);
}
const canonical = record => JSON.stringify([record.timestamp,record.model,record.provider,...FIELDS.map(field => record[field])]);
const TIER_RANK = { standard: 4, ultrafast: 3, fast: 2, flex: 1 };
function mergeServiceTier(a, b) {
  const ra = TIER_RANK[a] || 0, rb = TIER_RANK[b] || 0;
  return ra >= rb ? (ra ? a : null) : b;
}
// Select one complete observation. Missing fields may improve, but conflicting
// observations are never combined into a fabricated set of bucket maxima.
// Every merge point folds with this function, so the choice is order-independent:
// valid evidence beats invalid, then the larger total wins (a later snapshot;
// partial totals are lower bounds), then quality and information at equal totals.
function mergeMissingMeta(winner, loser) {
  const winDur = Number.isFinite(winner.durationMs) ? winner.durationMs : null;
  const loseDur = Number.isFinite(loser.durationMs) ? loser.durationMs : null;
  const effDur = winDur ?? loseDur;
  const needDur = winDur === null && loseDur !== null;
  const winFt = Number.isFinite(winner.firstTokenMs) ? winner.firstTokenMs : null;
  const loseFtRaw = Number.isFinite(loser.firstTokenMs) ? loser.firstTokenMs : null;
  const loseFt = loseFtRaw !== null && (effDur === null || loseFtRaw <= effDur) ? loseFtRaw : null;
  const needFt = winFt === null && loseFt !== null;
  const winReq = Number.isFinite(winner.requestInputTokens) ? winner.requestInputTokens : null;
  const loseReq = Number.isFinite(loser.requestInputTokens) ? loser.requestInputTokens : null;
  const needReq = winReq === null && loseReq !== null;
  const win1h = Number.isSafeInteger(winner.cacheWrite1h) ? winner.cacheWrite1h : null;
  const lose1h = Number.isSafeInteger(loser.cacheWrite1h) && loser.cacheWrite1h > 0 && loser.cacheWrite1h <= (winner.cacheWrite ?? 0) ? loser.cacheWrite1h : null;
  const need1h = win1h === null && lose1h !== null;
  const mergedTier = mergeServiceTier(winner.serviceTier, loser.serviceTier);
  const needTier = mergedTier !== null && mergedTier !== (winner.serviceTier ?? null);
  if (!needDur && !needFt && !needReq && !need1h && !needTier) return winner;
  return {
    ...winner,
    ...(needDur ? { durationMs: loser.durationMs } : {}),
    ...(needFt ? { firstTokenMs: loser.firstTokenMs } : {}),
    ...(needReq ? { requestInputTokens: loser.requestInputTokens } : {}),
    ...(need1h ? { cacheWrite1h: lose1h } : {}),
    ...(needTier ? { serviceTier: mergedTier } : {})
  };
}
function selectUsageSnapshot(previous, incoming) {
  if (!previous) return {record:incoming, issue:incoming.usageConflict ? CONFLICT : null};
  const order = Number(valid(incoming)) - Number(valid(previous)) || incoming.totalTokens - previous.totalTokens;
  if (order < 0) return {record:mergeMissingMeta(previous, incoming), issue:incoming.totalTokens < previous.totalTokens ? REGRESSION : previous.usageConflict ? CONFLICT : null};
  if (order > 0) return {record:mergeMissingMeta(incoming, previous), issue:incoming.usageConflict ? CONFLICT : null};
  // A routine scan repeatedly sees the same facts. The equal canonical
  // snapshot would keep the previous object without serializing either side.
  if (!previous.usageConflict && !incoming.usageConflict && rank(incoming) === rank(previous) &&
      incoming.timestamp === previous.timestamp && incoming.model === previous.model && incoming.provider === previous.provider &&
      FIELDS.every(field => incoming[field] === previous[field])) {
    const pDur = Number.isFinite(previous.durationMs) ? previous.durationMs : null;
    const iDur = Number.isFinite(incoming.durationMs) ? incoming.durationMs : null;
    const maxDur = pDur !== null && iDur !== null ? Math.max(pDur, iDur) : (pDur ?? iDur);
    const pFtRaw = Number.isFinite(previous.firstTokenMs) ? previous.firstTokenMs : null;
    const pFt = pFtRaw !== null && (maxDur === null || pFtRaw <= maxDur) ? pFtRaw : null;
    const iFtRaw = Number.isFinite(incoming.firstTokenMs) ? incoming.firstTokenMs : null;
    const iFt = iFtRaw !== null && (maxDur === null || iFtRaw <= maxDur) ? iFtRaw : null;
    const maxFt = pFt !== null && iFt !== null ? Math.max(pFt, iFt) : (pFt ?? iFt);
    const pReq = Number.isFinite(previous.requestInputTokens) ? previous.requestInputTokens : null;
    const iReq = Number.isFinite(incoming.requestInputTokens) ? incoming.requestInputTokens : null;
    const maxReq = pReq !== null && iReq !== null ? Math.max(pReq, iReq) : (pReq ?? iReq);
    const effCw = previous.cacheWrite ?? 0;
    const p1h = Number.isSafeInteger(previous.cacheWrite1h) && previous.cacheWrite1h > 0 && previous.cacheWrite1h <= effCw ? previous.cacheWrite1h : null;
    const i1h = Number.isSafeInteger(incoming.cacheWrite1h) && incoming.cacheWrite1h > 0 && incoming.cacheWrite1h <= effCw ? incoming.cacheWrite1h : null;
    const max1h = p1h !== null && i1h !== null ? Math.max(p1h, i1h) : (p1h ?? i1h);
    const mergedTier = mergeServiceTier(previous.serviceTier, incoming.serviceTier);
    const changed = maxDur !== pDur || maxFt !== pFtRaw || maxReq !== pReq || (max1h !== null && max1h !== (previous.cacheWrite1h ?? null)) || (mergedTier !== null && mergedTier !== (previous.serviceTier ?? null));
    if (changed) {
      const next = {
        ...previous,
        ...(maxDur !== pDur ? { durationMs: maxDur } : {}),
        ...(maxReq !== pReq ? { requestInputTokens: maxReq } : {}),
        ...(max1h !== null && max1h !== (previous.cacheWrite1h ?? null) ? { cacheWrite1h: max1h } : {}),
        ...(mergedTier !== null && mergedTier !== (previous.serviceTier ?? null) ? { serviceTier: mergedTier } : {})
      };
      if (maxFt !== pFtRaw) {
        if (maxFt !== null) next.firstTokenMs = maxFt;
        else delete next.firstTokenMs;
      }
      return { record: next, issue: null };
    }
    return { record: previous, issue: null };
  }
  const conflict = rank(previous) > 0 && rank(incoming) > 0 && FIELDS.some(field => Number.isFinite(previous[field]) && Number.isFinite(incoming[field]) && previous[field] !== incoming[field]);
  if (conflict || previous.usageConflict || incoming.usageConflict) {
    const base = rank(incoming) > rank(previous) ? incoming : previous;
    return {record:base.usageConflict && base.quality === 'usage-conflict' ? base : {...base,usageConflict:true,measurementQuality:base.measurementQuality || base.quality,quality:'usage-conflict'},issue:CONFLICT};
  }
  if (rank(incoming) !== rank(previous)) return {record:rank(incoming) > rank(previous) ? incoming : previous, issue:null};
  const better = informs(incoming,previous), worse = informs(previous,incoming);
  if (better !== worse) return {record:better ? incoming : previous, issue:null};
  return {record:canonical(incoming) < canonical(previous) ? incoming : previous, issue:null};
}
function keepIdentity(owner, snapshot) {
  return {...snapshot,id:owner.id,agent:owner.agent,entry:owner.entry,sessionKey:owner.sessionKey};
}
module.exports = {selectUsageSnapshot, keepIdentity};
