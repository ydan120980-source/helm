'use strict';
const https = require('node:https');
const { httpsRequest } = require('./http-client');
const { quotaUserAgent: QUOTA_USER_AGENT } = require('./protocol-defaults.json');
const { normalizeCredential } = require('./provider-credentials');
// OAuth renewal is distinct from quota GET. Only app-owned official CLI grants
// enter here; imported external CLI refresh tokens are never copied or rotated.
async function renewOAuth(adapter, refreshToken, grant, { signal, post = https.request, timeoutMs = 15000 } = {}) {
  const url = { 'claude-oauth': 'https://platform.claude.com/v1/oauth/token', 'gemini-code-assist': 'https://oauth2.googleapis.com/token', 'opencode-zen': 'https://opencode.ai/console/auth/device/token' }[adapter];
  if (!url || !normalizeCredential(adapter, refreshToken) || !grant || typeof grant.clientId !== 'string' || !/^[A-Za-z0-9_.:-]{8,256}$/.test(grant.clientId) || grant.clientSecret !== undefined && (typeof grant.clientSecret !== 'string' || !/^[\x21-\x7e]{8,256}$/.test(grant.clientSecret))) throw new Error('PROVIDER_ACTION_INVALID');
  if (signal?.aborted) throw new Error('PROVIDER_CANCELED');
  if (adapter === 'opencode-zen' && (grant.clientId !== 'opencode-cli' || !require('./opencode-console-login').consoleContext({ orgId: grant.orgId }))) throw new Error('PROVIDER_ACTION_INVALID');
  const fields = { grant_type: 'refresh_token', refresh_token: refreshToken, client_id: grant.clientId, ...(grant.clientSecret ? { client_secret: grant.clientSecret } : {}) };
  const body = adapter === 'opencode-zen' ? JSON.stringify(fields) : new URLSearchParams(fields).toString();
  const value = await httpsRequest(url, {
    method: 'POST',
    headers: { Accept: 'application/json', 'Content-Type': adapter === 'opencode-zen' ? 'application/json' : 'application/x-www-form-urlencoded', 'Content-Length': Buffer.byteLength(body), 'User-Agent': QUOTA_USER_AGENT },
    body,
    signal,
    timeoutMs,
    maxBytes: 65536,
    request: post,
    statusError: status => status === 400 || status === 401 ? 'PROVIDER_AUTH_REQUIRED' : status === 429 ? 'PROVIDER_RATE_LIMITED' : status >= 300 && status < 400 ? 'PROVIDER_REDIRECT_REJECTED' : 'PROVIDER_REQUEST_FAILED',
  });
  const credential = normalizeCredential(adapter, value?.access_token);
  if (adapter === 'opencode-zen' && value?.org_id != null && value.org_id !== grant.orgId) throw new Error('PROVIDER_CLIENT_ACCOUNT_CHANGED');
  if (!credential || !Number.isSafeInteger(value?.expires_in) || value.expires_in < 1 || value.expires_in > 31 * 86400 || value.refresh_token !== undefined && !normalizeCredential(adapter, value.refresh_token)) throw new Error('PROVIDER_RESPONSE_INVALID');
  return { credential, expiresAt: new Date(Date.now() + value.expires_in * 1000).toISOString(), refreshToken: value.refresh_token || refreshToken };
}
module.exports = { renewOAuth };
