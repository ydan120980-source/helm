'use strict';
const { record, fail, percent } = require('../provider-adapter-helpers');
const { instant } = require('../resource-contract');

const WINDOWS = {
  five_hour: { id: 'five_hour', label: '5 小时订阅窗口', role: 'primary', cadence: 'rolling', durationMins: 300 },
  weekly: { id: 'weekly', label: '7 天订阅窗口', role: 'secondary', cadence: 'rolling', durationMins: 10080 },
  monthly: { id: 'monthly', label: '月度订阅窗口', role: 'other', cadence: 'calendar', durationMins: null },
};

function parse(raw) {
  const pools = [], windows = [];
  let plan = null, incomplete = false;
  const entitlementState = 'unknown', validUntil = null;
  if (raw.success === false || !record(raw.data) || !Array.isArray(raw.data.limits) || raw.data.limits.length > 100) fail();
  if (typeof raw.data.plan === 'string' && raw.data.plan.trim()) plan = raw.data.plan.trim();
  const seen = new Set();
  for (const limit of raw.data.limits) {
    if (!record(limit) || typeof limit.type !== 'string') fail();
    const spec = Object.hasOwn(WINDOWS, limit.type) ? WINDOWS[limit.type] : null;
    if (!spec) { incomplete = true; continue; }
    if (seen.has(spec.id)) continue;
    seen.add(spec.id);
    const usedPercent = percent(limit.percentUsed);
    if (usedPercent === null) fail();
    let resetsAt = null;
    if (limit.resetsAt !== undefined && limit.resetsAt !== null) {
      resetsAt = instant(limit.resetsAt);
      if (!resetsAt) fail();
    }
    windows.push({
      id: spec.id, label: spec.label, unit: 'percent', role: spec.role,
      cadence: spec.cadence, durationMins: spec.durationMins, usedPercent,
      remainingMode: 'reported-only', resetsAt
    });
  }
  if (!windows.length) throw Error('PROVIDER_QUOTA_UNAVAILABLE');
  if (windows.length < 3) incomplete = true;
  pools.push({ id: 'cline-pass', label: 'Cline Pass', scope: 'account', windows, balances: [] });
  return { pools, plan, incomplete, entitlementState, validUntil };
}
module.exports = { parse };
