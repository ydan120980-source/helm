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

function isUnlimitedLimit(value) {
  return (typeof value === 'number' && Number.isFinite(value) && value === -1)
    || (typeof value === 'string' && value.trim() === '-1');
}

function isZeroValue(value) {
  if (value === undefined || value === null) return true;
  if (typeof value === 'number') return value === 0;
  if (typeof value === 'string') {
    const trimmed = value.trim();
    return trimmed.length > 0 && Number(trimmed) === 0;
  }
  return false;
}

function unwrapSummary(block) {
  const summary = pickObject(block, ['quota_summary', 'quotaSummary', 'summary']);
  return summary ? { summary, wrapped: true } : { summary: block, wrapped: false };
}

function detailList(block) {
  return pick(block, ['quota_detail', 'quotaDetail', 'details', 'packages', 'items']);
}

const SOURCE_LABELS = {
  RESOURCE_PACKAGE_SOURCE_PURCHASED: '购买资源包',
  PURCHASED: '购买资源包',
  RESOURCE_PACKAGE_SOURCE_BONUS: '赠送资源包',
  BONUS: '赠送资源包',
  RESOURCE_PACKAGE_SOURCE_TRIAL: '试用资源包',
  TRIAL: '试用资源包',
  RESOURCE_PACKAGE_SOURCE_CARRY_OVER: '结转资源包',
  CARRY_OVER: '结转资源包',
  RESOURCE_PACKAGE_SOURCE_REFUND: '退还资源包',
  REFUND: '退还资源包',
};

function sourceLabel(entry) {
  const raw = pick(entry, ['source', 'package_source', 'packageSource']);
  if (typeof raw !== 'string') return null;
  return SOURCE_LABELS[raw.trim().toUpperCase()] ?? null;
}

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
  if (typeof block?.status !== 'string') return null;
  const status = block.status.trim().toLowerCase();
  if (status === 'expired' || status === 'disabled' || status === 'unavailable' || status === 'suspended' || status === 'inactive' || status === 'none') return 'unavailable';
  if (status === 'active' || status === 'available') return 'available';
  return null;
}

function buildBalance(id, label, kind, block, parent, expiresAt) {
  const totalRaw = pick(block, ['limit_value', 'limitValue', 'limit', 'total', 'total_value', 'totalValue', 'cap']);
  const unlimited = isUnlimitedLimit(totalRaw);
  const totalEffective = unlimited ? undefined : totalRaw;
  const usedRaw = pick(block, ['used_value', 'usedValue', 'used']);
  const remRaw = unlimited ? undefined : pick(block, ['remaining_value', 'remainingValue', 'remaining', 'available', 'available_value', 'availableValue']);
  if (totalEffective !== undefined && amount(totalEffective) === null) fail();
  if (usedRaw !== undefined && amount(usedRaw) === null) fail();
  if (remRaw !== undefined && amount(remRaw) === null) fail();
  if (totalEffective === undefined && usedRaw === undefined && remRaw === undefined && !unlimited) return null;
  const availability = statusAvailability(block) ?? (parent ? statusAvailability(parent) : null) ?? (unlimited ? 'unlimited' : null);
  return {
    id,
    label,
    unit: 'credits',
    kind,
    ...(totalEffective !== undefined ? { total: totalEffective } : {}),
    ...(usedRaw !== undefined ? { used: usedRaw } : {}),
    ...(remRaw !== undefined ? { remaining: remRaw } : { remainingMode: totalEffective !== undefined && usedRaw !== undefined ? 'total-minus-used' : 'reported-only' }),
    ...(expiresAt ? { expiresAt } : {}),
    ...(availability ? { availability } : {}),
  };
}

