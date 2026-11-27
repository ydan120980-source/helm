'use strict';
const { record, fail, amount } = require('../provider-adapter-helpers');

function parse(raw) {
  if (!record(raw)) fail();
  const pools = [];
  if (raw.balance !== undefined && raw.balance !== null) {
    const normalizedInput = typeof raw.balance === 'number'
      ? (Number.isFinite(raw.balance) && raw.balance >= 0 && raw.balance < 1e21
        ? (Number.isSafeInteger(raw.balance) ? raw.balance : raw.balance.toFixed(6))
        : null)
      : raw.balance;
    const remaining = amount(normalizedInput);
    if (remaining === null) fail();
    const currency = typeof raw.currency === 'string' && /^[A-Z]{3}$/.test(raw.currency) ? raw.currency : 'USD';
    pools.push({
      id: 'kilo-credits',
      label: 'Kilo 预付积分余额',
      scope: typeof raw.organizationId === 'string' && raw.organizationId.trim() ? 'workspace' : 'account',
      windows: [],
      balances: [{
        id: 'balance',
        label: '可用余额',
        kind: 'purchased',
        unit: 'currency',
        currency,
        remaining,
        availability: Number(remaining) > 0 ? 'available' : 'unavailable',
      }],
    });
  }
  if (Array.isArray(raw.windows)) {
    const windows = [];
    for (const row of raw.windows) {
      if (!record(row) || typeof row.id !== 'string' || !row.id.trim()) continue;
      const rem = typeof row.remainingPercent === 'number' && Number.isFinite(row.remainingPercent) && row.remainingPercent >= 0 && row.remainingPercent <= 100
        ? row.remainingPercent : null;
      if (rem === null) continue;
      let durationMins = null;
      if (record(row.period) && Number.isSafeInteger(row.period.value) && row.period.value > 0) {
        const mult = row.period.unit === 'hour' ? 60 : row.period.unit === 'day' ? 1440 : row.period.unit === 'week' ? 10080 : null;
        if (mult !== null && row.period.value <= Math.floor(Number.MAX_SAFE_INTEGER / mult)) {
          durationMins = row.period.value * mult;
        }
      }
      windows.push({
        id: row.id.trim(),
        label: typeof row.label === 'string' && row.label.trim() ? row.label.trim() : row.id.trim(),
        unit: 'percent',
        durationMins,
        usedPercent: Math.max(0, Math.min(100, 100 - rem)),
        resetsAt: typeof row.resetsAt === 'string' ? row.resetsAt : null,
      });
    }
    if (windows.length) {
      pools.push({
        id: 'kilo-coding-plan',
        label: 'Kilo Coding Plan 额度',
        scope: 'account',
        windows,
        balances: [],
      });
    }
  }
  const plan = typeof raw.planName === 'string' && raw.planName.trim() ? raw.planName.trim() : null;
  return { pools, plan, incomplete: true, entitlementState: 'unknown', validUntil: null };
}

module.exports = { parse };
