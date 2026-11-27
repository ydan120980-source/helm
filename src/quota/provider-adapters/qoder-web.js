'use strict';
const { record, fail, percent, amount } = require('../provider-adapter-helpers');
const { instant } = require('../resource-contract');

function resetIso(value) {
  if (value === undefined || value === null || value === '') return null;
  if (typeof value === 'string') {
    const trimmed = value.trim();
    const iso = instant(trimmed);
    if (iso) return iso;
    if (/^\d{10,13}$/.test(trimmed)) {
      const n = Number(trimmed), ms = n < 1e11 ? n * 1000 : n;
      return instant(new Date(ms).toISOString());
    }
    return null;
  }
  if (typeof value === 'number' && Number.isFinite(value) && value > 0) {
    const ms = value < 1e11 ? value * 1000 : value;
    return ms <= 8640000000000000 ? instant(new Date(ms).toISOString()) : null;
  }
  return null;
}

const MAX_ADDON_PACKAGES = 64;

function pick(obj, keys) {
  for (const key of keys) {
    if (obj[key] !== undefined && obj[key] !== null) return obj[key];
  }
  return undefined;
}

function pickObject(obj, keys) {
  for (const key of keys) {
    if (record(obj[key])) return obj[key];
  }
  return null;
}

function statusAvailability(block) {
  if (typeof block.status !== 'string') return null;
  const status = block.status.trim().toLowerCase();
  if (status === 'expired' || status === 'disabled' || status === 'unavailable') return 'unavailable';
  if (status === 'active' || status === 'available') return 'available';
  return null;
}

function buildBalance(id, label, kind, block, expiresAt) {
  const totalRaw = pick(block, ['limit_value', 'limitValue', 'limit', 'total', 'total_value', 'totalValue']);
  const usedRaw = pick(block, ['used_value', 'usedValue', 'used']);
  const remRaw = pick(block, ['remaining_value', 'remainingValue', 'remaining', 'available', 'available_value', 'availableValue']);
  if (totalRaw !== undefined && amount(totalRaw) === null) fail();
  if (usedRaw !== undefined && amount(usedRaw) === null) fail();
  if (remRaw !== undefined && amount(remRaw) === null) fail();
  if (totalRaw === undefined && usedRaw === undefined && remRaw === undefined) return null;
  const availability = statusAvailability(block);
  return {
    id,
    label,
    unit: 'credits',
    kind,
    ...(totalRaw !== undefined ? { total: totalRaw } : {}),
    ...(usedRaw !== undefined ? { used: usedRaw } : {}),
    ...(remRaw !== undefined ? { remaining: remRaw } : { remainingMode: totalRaw !== undefined && usedRaw !== undefined ? 'total-minus-used' : 'reported-only' }),
    ...(expiresAt ? { expiresAt } : {}),
    ...(availability ? { availability } : {}),
  };
}

function parsePool(id, label, block, body, role) {
  if (!record(block)) return null;
  const isAddon = id === 'addon';
  const pctRaw = pick(block, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage']);
  if (pctRaw !== undefined && percent(pctRaw) === null) fail();
  const timeRaw = isAddon
    ? pick(block, ['expires_at', 'expiresAt', 'expire_at', 'expireAt', 'valid_until', 'validUntil', 'end_time', 'endTime'])
    : pick(block, ['next_reset_at', 'nextResetAt', 'reset_at', 'resetAt', 'expires_at', 'expiresAt']) ?? pick(body, ['next_reset_at', 'nextResetAt']);
  const timeIso = resetIso(timeRaw);
  const balKind = id === 'shared' ? 'promotional' : isAddon ? 'purchased' : 'subscription';
  const balance = buildBalance('credits', label, balKind, block, timeIso);
  const balances = balance ? [balance] : [];
  const windows = [];
  if (pctRaw !== undefined && (!isAddon || balances.length === 0)) {
    windows.push({ id: 'cycle', label: label + '周期', unit: 'percent', role, cadence: 'calendar', usedPercent: pctRaw, resetsAt: timeIso });
  }
  if (!windows.length && !balances.length) return null;
  return { id, label, scope: id === 'shared' ? 'workspace' : 'account', windows, balances };
}

function parseAddonPackages(rawList) {
  if (rawList === undefined || rawList === null) return null;
  if (!Array.isArray(rawList) || rawList.length > MAX_ADDON_PACKAGES) fail();
  const balances = [];
  for (let i = 0; i < rawList.length; i++) {
    const entry = rawList[i];
    if (!record(entry)) fail();
    const pctRaw = pick(entry, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage']);
    if (pctRaw !== undefined && percent(pctRaw) === null) fail();
    const expRaw = pick(entry, ['expires_at', 'expiresAt', 'expire_at', 'expireAt', 'valid_until', 'validUntil', 'end_time', 'endTime']);
    const expIso = resetIso(expRaw);
    const nameRaw = pick(entry, ['name', 'package_name', 'packageName', 'title', 'label']);
    const itemLabel = typeof nameRaw === 'string' && nameRaw.trim()
      ? nameRaw.trim()
      : rawList.length === 1 ? '资源包' : '资源包 ' + (i + 1);
    const balance = buildBalance('pack-' + (i + 1), itemLabel, 'purchased', entry, expIso);
    if (balance) balances.push(balance);
  }
  if (!balances.length) return null;
  return { id: 'addon', label: '资源包', scope: 'account', windows: [], balances };
}

function parse(raw) {
  if (raw.code !== undefined && raw.code !== 0) fail();
  const body = record(raw.data) ? raw.data : raw;
  const planRaw = pick(body, ['plan', 'plan_name', 'planName']);
  const plan = typeof planRaw === 'string' && planRaw.trim() ? planRaw.trim() : null;
  const shared = pickObject(body, ['shared_quota', 'sharedQuota', 'org_resource_package', 'orgResourcePackage', 'org_quota', 'orgQuota']);
  const addonObj = pickObject(body, [
    'add_on_quota', 'addOnQuota', 'addon_quota', 'addonQuota',
    'resource_package', 'resourcePackage', 'resource_pack', 'resourcePack',
    'resource_package_quota', 'resourcePackageQuota', 'extra_quota', 'extraQuota',
  ]);
  const addonList = pick(body, [
    'resource_packages', 'resourcePackages',
    'add_on_packages', 'addOnPackages', 'addon_packages', 'addonPackages',
    'add_on_quotas', 'addOnQuotas', 'addon_quotas', 'addonQuotas',
  ]);
  const personal = pickObject(body, [
    'personal_quota', 'personalQuota',
    'user_quota', 'userQuota',
    'plan_quota', 'planQuota',
    'quota_summary', 'quotaSummary',
    'total_quota', 'totalQuota',
  ]) ?? (!shared && !addonObj && addonList === undefined ? body : null);
  const pools = [];
  const p = parsePool('personal', '个人积分池', personal, body, 'primary');
  if (p) pools.push(p);
  const s = parsePool('shared', '共享积分池', shared, body, p ? 'secondary' : 'primary');
  if (s) pools.push(s);
  const addonRole = p || s ? 'secondary' : 'primary';
  const a = parsePool('addon', '资源包', addonObj, body, addonRole) || parseAddonPackages(addonList);
  if (a) pools.push(a);
  return { pools, plan, incomplete: true, entitlementState: 'unknown', validUntil: null };
}

module.exports = { parse };
