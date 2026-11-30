'use strict';
// Fixed Console device flow verified against anomalyco/opencode 4d59657,
// packages/core/src/plugin/provider/opencode.ts (MIT). No config/model routes.
const https = require('node:https');
const { httpsRequest, abortableDelay } = require('./http-client');
const { quotaUserAgent: QUOTA_USER_AGENT } = require('./protocol-defaults.json');
const ORIGIN = 'https://opencode.ai/console', CLIENT_ID = 'opencode-cli';
function consoleContext(value) { return value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).join(',') === 'orgId' && typeof value.orgId === 'string' && /^(?:wrk_|org_)[A-Za-z0-9_-]{1,100}$/.test(value.orgId) ? { orgId: value.orgId } : undefined; }
function consoleAuthURL(value) { try { const url = new URL(value, ORIGIN + '/'); if (url.origin === 'https://opencode.ai' && !url.username && !url.password && url.pathname.startsWith('/console/') && typeof value === 'string' && value.length <= 16384) return url.href; } catch { /* Fixed own-site URL only. */ } throw Error('PROVIDER_LOGIN_FAILED'); }
const tokenValid = value => typeof value === 'string' && /^[\x21-\x7e]{8,16384}$/.test(value);
function consoleCredentials(token, orgId, now = Date.now()) {
  const context = consoleContext({ orgId });
  if (!context || !tokenValid(token.access_token) || !tokenValid(token.refresh_token) || !Number.isSafeInteger(token.expires_in) || token.expires_in < 1 || token.expires_in > 31 * 86400) throw Error('PROVIDER_RESPONSE_INVALID');
  const expiresAt = new Date(now + token.expires_in * 1000).toISOString();
  return { credential: token.access_token, expiresAt, context: { console: context, deviceGrant: true, oauth: { clientId: CLIENT_ID, refreshToken: token.refresh_token, expiresAt } } };
}
function requestConsole(operation, body, { signal, request = https.request, credential } = {}) {
  const route = { init: '/auth/device/code', poll: '/auth/device/token', orgs: '/api/orgs' }[operation];
  if (!route || operation === 'orgs' && !tokenValid(credential)) return Promise.reject(Error('PROVIDER_ACTION_INVALID'));
  const payload = operation === 'orgs' ? null : JSON.stringify(body);
  return httpsRequest(ORIGIN + route, {
    method: payload ? 'POST' : 'GET',
    headers: { Accept: 'application/json', 'User-Agent': QUOTA_USER_AGENT, ...(credential ? { Authorization: 'Bearer ' + credential } : {}), ...(payload ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(payload) } : {}) },
    body: payload,
    signal,
    request,
    acceptStatus: status => status === 200 || (operation === 'poll' && status === 400),
  });
}
async function loginConsole(signal, open, { send = requestConsole, sleep = abortableDelay, now = Date.now } = {}) {
  if (signal.aborted) throw Error('PROVIDER_CANCELED');
  const init = await send('init', { client_id: CLIENT_ID, supports_org_scope: true }, { signal });
  if (signal.aborted) throw Error('PROVIDER_CANCELED');
  if (!tokenValid(init?.device_code) || !Number.isFinite(init.expires_in) || init.expires_in <= 0 || !Number.isFinite(init.interval) || init.interval <= 0) throw Error('PROVIDER_RESPONSE_INVALID');
  const deadline = now() + Math.min(300000, init.expires_in * 1000); let interval = Math.min(30000, Math.max(1000, init.interval * 1000));
  await open(consoleAuthURL(init.verification_uri_complete));
  while (now() < deadline) {
    await sleep(Math.min(interval, deadline - now()), signal); if (signal.aborted) throw Error('PROVIDER_CANCELED'); if (now() >= deadline) break;
    const token = await send('poll', { grant_type: 'urn:ietf:params:oauth:grant-type:device_code', device_code: init.device_code, client_id: CLIENT_ID }, { signal });
    if (signal.aborted) throw Error('PROVIDER_CANCELED'); if (now() >= deadline) break;
    if (!token || typeof token !== 'object' || Array.isArray(token)) throw Error('PROVIDER_RESPONSE_INVALID');
    if (token.error === 'authorization_pending') continue;
    if (token.error === 'slow_down') { interval = Math.min(30000, interval + 5000); continue; }
    if (token.error) throw Error('PROVIDER_LOGIN_FAILED');
    if (token.org_id != null) return consoleCredentials(token, token.org_id, now());
    const orgs = await send('orgs', null, { signal, credential: token.access_token });
    if (!Array.isArray(orgs) || orgs.length > 100) throw Error('PROVIDER_RESPONSE_INVALID');
    if (orgs.length !== 1) throw Error('PROVIDER_ORGANIZATION_REQUIRED');
    if (signal.aborted) throw Error('PROVIDER_CANCELED'); return consoleCredentials(token, orgs[0].id, now());
  }
  throw Error('PROVIDER_LOGIN_TIMEOUT');
}
module.exports = { loginConsole, consoleContext, consoleAuthURL, consoleCredentials };
