'use strict';
// Local loopback Connect-RPC reader for the running Antigravity daemon.
// Discovers ~/.gemini/antigravity/daemon/hub_<port>.json without hardcoded ports or tokens,
// calls RetrieveUserQuotaSummary + GetUserStatus on 127.0.0.1 only, and extracts both
// AccountQuotaV2 pools and dynamic model display labels (clientModelConfigs[].label).
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const http = require('node:http');
const https = require('node:https');
const { createHash } = require('node:crypto');
const { projectResources, instant, text } = require('./resource-contract');

const SUMMARY_PATH = '/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary';
const STATUS_PATH = '/exa.language_server_pb.LanguageServerService/GetUserStatus';
const MAX_HUB_FILE_BYTES = 16 * 1024;
const MAX_RPC_BYTES = 2 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS = 3000;

const record = value => value !== null && typeof value === 'object' && !Array.isArray(value);

function isPidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error?.code === 'EPERM';
  }
}

const sanitizeId = raw => {
  const cleaned = String(raw || '').replace(/[^A-Za-z0-9_.:-]+/g, '-').slice(0, 100);
  return cleaned || 'bucket';
};

function discoverHubConfigs(home = os.homedir(), { checkPid = isPidAlive } = {}) {
  const dir = path.join(home, '.gemini', 'antigravity', 'daemon');
  try {
    const dirStat = fs.lstatSync(dir);
    if (!dirStat.isDirectory() || dirStat.isSymbolicLink()) return [];
  } catch { return []; }
  let entries;
  try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return []; }
  const files = [];
  for (const entry of entries) {
    if (!entry.isFile() || entry.isSymbolicLink() || !/^hub_\d+\.json$/.test(entry.name)) continue;
    const full = path.join(dir, entry.name);
    try {
      const stat = fs.lstatSync(full);
      if (!stat.isFile() || stat.isSymbolicLink() || stat.size > MAX_HUB_FILE_BYTES) continue;
      files.push({ full, mtimeMs: stat.mtimeMs });
    } catch { /* skip unreadable */ }
  }
  files.sort((a, b) => b.mtimeMs - a.mtimeMs);
  const configs = [];
  for (const { full } of files) {
    try {
      const parsed = JSON.parse(fs.readFileSync(full, 'utf8'));
      if (!record(parsed)) continue;
      const pid = Number(parsed.pid);
      const httpsPort = Number(parsed.httpsPort);
      const httpPort = Number(parsed.httpPort);
      const csrfToken = typeof parsed.csrfToken === 'string' && parsed.csrfToken.trim() ? parsed.csrfToken.trim() : null;
      const lsVersion = typeof parsed.lsVersion === 'string' && parsed.lsVersion.trim() ? parsed.lsVersion.trim() : null;
      if (!Number.isInteger(pid) || pid <= 0 || !csrfToken) continue;
      const ports = [];
      if (Number.isInteger(httpsPort) && httpsPort > 0 && httpsPort <= 65535) ports.push({ port: httpsPort, tls: true });
      if (Number.isInteger(httpPort) && httpPort > 0 && httpPort <= 65535) ports.push({ port: httpPort, tls: false });
      if (!ports.length) continue;
      if (checkPid && !checkPid(pid)) continue;
      configs.push({ pid, ports, csrfToken, lsVersion });
    } catch { /* malformed hub file */ }
  }
  return configs;
}

function postLoopback(port, tls, pathName, csrfToken, timeoutMs = DEFAULT_TIMEOUT_MS) {
  return new Promise(resolve => {
    const body = '{}';
    const mod = tls ? https : http;
    const req = mod.request({
      host: '127.0.0.1',
      port,
      method: 'POST',
      path: pathName,
      ...(tls ? { rejectUnauthorized: false } : {}),
      headers: {
        'Content-Type': 'application/json',
        'Connect-Protocol-Version': '1',
        ...(csrfToken ? { 'X-Codeium-Csrf-Token': csrfToken } : {}),
        'Content-Length': Buffer.byteLength(body),
      },
      timeout: timeoutMs,
    }, res => {
      let bytes = 0;
      const chunks = [];
      res.on('data', chunk => {
        bytes += chunk.length;
        if (bytes > MAX_RPC_BYTES) { req.destroy(); resolve(null); return; }
        chunks.push(chunk);
      });
      res.on('error', () => resolve(null));
      res.on('end', () => {
        if (res.statusCode !== 200) { resolve(null); return; }
        try { resolve(JSON.parse(Buffer.concat(chunks).toString('utf8'))); } catch { resolve(null); }
      });
    });
    req.on('timeout', () => { req.destroy(); resolve(null); });
    req.on('error', () => resolve(null));
    req.end(body);
  });
}

function normalizeReset(value) {
  if (typeof value === 'number' && Number.isFinite(value) && value > 0) {
    const ms = value > 1e12 ? value : value * 1000;
    const d = new Date(ms);
    return Number.isFinite(d.getTime()) ? d.toISOString() : null;
  }
  if (typeof value === 'string' && value.trim()) {
    const ms = Date.parse(value.trim());
    return Number.isFinite(ms) ? new Date(ms).toISOString() : null;
  }
  return null;
}

