'use strict';
const { record, fail, percent } = require('../provider-adapter-helpers');
const { instant } = require('../resource-contract');

const SNAPSHOTS = [
  ['premium_interactions', 'premiumInteractions', 'Premium 请求'],
  ['chat', null, 'Chat'],
  ['completions', null, 'Completions'],
];

function resetInstant(raw) {
  const utc = instant(raw.quota_reset_date_utc);
  if (utc) return utc;
  if (typeof raw.quota_reset_date === 'string') {
    const direct = instant(raw.quota_reset_date);
    if (direct) return direct;
    if (/^\d{4}-\d{2}-\d{2}$/.test(raw.quota_reset_date)) return instant(raw.quota_reset_date + 'T00:00:00.000Z');
  }
  return null;
}

function parse(raw) {
  const pools = [];
  let plan = null, incomplete = false;
  const entitlementState = 'unknown', validUntil = null;
  if (typeof raw.copilot_plan === 'string' && raw.copilot_plan.trim()) plan = raw.copilot_plan.trim();
  const snapshots = raw.quota_snapshots ?? raw.quotaSnapshots;
  if (!record(snapshots)) fail();
  const resetsAt = resetInstant(raw);
  for (const [id, camel, label] of SNAPSHOTS) {
    const snap = snapshots[id] ?? (camel ? snapshots[camel] : undefined);
    if (snap == null) continue;
    if (!record(snap)) fail();
    // Plans without an allocation report entitlement=0 and 0% remaining; unlimited quotas have no percent.
    if (snap.entitlement === 0 || snap.unlimited === true) continue;
    const rawRem = snap.percent_remaining ?? snap.percentRemaining;
    const rem = percent(rawRem);
    if (rem === null) fail();
    const usedPercent = Number((100 - rem).toFixed(6));
    pools.push({
      id, label, scope: 'account',
      windows: [{ id: 'window', unit: 'percent', cadence: 'calendar', durationMins: null, usedPercent, remainingMode: 'reported-only', resetsAt }],
      balances: []
    });
  }
  if (!pools.length) throw Error('PROVIDER_QUOTA_UNAVAILABLE');
  return { pools, plan, incomplete, entitlementState, validUntil };
}
module.exports = { parse };