function isZeroPlaceholder(summary, wrapped) {
  if (!wrapped) return false;
  const totalRaw = pick(summary, ['limit_value', 'limitValue', 'limit', 'total', 'total_value', 'totalValue', 'cap']);
  const usedRaw = pick(summary, ['used_value', 'usedValue', 'used']);
  const remRaw = pick(summary, ['remaining_value', 'remainingValue', 'remaining', 'available', 'available_value', 'availableValue']);
  const pctRaw = pick(summary, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage']);
  return (isZeroValue(totalRaw) || isUnlimitedLimit(totalRaw)) && isZeroValue(usedRaw) && isZeroValue(remRaw) && isZeroValue(pctRaw);
}

function parsePool(id, label, block, body, role, skipZeroPlaceholder = false) {
  if (!record(block)) return null;
  const { summary, wrapped } = unwrapSummary(block);
  if (skipZeroPlaceholder && isZeroPlaceholder(summary, wrapped)) return null;
  const isAddon = id === 'addon';
  const totalRaw = pick(summary, ['limit_value', 'limitValue', 'limit', 'total', 'total_value', 'totalValue', 'cap']);
  const unlimited = isUnlimitedLimit(totalRaw);
  const pctRaw = unlimited
    ? undefined
    : pick(summary, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage'])
      ?? (wrapped ? pick(block, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage']) : undefined);
  if (pctRaw !== undefined && percent(pctRaw) === null) fail();
  const timeRaw = isAddon
    ? pick(summary, ['expires_at', 'expiresAt', 'expire_at', 'expireAt', 'valid_until', 'validUntil', 'end_time', 'endTime'])
      ?? (wrapped ? pick(block, ['expires_at', 'expiresAt', 'expire_at', 'expireAt', 'valid_until', 'validUntil', 'end_time', 'endTime']) : undefined)
    : pick(summary, ['next_reset_at', 'nextResetAt', 'reset_at', 'resetAt', 'expires_at', 'expiresAt'])
      ?? (wrapped ? pick(block, ['next_reset_at', 'nextResetAt', 'reset_at', 'resetAt', 'expires_at', 'expiresAt']) : undefined)
      ?? pick(body, ['next_reset_at', 'nextResetAt']);
  const timeIso = resetIso(timeRaw);
  const balKind = id === 'shared' ? 'promotional' : isAddon ? 'purchased' : 'subscription';
  const usedRaw = pick(summary, ['used_value', 'usedValue', 'used']);
  const remRaw = unlimited ? undefined : pick(summary, ['remaining_value', 'remainingValue', 'remaining', 'available', 'available_value', 'availableValue']);
  const poolAvailability = statusAvailability(summary) ?? (wrapped ? statusAvailability(block) : null);
  const zeroAllocated = !unlimited && totalRaw !== undefined && isZeroValue(totalRaw) && isZeroValue(usedRaw) && isZeroValue(remRaw);
  const inactivePool = poolAvailability === 'unavailable' || zeroAllocated;
  const balance = buildBalance('credits', label, balKind, summary, wrapped ? block : null, timeIso);
  if (balance && inactivePool && !balance.availability) {
    balance.availability = 'unavailable';
  }
  const balances = balance ? [balance] : [];
  const windows = [];
  if (pctRaw !== undefined && !inactivePool && (!isAddon || balances.length === 0)) {
    windows.push({ id: 'cycle', label: label + '周期', unit: 'percent', role, cadence: 'calendar', usedPercent: pctRaw, resetsAt: timeIso });
  }
  if (!windows.length && !balances.length) return null;
  return { id, label, scope: id === 'shared' ? 'workspace' : 'account', windows, balances };
}

function collectEntries(rawList, out) {
  if (rawList === undefined || rawList === null) return;
  if (!Array.isArray(rawList) || rawList.length > MAX_ADDON_PACKAGES || out.length + rawList.length > MAX_ADDON_PACKAGES) fail();
  out.push(...rawList);
}

function parseAddonEntries(entries) {
  if (!entries.length) return null;
  if (entries.length > MAX_ADDON_PACKAGES) fail();
  const balances = [];
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if (!record(entry)) fail();
    const pctRaw = pick(entry, ['usage_percentage', 'usagePercentage', 'used_percent', 'usedPercent', 'percentage']);
    if (pctRaw !== undefined && percent(pctRaw) === null) fail();
    const expRaw = pick(entry, ['expires_at', 'expiresAt', 'expire_at', 'expireAt', 'valid_until', 'validUntil', 'end_time', 'endTime']);
    const expIso = resetIso(expRaw);
    const nameRaw = pick(entry, ['name', 'package_name', 'packageName', 'title', 'label']);
    const itemLabel = typeof nameRaw === 'string' && nameRaw.trim()
      ? nameRaw.trim()
      : sourceLabel(entry) ?? (entries.length === 1 ? '资源包' : '资源包 ' + (i + 1));
    const balance = buildBalance('pack-' + (i + 1), itemLabel, 'purchased', entry, null, expIso);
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
  const dedicatedAddonObj = pickObject(body, [
    'dedicated_resource_package_quota', 'dedicatedResourcePackageQuota',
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
  ]) ?? (!shared && !addonObj && !dedicatedAddonObj && addonList === undefined ? body : null);
  const pools = [];
  const p = parsePool('personal', '个人积分池', personal, body, 'primary', false);
  if (p) pools.push(p);
  const s = parsePool('shared', '共享积分池', shared, body, p ? 'secondary' : 'primary', Boolean(p));
  if (s) pools.push(s);
  const addonRole = p || s ? 'secondary' : 'primary';
  const detailEntries = [];
  if (addonObj) collectEntries(detailList(addonObj), detailEntries);
  if (dedicatedAddonObj) collectEntries(detailList(dedicatedAddonObj), detailEntries);
  collectEntries(addonList, detailEntries);
  const skipEmptyAddon = Boolean(p || s);
  const a = detailEntries.length
    ? parseAddonEntries(detailEntries)
    : parsePool('addon', '资源包', addonObj, body, addonRole, skipEmptyAddon)
      || parsePool('addon', '资源包', dedicatedAddonObj, body, addonRole, skipEmptyAddon);
  if (a) pools.push(a);
  return { pools, plan, incomplete: true, entitlementState: 'unknown', validUntil: null };
}

module.exports = { parse };