function extractModelLabels(statusBody) {
  const labels = {};
  if (!record(statusBody)) return labels;
  const configs = statusBody.userStatus?.cascadeModelConfigData?.clientModelConfigs;
  if (!Array.isArray(configs)) return labels;
  for (const cfg of configs) {
    if (!record(cfg)) continue;
    const label = text(cfg.label);
    if (!label) continue;
    const rawId = text(cfg.modelOrAlias?.model) || text(cfg.modelOrAlias?.alias) || text(cfg.modelName);
    if (rawId) labels[rawId] = label;
  }
  return labels;
}

function decodeSummaryPools(summaryBody) {
  if (!record(summaryBody)) return [];
  const groups = Array.isArray(summaryBody.response?.groups) ? summaryBody.response.groups : summaryBody.groups;
  if (!Array.isArray(groups)) return [];
  const pools = [];
  for (const group of groups) {
    if (!record(group) || !Array.isArray(group.buckets)) continue;
    const groupName = text(group.displayName) || text(group.name) || 'Antigravity';
    const windows = [];
    const seen = new Set();
    for (const bucket of group.buckets) {
      if (!record(bucket)) continue;
      const frac = typeof bucket.remainingFraction === 'number' ? bucket.remainingFraction
        : typeof bucket.remaining?.remainingFraction === 'number' ? bucket.remaining.remainingFraction : null;
      if (frac === null || !Number.isFinite(frac) || frac < 0 || frac > 1) continue;
      const rawId = text(bucket.bucketId) || text(bucket.id) || text(bucket.displayName) || 'bucket';
      const id = sanitizeId(rawId);
      if (seen.has(id)) continue;
      seen.add(id);
      windows.push({
        id,
        label: text(bucket.displayName) || rawId,
        unit: 'percent',
        role: 'other',
        cadence: 'unknown',
        usedPercent: Math.max(0, Math.min(100, (1 - frac) * 100)),
        resetsAt: normalizeReset(bucket.resetTime ?? bucket.remaining?.resetTime),
        requiresEntitlement: true,
      });
    }
    if (windows.length) {
      const id = 'daemon:' + createHash('sha256').update(JSON.stringify(windows.map(w => w.id).sort())).digest('hex').slice(0, 24);
      pools.push({ id, label: groupName, scope: 'account', windows, balances: [] });
    }
  }
  return pools;
}

function decodeStatusPools(statusBody) {
  if (!record(statusBody)) return [];
  const configs = statusBody.userStatus?.cascadeModelConfigData?.clientModelConfigs;
  if (!Array.isArray(configs)) return [];
  const windows = [];
  const seen = new Set();
  for (const cfg of configs) {
    if (!record(cfg)) continue;
    const label = text(cfg.label) || text(cfg.modelName);
    const frac = cfg.quotaInfo?.remainingFraction;
    if (!label || typeof frac !== 'number' || !Number.isFinite(frac) || frac < 0 || frac > 1) continue;
    const id = sanitizeId(text(cfg.modelOrAlias?.model) || label);
    if (seen.has(id)) continue;
    seen.add(id);
    windows.push({
      id,
      label,
      unit: 'percent',
      role: 'other',
      cadence: 'unknown',
      usedPercent: Math.max(0, Math.min(100, (1 - frac) * 100)),
      resetsAt: normalizeReset(cfg.quotaInfo?.resetTime),
      requiresEntitlement: true,
    });
  }
  return windows.length ? [{ id: 'daemon:models', label: 'Antigravity 本地模型配额', scope: 'account', windows, balances: [] }] : [];
}

function extractPlan(statusBody) {
  if (!record(statusBody)) return null;
  for (const candidate of [statusBody.userStatus?.userTier?.name, statusBody.planName, statusBody.userStatus?.planName, statusBody.account_plan]) {
    const clean = text(candidate);
    if (clean) return clean;
  }
  return null;
}

function buildDaemonQuota(summaryBody, statusBody, fetchedAt = new Date().toISOString()) {
  if (!instant(fetchedAt)) return null;
  const summaryPools = decodeSummaryPools(summaryBody);
  const pools = summaryPools.length ? summaryPools : decodeStatusPools(statusBody);
  const modelLabels = extractModelLabels(statusBody);
  if (!pools.length) return { quota: null, modelLabels };
  const quota = projectResources({
    schemaVersion: 'AccountQuotaV2',
    provider: 'antigravity',
    fetchedAt,
    provenance: { kind: 'undocumented-api' },
    entitlement: { plan: extractPlan(statusBody), state: 'unknown', observedAt: fetchedAt },
    pools,
  });
  return { quota, modelLabels };
}

async function probeLocalDaemon({ home = os.homedir(), checkPid = isPidAlive, rpc = postLoopback, fetchedAt = new Date().toISOString() } = {}) {
  const configs = discoverHubConfigs(home, { checkPid });
  for (const cfg of configs) {
    for (const { port, tls } of cfg.ports) {
      const [summary, status] = await Promise.all([
        rpc(port, tls, SUMMARY_PATH, cfg.csrfToken),
        rpc(port, tls, STATUS_PATH, cfg.csrfToken),
      ]);
      if (!summary && !status) continue;
      const built = buildDaemonQuota(summary, status, fetchedAt);
      if (built?.quota || Object.keys(built?.modelLabels || {}).length > 0) {
        return { ...built, pid: cfg.pid, port, tls, lsVersion: cfg.lsVersion };
      }
    }
  }
  return null;
}

module.exports = {
  SUMMARY_PATH,
  STATUS_PATH,
  discoverHubConfigs,
  extractModelLabels,
  decodeSummaryPools,
  decodeStatusPools,
  buildDaemonQuota,
  probeLocalDaemon,
};
