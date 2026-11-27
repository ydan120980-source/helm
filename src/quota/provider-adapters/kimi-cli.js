'use strict';
const { record, fail } = require('../provider-adapter-helpers');
const { instant } = require('../resource-contract');

function num(value) {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value === 'string' && value.trim()) {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

function resetIso(value) {
  const raw = typeof value === 'number' ? String(value) : typeof value === 'string' ? value.trim() : null;
  if (!raw) return null;
  if (/^\d+(?:\.\d+)?$/.test(raw)) {
    const parsed = Number(raw);
    if (!Number.isFinite(parsed) || parsed <= 0) return null;
    const ms = parsed < 1e11 ? parsed * 1000 : parsed;
    return ms <= 8640000000000000 ? new Date(ms).toISOString() : null;
  }
  return instant(raw);
}

function windowSize(duration, timeUnit) {
  let value = num(duration);
  if (value === null || typeof timeUnit !== 'string' || !timeUnit) return { label: '限额窗口', durationMins: null, cadence: 'rolling' };
  let unit = timeUnit.toLowerCase().replace(/^time_unit_/, '').replace(/s$/, '');
  if (unit === 'minute' && value >= 60 && value % 60 === 0) { value /= 60; unit = 'hour'; }
  const count = Math.trunc(value);
  if (unit === 'minute') return { label: count === 1 ? '每分钟窗口' : `${count} 分钟窗口`, durationMins: count > 0 ? count : null, cadence: 'rolling' };
  if (unit === 'hour') return { label: count === 1 ? '每小时窗口' : `${count} 小时窗口`, durationMins: count > 0 ? count * 60 : null, cadence: 'rolling' };
  if (unit === 'day') return { label: count === 1 ? '每日窗口' : count === 7 ? '每周订阅窗口' : `${count} 天窗口`, durationMins: count > 0 ? count * 1440 : null, cadence: 'rolling' };
  if (unit === 'week') return { label: count === 1 ? '每周订阅窗口' : `${count} 周窗口`, durationMins: count > 0 ? count * 10080 : null, cadence: 'rolling' };
  if (unit === 'month') return { label: count === 1 ? '月度窗口' : `${count} 月窗口`, durationMins: null, cadence: 'calendar' };
  return { label: `${count} ${unit}`, durationMins: null, cadence: 'unknown' };
}

function parseWindow(id, label, detail, durationMins, cadence) {
  if (!record(detail)) return null;
  const limit = num(detail.limit);
  if (limit === null || limit <= 0) return null;
  const remaining = num(detail.remaining);
  const used = num(detail.used) ?? Math.max(0, limit - (remaining ?? limit));
  const usedPercent = Math.min(100, Math.max(0, Number((used / limit * 100).toFixed(6))));
  const resetsAt = resetIso(detail.resetTime ?? detail.resetAt ?? detail.reset_time ?? detail.reset_at);
  return {
    id, label, scope: 'account',
    windows: [{ id: 'window', label, unit: 'percent', cadence, durationMins, usedPercent, remainingMode: 'reported-only', resetsAt }],
    balances: []
  };
}

function parse(raw) {
  const pools = [];
  let plan = null;
  const incomplete = true, entitlementState = 'unknown', validUntil = null;
  if (typeof raw.membership?.level === 'string' && raw.membership.level.trim()) {
    plan = raw.membership.level.trim().replace(/^LEVEL_/i, '').replace(/_/g, ' ').toLowerCase().replace(/(^|\s)\w/g, m => m.toUpperCase());
  }
  const primary = parseWindow('weekly', '每周订阅窗口', raw.usage, 10080, 'rolling');
  if (primary) pools.push(primary);
  if (Array.isArray(raw.limits)) {
    if (raw.limits.length > 100) fail();
    for (const [index, entry] of raw.limits.entries()) {
      if (!record(entry)) continue;
      const size = windowSize(entry.window?.duration, entry.window?.timeUnit);
      const pool = parseWindow('limit-' + index, size.label, entry.detail, size.durationMins, size.cadence);
      if (pool) pools.push(pool);
    }
  }
  if (!pools.length) throw Error('PROVIDER_QUOTA_UNAVAILABLE');
  return { pools, plan, incomplete, entitlementState, validUntil };
}
module.exports = { parse };
