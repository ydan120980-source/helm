'use strict';
const { record, fail, percent } = require('../provider-adapter-helpers');

function parse(raw) {
  const pools = []; let plan, incomplete = false, entitlementState = 'unknown', validUntil = null;
  if (raw.code === 401) throw Error('PROVIDER_AUTH_REQUIRED');
  if (raw.code === 403) throw Error('PROVIDER_ACCESS_DENIED');
  if (raw.success === false || raw.code !== undefined && raw.code !== 200 && raw.code !== 0 || !record(raw.data) || !Array.isArray(raw.data.limits) || raw.data.limits.length > 100) fail();
  plan = typeof raw.data.planName === 'string' ? raw.data.planName : typeof raw.data.level === 'string' ? raw.data.level : null;
  const structured = new Map();
  for (const [index, meter] of raw.data.limits.entries()) {
    if (!record(meter)) fail();
    if (!['TOKENS_LIMIT', 'CREDIT_LIMIT', 'TIME_LIMIT'].includes(meter.type)) { incomplete = true; continue; }
    if (percent(meter.percentage) === null) fail();
    const resetsAt = typeof meter.nextResetTime === 'number' && Number.isSafeInteger(meter.nextResetTime) && meter.nextResetTime > 0 && meter.nextResetTime <= 8640000000000000 ? new Date(meter.nextResetTime).toISOString() : null;
    if (meter.unit != null || meter.number != null) {
      const slot = meter.unit === 3 && meter.number === 5 ? { id: 'five_hour', label: '5 小时订阅窗口', durationMins: 300 } : meter.unit === 6 && meter.number === 1 ? { id: 'weekly', label: '7 天订阅窗口', durationMins: 10080 } : null;
      if (!slot) { incomplete = true; continue; }
      const existing = structured.get(slot.id);
      if (!existing || meter.type === 'CREDIT_LIMIT' && existing.type !== 'CREDIT_LIMIT') {
        structured.set(slot.id, { type: meter.type, pool: { id: slot.id, label: slot.label, scope: 'account', windows: [{ id: 'window', label: meter.type, unit: 'percent', durationMins: slot.durationMins, usedPercent: meter.percentage, resetsAt }], balances: [] } });
      }
      continue;
    }
    pools.push({ id: 'limit-' + index, label: meter.type, scope: 'account', windows: [{ id: 'window', label: meter.type, unit: 'percent', usedPercent: meter.percentage, resetsAt }], balances: [] });
  }
  for (const entry of structured.values()) pools.push(entry.pool);
  return { pools, plan, incomplete, entitlementState, validUntil };
}
module.exports = { parse };
