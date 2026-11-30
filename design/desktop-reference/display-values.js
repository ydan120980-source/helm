'use strict';
// Display only: preserve the lower estimate, its upper bound and unknown values.
((root, factory) => {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else root.displayValues = factory();
})(typeof window === 'undefined' ? globalThis : window, () => {
  const usdFormat = new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  // The locale/options are fixed. Reuse ICU's formatter across model rows,
  // preserving the old non-number behaviour (including null/undefined errors).
  const usd = value => '$' + (typeof value === 'number' ? usdFormat.format(value) : value.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }));
  function cost(lower, upper = lower, coverage = 1) {
    if (!Number.isFinite(lower)) return { text: '未定价', lower: null, upper: null, partial: true };
    const bound = Number.isFinite(upper) ? Math.max(lower, upper) : lower;
    const partial = bound > lower + .000001 || coverage === null || coverage < .999999;
    return { text: usd(lower) + (partial ? '+' : ''), lower, upper: bound, partial };
  }
  function reset(date, now = Date.now()) {
    const timestamp = Date.parse(date);
    if (!Number.isFinite(timestamp)) return '重置未知';
    const mins = Math.ceil((timestamp - now) / 60000);
    if (mins <= 0) return '待刷新';
    if (mins < 60) return mins + ' 分钟后';
    if (mins < 1440) return Math.floor(mins / 60) + ' 小时' + (mins % 60 ? ' ' + mins % 60 + ' 分钟' : '') + '后';
    const time = new Date(timestamp).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false });
    return Math.floor(mins / 1440) + ' 天后 ' + time;
  }
  const PERF_FIELDS = Object.freeze(['durationMs', 'durationRecords', 'firstTokenMs', 'firstTokenRecords', 'decodeMs', 'decodeRecords', 'e2eMs', 'e2eRecords', 'decodeOutputTokens', 'e2eOutputTokens']);
  function mergePerf(rows) {
    const out = {};
    for (const row of rows || []) {
      const src = row?.perf;
      if (!src || typeof src !== 'object') continue;
      for (const k of PERF_FIELDS) {
        const v = src[k];
        if (Number.isFinite(v) && v > 0) out[k] = (out[k] || 0) + v;
      }
    }
    return out;
  }
  // Two rates, never blended. Primary is "e2e" (whole turn including TTFT and reasoning tokens),
  // matching industry benchmarks (Artificial Analysis / OpenRouter) so every timed Agent uses one
  // comparable ruler; "decode" (streaming span excluding TTFT) stays available as a secondary rate.
  const pos = v => Number.isFinite(v) && v > 0;
  function formatTps(r) {
    if (!pos(r)) return null;
    if (r >= 1) return '≈ ' + Math.round(r).toLocaleString('en-US') + ' tok/s';
    if (r >= 0.1) return '≈ ' + r.toFixed(1) + ' tok/s';
    return '< 0.1 tok/s';
  }
  function formatPerf(perf) {
    if (!perf || typeof perf !== 'object') return null;
    const decodeRate = pos(perf.decodeOutputTokens) && pos(perf.decodeMs) ? perf.decodeOutputTokens / (perf.decodeMs / 1000) : null;
    const e2eRate = pos(perf.e2eOutputTokens) && pos(perf.e2eMs) ? perf.e2eOutputTokens / (perf.e2eMs / 1000) : null;
    const rate = e2eRate !== null ? e2eRate : decodeRate;
    const speed = formatTps(rate);
    const speedKind = e2eRate !== null ? 'e2e' : decodeRate !== null ? 'decode' : null;
    const decodeSpeed = formatTps(decodeRate);
    const e2eSpeed = formatTps(e2eRate);
    const fmtMs = ms => ms < 1000 ? Math.round(ms) + 'ms' : (ms / 1000).toFixed(1) + 's';
    const ttftMs = pos(perf.firstTokenMs) && pos(perf.firstTokenRecords) ? perf.firstTokenMs / perf.firstTokenRecords : null;
    const durationMs = pos(perf.durationMs) && pos(perf.durationRecords) ? perf.durationMs / perf.durationRecords : null;
    const ttft = ttftMs === null ? null : fmtMs(ttftMs);
    const duration = durationMs === null ? null : fmtMs(durationMs);
    if (speed === null && ttft === null && duration === null) return null;
    const decodeRecords = pos(perf.decodeRecords) ? perf.decodeRecords : 0;
    const e2eRecords = pos(perf.e2eRecords) ? perf.e2eRecords : 0;
    const firstTokenRecords = pos(perf.firstTokenRecords) ? perf.firstTokenRecords : 0;
    const durationRecords = pos(perf.durationRecords) ? perf.durationRecords : 0;
    return { speed, speedKind, decodeSpeed, e2eSpeed, ttft, duration, rate, decodeRate, e2eRate, ttftMs, durationMs, decodeRecords, e2eRecords, firstTokenRecords, durationRecords };
  }
  return { usd, cost, reset, PERF_FIELDS, mergePerf, formatPerf, formatTps };
});
