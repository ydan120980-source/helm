'use strict';
const { record, fail, percent, cents } = require('../provider-adapter-helpers');

const ROUTINE_KEYS = ['seven_day_routines', 'seven_day_claude_routines', 'claude_routines', 'routines', 'routine', 'seven_day_cowork', 'cowork'];

function parse(raw) {
  const pools = []; let plan = null, incomplete, entitlementState = 'unknown', validUntil = null;
  incomplete = true;
  for (const [id, label, durationMins] of [['five_hour', '5 小时订阅窗口', 300], ['seven_day', '7 天订阅窗口', 10080], ['seven_day_sonnet', 'Sonnet 周窗口', 10080], ['seven_day_opus', 'Opus 周窗口', 10080], ['seven_day_oauth_apps', 'OAuth Apps 周窗口', 10080]]) {
    const meter = raw[id]; if (meter == null) continue;
    if (!record(meter)) fail();
    if (meter.utilization == null) { incomplete = true; continue; }
    if (percent(meter.utilization) === null) fail();
    pools.push({ id, label, scope: 'account', windows: [{ id: 'window', unit: 'percent', durationMins, usedPercent: meter.utilization, resetsAt: meter.resets_at ?? null }], balances: [] });
  }
  for (const key of ROUTINE_KEYS) {
    const meter = raw[key]; if (meter == null) continue;
    if (!record(meter)) fail();
    if (meter.utilization == null) { incomplete = true; continue; }
    if (percent(meter.utilization) === null) fail();
    pools.push({ id: 'seven_day_routines', label: 'Routines 周窗口', scope: 'account', windows: [{ id: 'window', unit: 'percent', durationMins: 10080, usedPercent: meter.utilization, resetsAt: meter.resets_at ?? null }], balances: [] });
    break;
  }
  if (record(raw.extra_usage) && raw.extra_usage.is_enabled === true) {
    const extra = raw.extra_usage;
    const used = extra.used_credits == null ? null : cents(extra.used_credits);
    const total = extra.monthly_limit == null ? null : cents(extra.monthly_limit);
    if (used !== null && total !== null) {
      const currency = typeof extra.currency === 'string' && /^[A-Z]{3}$/.test(extra.currency.trim()) ? extra.currency.trim() : 'USD';
      pools.push({ id: 'extra-usage', label: '额外用量上限', scope: 'account', windows: [{ id: 'monthly-cap', label: '月度上限', unit: 'currency', currency, total, used, remainingMode: 'total-minus-used', resetsAt: null }], balances: [] });
    }
  }
  if (Array.isArray(raw.limits)) {
    const seenScoped = new Set();
    for (const row of raw.limits) {
      if (!record(row) || row.kind !== 'weekly_scoped') continue;
      const display = row.scope?.model?.display_name;
      const slug = String(row.scope?.model?.slug || '').trim().toLowerCase();
      if (typeof display !== 'string' || !display.trim() || slug === 'all-models' || slug === 'all') continue;
      const used = percent(row.percent);
      if (used === null) { incomplete = true; continue; }
      const id = 'weekly-scoped-' + (slug || display.trim().toLowerCase().replace(/[^a-z0-9_.:-]+/g, '-'));
      if (seenScoped.has(id)) continue;
      seenScoped.add(id);
      pools.push({ id, label: '周窗口 · ' + display.trim(), scope: 'account', windows: [{ id: 'window', unit: 'percent', durationMins: 10080, usedPercent: used, resetsAt: row.resets_at ?? null }], balances: [] });
    }
  }
  return { pools, plan, incomplete, entitlementState, validUntil };
}
async function read({ adapter, credential, signal, project, transport }) {
  const raw = await transport(adapter, credential, { signal, project });
  if (!Array.isArray(raw) || raw.length > 100) throw Error('PROVIDER_RESPONSE_INVALID');
  const organizations = raw.filter(row => typeof row?.uuid === 'string' && /^[a-f0-9-]{36}$/i.test(row.uuid));
  const selected = project?.organization ? organizations.find(row => row.uuid === project.organization) : organizations.length === 1 ? organizations[0] : null;
  if (!selected) throw Error('PROVIDER_ORGANIZATION_REQUIRED');
  return { raw: await transport(adapter, credential, { signal, organization: selected.uuid }), identityContext: { organization: selected.uuid } };
}
module.exports = { parse, read };
