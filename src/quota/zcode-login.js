'use strict';
// Device authorization protocol adapted from XDTrees/dsh-xdpool 2def4d0
// vendor/channel-pack (MIT; upstream iJetLi/deepseek-harness-codearts).
const https = require('node:https');
const { httpsRequest, abortableDelay } = require('./http-client');
const { randomBytes, randomUUID } = require('node:crypto');
const { detectZCodeVersion } = require('./system-tools');
const ORIGIN = 'https://zcode.z.ai', VERSION = detectZCodeVersion();
function zcodeContext(value) { return value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).sort().join(',') === 'deviceMid,userId' && /^[a-f0-9-]{36}$/.test(value.deviceMid || '') && typeof value.userId === 'string' && /^[A-Za-z0-9._|@-]{1,256}$/.test(value.userId) ? { deviceMid: value.deviceMid, userId: value.userId } : undefined; }
function authURL(value) { try { const url = new URL(value); if (url.protocol === 'https:' && !url.username && !url.password && !url.port && value.length <= 16384 && ['zcode.z.ai', 'open.bigmodel.cn', 'bigmodel.cn', 'z.ai', 'chat.z.ai'].includes(url.hostname)) return url.href; } catch { /* Untrusted response URL. */ } throw Error('PROVIDER_LOGIN_FAILED'); }
function requestJSON(operation, secret, body, { signal, request = https.request } = {}) {
  if (operation !== 'init' && !/^poll\/[A-Za-z0-9_-]{1,256}$/.test(operation) || typeof secret !== 'string' || !/^[a-f0-9]{64}$/.test(secret)) return Promise.reject(Error('PROVIDER_ACTION_INVALID'));
  const payload = operation === 'init' ? JSON.stringify(body) : null;
  return httpsRequest(ORIGIN + '/api/v1/oauth/cli/' + operation, {
    method: payload ? 'POST' : 'GET',
    headers: { Accept: 'application/json', Authorization: 'Bearer ' + secret, 'User-Agent': 'ZCode/' + VERSION, 'X-ZCode-App-Version': VERSION, 'HTTP-Referer': ORIGIN, 'X-Platform': 'win32', ...(payload ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(payload) } : {}) },
    body: payload,
    signal,
    request,
    statusError: status => status >= 300 && status < 400 ? 'PROVIDER_REDIRECT_REJECTED' : status === 429 ? 'PROVIDER_RATE_LIMITED' : status === 401 || status === 403 ? 'PROVIDER_AUTH_REQUIRED' : 'PROVIDER_REQUEST_FAILED',
  });
}
async function loginZcode(signal, open, { send = requestJSON, sleep = abortableDelay, now = Date.now } = {}) {
  const stageRequest = async (operation, ...args) => { try { return await send(operation, ...args); } catch (error) { if (error.message === 'PROVIDER_REQUEST_FAILED') throw Error(operation === 'init' ? 'PROVIDER_ZCODE_INIT_FAILED' : 'PROVIDER_ZCODE_POLL_FAILED', { cause: error }); throw error; } };
  if (signal.aborted) throw Error('PROVIDER_CANCELED'); const secret = randomBytes(32).toString('hex'), init = await stageRequest('init', secret, { provider: 'bigmodel' }, { signal }), flow = init?.data;
  if (init?.code !== 0 || !/^[A-Za-z0-9_-]{1,256}$/.test(flow?.flow_id || '')) throw Error('PROVIDER_RESPONSE_INVALID');
  const url = authURL(flow.authorize_url), expires = typeof flow.expires_at === 'number' && Number.isFinite(flow.expires_at) ? flow.expires_at * 1000 : now() + 300000, deadline = Math.min(now() + 300000, expires);
  if (deadline <= now()) throw Error('PROVIDER_LOGIN_TIMEOUT');
  if (signal.aborted) throw Error('PROVIDER_CANCELED'); await open(url);
  const interval = typeof flow.poll_interval_sec === 'number' && Number.isFinite(flow.poll_interval_sec) ? Math.min(10000, Math.max(1000, flow.poll_interval_sec * 1000)) : 2000;
  while (now() < deadline) {
    await sleep(Math.min(interval, deadline - now()), signal); if (signal.aborted) throw Error('PROVIDER_CANCELED'); if (now() >= deadline) break;
    const result = await stageRequest('poll/' + flow.flow_id, secret, null, { signal });
    if (result?.code !== 0 || !result.data) throw Error('PROVIDER_RESPONSE_INVALID');
    if (result.data.status === 'pending') continue;
    if (result.data.status === 'failed') throw Error('PROVIDER_LOGIN_FAILED');
    const data = result.data, userId = data.user?.user_id || data.user?.id;
    if (data.status !== 'ready' || typeof data.token !== 'string' || !/^[A-Za-z0-9_.-]{8,16384}$/.test(data.token) || !zcodeContext({ userId, deviceMid: '11111111-2222-4333-8444-555555555555' })) throw Error('PROVIDER_RESPONSE_INVALID');
    if (signal.aborted) throw Error('PROVIDER_CANCELED');
    let expiresAt = null; try { const exp = JSON.parse(Buffer.from(data.token.split('.')[1], 'base64url')).exp; if (Number.isSafeInteger(exp) && exp > 0 && exp < 8640000000000) { if (exp * 1000 <= now()) throw Error('PROVIDER_AUTH_REQUIRED'); expiresAt = new Date(exp * 1000).toISOString(); } } catch (error) { if (error.message === 'PROVIDER_AUTH_REQUIRED') throw error; }
    return { credential: data.token, expiresAt, context: { zcode: { userId, deviceMid: randomUUID() } } };
  }
  throw Error('PROVIDER_LOGIN_TIMEOUT');
}
module.exports = { loginZcode, zcodeContext, requestJSON, authURL, VERSION };
