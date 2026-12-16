'use strict';
const { record, fail, percent, cents } = require('../provider-adapter-helpers');

function resetIso(value) {
  if (typeof value === 'string') {
    const trimmed = value.trim();
    if (!trimmed) return null;
    if (/^\d{10,16}$/.test(trimmed)) {
      const n = Number(trimmed);
      const ms = trimmed.length <= 10 ? n * 1000 : n;
      const d = new Date(ms);
      return Number.isNaN(d.getTime()) ? null : d.toISOString();
    }
    return Number.isNaN(Date.parse(trimmed)) ? null : trimmed;
  }
  if (typeof value === 'number' && Number.isFinite(value) && value > 0) {
    const ms = value < 1e11 ? value * 1000 : value;
    const d = new Date(ms);
    return Number.isNaN(d.getTime()) ? null : d.toISOString();
  }
  if (record(value) && value.seconds != null) {
    const sec = Number(value.seconds), nanos = Number(value.nanos ?? 0);
    if (!Number.isFinite(sec) || sec <= 0) return null;
    const d = new Date(sec * 1000 + Math.floor((Number.isFinite(nanos) ? nanos : 0) / 1e6));
    return Number.isNaN(d.getTime()) ? null : d.toISOString();
  }
  return null;
}

function usagePeriodKind(value) {
  if (value === 'USAGE_PERIOD_TYPE_WEEKLY' || value === 'INCLUDED_USAGE_PERIOD_WEEKLY' || value === 2 || value === 'weekly') return 'weekly';
  if (value === 'USAGE_PERIOD_TYPE_MONTHLY' || value === 'INCLUDED_USAGE_PERIOD_MONTHLY' || value === 1 || value === 'monthly') return 'monthly';
  return 'unknown';
}

async function read({ adapter, credential, signal, project, transport }) {
  let summary = null, summaryErr = null;
  try { summary = await transport(adapter, credential, { signal, project }); }
  catch (error) {
    if (signal?.aborted || error?.message === 'PROVIDER_CANCELED') throw error;
    summaryErr = error;
  }
  const raw = record(summary) ? { ...summary } : {};
  let rpcHits = 0;
  const tryPart = async (part, partProject) => {
    try { return await transport(adapter, credential, { signal, part, project: partProject }); }
    catch (error) {
      if (signal?.aborted || error?.message === 'PROVIDER_CANCELED') throw error;
      return null;
    }
  };
  const [planInfo, periodUsage, prepaid, xaiToken] = await Promise.all([
    tryPart('planInfo', undefined),
    tryPart('periodUsage', undefined),
    tryPart('prepaid', undefined),
    tryPart('xaiToken', undefined),
  ]);
  if (record(planInfo)) raw._planInfo = planInfo;
  if (record(periodUsage)) { raw._periodUsage = periodUsage; rpcHits++; }
  if (record(prepaid)) { raw._prepaid = prepaid; rpcHits++; }
  const cred = record(xaiToken?.credential) ? xaiToken.credential : null;
  if (cred && typeof cred.token === 'string' && typeof cred.edgeBaseUrl === 'string') {
    const grokCredits = await tryPart('grokCredits', { xaiToken: cred.token, edgeBaseUrl: cred.edgeBaseUrl });
    if (record(grokCredits)) { raw._grokCredits = grokCredits; rpcHits++; }
  }
  if (summaryErr) {
    if (rpcHits === 0) throw summaryErr;
    return { raw };
  }
  if (!record(summary)) return { raw: summary };
  return { raw };
}

