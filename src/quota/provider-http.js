'use strict';
const https = require('node:https');
const { routes } = require('./provider-catalog');
const { normalizeCredential } = require('./provider-credentials');
const { quotaJSON } = require('./quota-json');
const { defaults: protocolDefaults, claudeOAuthUserAgent, detectZCodeVersion } = require('./system-tools');
function credential(value) { return typeof value === 'string' && value.length >= 8 && value.length <= 16384 && !/[\x00-\x20\x7f-\uffff]/.test(value); }
const validProject = value => typeof value === 'string' && /^[a-z][a-z0-9-]{4,98}[a-z0-9]$/.test(value);
const ALLOWED_XAI_EDGE_ORIGIN = /^https:\/\/[a-z0-9-]+(?:\.[a-z0-9-]+)*\.(?:x\.ai|grok\.com|cursor\.sh|cursor\.com)$/i;
function extractCursorJwt(cookie) {
  if (typeof cookie !== 'string') return null;
  const match = /(?:^|;\s*)WorkosCursorSessionToken=([^;\s]+)/.exec(cookie);
  if (!match) return null;
  const raw = match[1];
  const sep = raw.includes('%3A%3A') ? '%3A%3A' : raw.includes('::') ? '::' : null;
  const jwt = sep ? raw.slice(raw.indexOf(sep) + sep.length) : raw;
  return /^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/.test(jwt) ? jwt : null;
}
function validXaiEdgeOrigin(value) {
  if (typeof value !== 'string' || !ALLOWED_XAI_EDGE_ORIGIN.test(value)) return null;
  try {
    const parsed = new URL(value);
    return parsed.protocol === 'https:' && parsed.pathname === '/' && !parsed.search && !parsed.hash && !parsed.username && !parsed.password ? parsed.origin : null;
  } catch { return null; }
}
function readProvider(adapter, token, { signal, project, part, organization, pageNumber, workbuddyAt = Date.now(), get = https.get, post = https.request, timeoutMs = 15000 } = {}) {
  token = normalizeCredential(adapter, token);
  if (!Object.hasOwn(routes, adapter) || !routes[adapter].url || !token) return Promise.reject(new Error('PROVIDER_CREDENTIAL_REQUIRED'));
  if (part !== undefined && !Object.hasOwn(routes[adapter].extra || {}, part)) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (pageNumber !== undefined && (adapter !== 'workbuddy-desktop' || !Number.isInteger(pageNumber) || pageNumber < 1 || pageNumber > 10) || adapter === 'workbuddy-desktop' && (!Number.isSafeInteger(workbuddyAt) || workbuddyAt < 0 || workbuddyAt > 8000000000000000)) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (organization !== undefined && (adapter !== 'claude-web' || !/^[a-f0-9-]{36}$/i.test(organization))) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (adapter === 'opencode-web' && part && !/^(?:wrk_|org_)[A-Za-z0-9_-]{1,100}$/.test(project?.workspace || '')) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (adapter === 'workbuddy-web' && (typeof project?.userAgent !== 'string' || !project.userAgent.length || project.userAgent.length > 512 || /[^\x20-\x7e]/.test(project.userAgent))) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (adapter === 'workbuddy-desktop' && !require('./workbuddy-client').desktopContext(project?.desktop)) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (adapter === 'zcode-device' && !require('./zcode-login').zcodeContext(project?.zcode)) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (adapter === 'opencode-zen' && !require('./opencode-console-login').consoleContext(project?.console)) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  const cursorEvents = adapter === 'cursor-web' && part === 'usageEvents';
  const cursorGrokGrpc = adapter === 'cursor-web' && part === 'grokCredits';
  const cursorRpc = adapter === 'cursor-web' && part !== undefined && !cursorEvents;
  const cursorJwt = cursorRpc && !cursorGrokGrpc ? extractCursorJwt(token) : null;
  const xaiEdge = cursorGrokGrpc ? validXaiEdgeOrigin(project?.edgeBaseUrl) : null;
  const xaiBearer = cursorGrokGrpc && credential(project?.xaiToken) ? project.xaiToken : null;
  if (cursorRpc && ((!cursorGrokGrpc && !cursorJwt) || (cursorGrokGrpc && (!xaiEdge || !xaiBearer)))) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  if (signal?.aborted) return Promise.reject(new Error('PROVIDER_CANCELED'));
  if (routes[adapter].kind === 'google-internal' && !validProject(project) && !(project?.discover === true || part === 'bootstrap')) return Promise.reject(new Error('PROVIDER_ACTION_INVALID'));
  return new Promise((resolve, reject) => {
    let settled = false, response, bytes = 0; const chunks = [];
    const finish = (error, value) => { if (settled) return; settled = true; clearTimeout(timer); signal?.removeEventListener('abort', abort); if (error) { request.destroy(); response?.destroy(); reject(error); } else resolve(value); };
    const abort = () => finish(new Error('PROVIDER_CANCELED'));
    // Fixed quota capability: no caller URLs, ambient cookies, proxy env, redirects or
    // response bodies in errors. Credentials never cross to another host.
    const fmt = date => { const p = value => String(value).padStart(2, '0'); return `${date.getFullYear()}-${p(date.getMonth() + 1)}-${p(date.getDate())} ${p(date.getHours())}:${p(date.getMinutes())}:${p(date.getSeconds())}`; };
    const desktopBody = adapter === 'workbuddy-desktop' ? { PageNumber: pageNumber ?? 1, PageSize: 100, ProductCode: 'p_tcaca', Status: [0, 3], PackageEndTimeRangeBegin: fmt(new Date(workbuddyAt)), PackageEndTimeRangeEnd: fmt(new Date(workbuddyAt + 365 * 101 * 86400000)) } : null;
    const desktopHeaders = adapter === 'workbuddy-desktop' ? { 'X-User-Id': project.desktop.uid, ...(project.desktop.domain ? { 'X-Domain': project.desktop.domain } : {}), ...(project.desktop.enterpriseId ? { 'X-Enterprise-Id': project.desktop.enterpriseId, 'X-Tenant-Id': project.desktop.enterpriseId } : {}) } : {};
    if (adapter === 'opencode-zen') desktopHeaders['x-org-id'] = project.console.orgId;
    const zcodeVersion = adapter === 'zcode-device' ? detectZCodeVersion() : null;
    if (adapter === 'zcode-device') Object.assign(desktopHeaders, { 'X-Device-Mid': project.zcode.deviceMid, 'X-ZCode-App-Version': zcodeVersion, 'HTTP-Referer': 'https://zcode.z.ai', 'X-Platform': 'win32', 'X-Os-Category': 'windows' });
    if (cursorGrokGrpc) Object.assign(desktopHeaders, { 'x-grpc-web': '1', 'x-user-agent': 'connect-es/2.2.0' });
    else if (cursorRpc) desktopHeaders['Connect-Protocol-Version'] = '1';
    const cursorBody = cursorEvents ? { teamId: 0, page: Number.isInteger(project?.page) && project.page >= 1 && project.page <= 20 ? project.page : 1, pageSize: Number.isInteger(project?.pageSize) && project.pageSize >= 1 && project.pageSize <= 200 ? project.pageSize : 100 } : cursorRpc && !cursorGrokGrpc ? (part === 'prepaid' ? { limit: 1 } : part === 'xaiToken' ? { purpose: 'XAI_COMMERCE_BEARER_PURPOSE_PREPAID_TOP_UP' } : {}) : null;
    const body = cursorGrokGrpc ? Buffer.from([0x00, 0x00, 0x00, 0x00, 0x02, 0x08, 0x01]) : (routes[adapter].method === 'POST' || cursorRpc || cursorEvents) ? JSON.stringify(cursorBody || desktopBody || (adapter === 'workbuddy-web' ? {} : part === 'bootstrap' ? { metadata: { ideType: 'GEMINI_CLI', pluginType: 'GEMINI' } } : typeof project === 'string' ? { project } : {})) : null;
    const url = organization ? 'https://claude.ai/api/organizations/' + organization + '/usage' : cursorGrokGrpc ? xaiEdge + '/grok_api_v2.GrokBuildBilling/GetGrokCreditsConfig' : part ? routes[adapter].extra[part] : routes[adapter].url;
    const authHeader = cursorRpc ? { Authorization: 'Bearer ' + (cursorGrokGrpc ? xaiBearer : cursorJwt) } : routes[adapter].kind === 'cookie' ? { Cookie: token } : { Authorization: adapter === 'zai-global' ? token : 'Bearer ' + token };
    const userAgent = adapter === 'workbuddy-web' ? project.userAgent : adapter === 'zcode-device' ? 'ZCode/' + zcodeVersion : adapter === 'claude-oauth' ? claudeOAuthUserAgent() : protocolDefaults.quotaUserAgent;
    const request = (body ? post : get)(url, { method: body ? 'POST' : 'GET', headers: { Accept: cursorGrokGrpc ? 'application/grpc-web+proto' : 'application/json', ...desktopHeaders, ...authHeader, 'User-Agent': userAgent, ...(adapter === 'workbuddy-web' ? { Origin: 'https://www.workbuddy.cn', Referer: 'https://www.workbuddy.cn/profile/plans-usage' } : {}), ...(cursorEvents ? { Origin: 'https://cursor.com', Referer: 'https://cursor.com/dashboard' } : {}), ...(adapter === 'claude-oauth' ? { 'anthropic-beta': protocolDefaults.claudeOAuthBetaHeader } : {}), ...(adapter === 'deepseek-web' ? { 'x-client-platform': 'web' } : {}), ...(adapter === 'opencode-web' && part ? { 'x-org-id': project.workspace } : {}), ...(adapter === 'gemini-web' ? { Referer: 'https://gemini.google.com/usage' } : {}), ...(body ? { 'Content-Type': cursorGrokGrpc ? 'application/grpc-web+proto' : 'application/json', 'Content-Length': Buffer.byteLength(body) } : {}) } }, incoming => {
      if (settled) { incoming.destroy(); return; }
      response = incoming;
      const status = incoming.statusCode;
      if (status !== 200) { finish(new Error(status === 401 ? 'PROVIDER_AUTH_REQUIRED' : status === 403 ? 'PROVIDER_ACCESS_DENIED' : status === 429 ? 'PROVIDER_RATE_LIMITED' : status >= 300 && status < 400 ? 'PROVIDER_REDIRECT_REJECTED' : 'PROVIDER_REQUEST_FAILED')); return; }
      incoming.on('data', chunk => { bytes += chunk.length; if (bytes > 512 * 1024) finish(new Error('PROVIDER_OUTPUT_LIMIT')); else chunks.push(chunk); });
      incoming.on('aborted', () => finish(new Error('PROVIDER_REQUEST_FAILED'))); incoming.on('error', () => finish(new Error('PROVIDER_REQUEST_FAILED')));
      incoming.on('end', () => { if (settled) return; try { const text = Buffer.concat(chunks).toString('utf8'); finish(null, quotaJSON(adapter === 'gemini-web' ? text.trim().replace(/^\)\]\}'\s*/, '') : text)); } catch { finish(new Error('PROVIDER_RESPONSE_INVALID')); } });
    });
    const timer = setTimeout(() => finish(new Error('PROVIDER_TIMEOUT')), timeoutMs);
    signal?.addEventListener('abort', abort, { once: true }); request.on('error', () => finish(new Error(signal?.aborted ? 'PROVIDER_CANCELED' : 'PROVIDER_REQUEST_FAILED')));
    if (signal?.aborted) abort();
    if (body && !settled) request.end(body);
  });
}
module.exports = { readProvider, credential, validProject };