function parse(raw) {
  const pools = []; let plan, incomplete, entitlementState = 'unknown', validUntil = null;
  incomplete = true;
  const planInfo = record(raw._planInfo?.planInfo) ? raw._planInfo.planInfo : null;
  const prepaid = record(raw._prepaid) ? raw._prepaid : null;
  const grokConfig = record(raw._grokCredits?.config) ? raw._grokCredits.config : null;
  const isMerged = raw._planInfo?.isMerged === true || grokConfig?.isUnifiedBillingUser === true;
  plan = (typeof planInfo?.planName === 'string' && planInfo.planName.trim()) ? planInfo.planName.trim() : raw.membershipType;
  const resetsAt = resetIso(planInfo?.includedUsageResetsAt) ?? resetIso(raw.billingCycleEnd) ?? null;

  let hasUnifiedPool = false;
  if (grokConfig && grokConfig.creditUsagePercent != null) {
    const usedPct = percent(grokConfig.creditUsagePercent);
    if (usedPct !== null) {
      const period = usagePeriodKind(grokConfig.currentPeriod?.type ?? planInfo?.includedUsagePeriod);
      const unifiedReset = resetIso(grokConfig.currentPeriod?.end) ?? resetsAt;
      const winLabel = period === 'weekly' ? '每周统一额度' : period === 'monthly' ? '每月统一额度' : '套餐统一额度';
      pools.push({
        id: 'unified-included',
        label: '统一套餐额度 · Cursor / Grok / Grok Bot',
        scope: 'account',
        windows: [{
          id: 'included',
          label: winLabel,
          unit: 'percent',
          usedPercent: usedPct,
          cadence: period === 'weekly' ? 'rolling' : period === 'monthly' ? 'calendar' : 'unknown',
          durationMins: period === 'weekly' ? 10080 : null,
          resetsAt: unifiedReset,
        }],
        balances: [],
      });
      hasUnifiedPool = true;
    }
  }

  const rawAvailCents = prepaid?.availableCents ?? grokConfig?.prepaidBalance?.val ?? null;
  const rawSpentMonthCents = prepaid?.spentThisMonthCents ?? null;
  const isPrepaidMode = prepaid?.billingMode === 'PREPAID_BILLING_MODE_PREPAID' || prepaid?.billingMode === 2 || grokConfig?.prepaidBalance?.val != null;
  if (rawAvailCents != null) {
    const remaining = cents(rawAvailCents);
    const usedMonth = rawSpentMonthCents != null ? cents(rawSpentMonthCents) : null;
    if (remaining !== null && (isPrepaidMode || Number(remaining) > 0 || (usedMonth !== null && Number(usedMonth) > 0))) {
      pools.push({
        id: 'prepaid-credits',
        label: '按量预付余额 · 第三方模型',
        scope: 'account',
        windows: [],
        balances: [{
          id: 'prepaid',
          label: '可用预付余额',
          kind: 'purchased',
          unit: 'currency',
          currency: 'USD',
          remaining,
          ...(usedMonth !== null && Number(usedMonth) > 0 ? { used: usedMonth } : {}),
        }],
      });
    }
  }

  const individual = record(raw.individualUsage) ? raw.individualUsage : {}, planUsage = record(individual.plan) ? individual.plan : {};
  if (!hasUnifiedPool) {
    const autoLabel = isMerged ? 'Cursor / Grok / Composer' : 'Auto / Composer';
    for (const [id, field, label] of [['auto', 'autoPercentUsed', autoLabel], ['api', 'apiPercentUsed', '其他模型额度'], ['reported-total', 'totalPercentUsed', '套餐总用量（不可与分项相加）']]) {
      if (planUsage[field] === undefined || planUsage[field] === null) continue; if (percent(planUsage[field]) === null) fail();
      pools.push({ id, label, scope: 'account', windows: [{ id: 'reported', unit: 'percent', usedPercent: planUsage[field], resetsAt }], balances: [] });
    }
  }
  const budgetEntries = [
    ...(!hasUnifiedPool ? [['plan-budget', individual.plan, 'account', '套餐金额额度（历史口径）']] : []),
    ['personal-cap', individual.overall, 'account', '个人消费上限'],
    ['team-pool', raw.teamUsage?.pooled, 'workspace', '团队共享额度（不可与个人相加）'],
    ['on-demand', individual.onDemand, 'account', '按需消费上限 · 非预付余额'],
    ['team-on-demand', raw.teamUsage?.onDemand, 'workspace', '团队按需消费上限 · 非预付余额'],
  ];
  for (const [id, meter, scope, label] of budgetEntries) {
    if (!record(meter) || meter.used == null && meter.limit == null) continue;
    if ((id === 'on-demand' || id === 'team-on-demand') && meter.enabled === false) continue;
    const used = meter.used == null ? null : cents(meter.used), total = meter.limit == null ? null : cents(meter.limit);
    if (meter.used != null && used === null || meter.limit != null && total === null) fail();
    if (total === null && (used === null || Number(used) === 0)) continue;
    pools.push({ id, label, scope, windows: [{ id: 'budget', label, unit: 'currency', currency: 'USD', total, used, remainingMode: 'total-minus-used', resetsAt }], balances: [] });
  }
  return { pools, plan, incomplete, entitlementState, validUntil };
}
module.exports = { read, parse };
