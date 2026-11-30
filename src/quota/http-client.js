'use strict';
// Canonical bounded HTTPS request + abortable delay for fixed provider endpoints.
const https = require('node:https');

function defaultStatusError(status) {
  if (status === 401) return 'PROVIDER_AUTH_REQUIRED';
  if (status === 403) return 'PROVIDER_ACCESS_DENIED';
  if (status === 429) return 'PROVIDER_RATE_LIMITED';
  if (status >= 300 && status < 400) return 'PROVIDER_REDIRECT_REJECTED';
  return 'PROVIDER_REQUEST_FAILED';
}

function httpsRequest(url, {
  method = 'GET',
  headers = {},
  body = null,
  signal,
  timeoutMs = 15000,
  maxBytes = 524288,
  request = https.request,
  endRequest = true,
  acceptStatus = status => status === 200,
  statusError = defaultStatusError,
  parse = text => JSON.parse(text),
} = {}) {
  if (signal?.aborted) return Promise.reject(new Error('PROVIDER_CANCELED'));
  return new Promise((resolve, reject) => {
    let req, response, settled = false, bytes = 0;
    const chunks = [];
    const finish = (error, value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', abort);
      if (error) { req?.destroy?.(); response?.destroy?.(); reject(error); }
      else resolve(value);
    };
    const abort = () => finish(new Error('PROVIDER_CANCELED'));
    const timer = setTimeout(() => finish(new Error('PROVIDER_TIMEOUT')), timeoutMs);
    try {
      req = request(url, { method, headers }, incoming => {
        if (settled) { incoming.destroy(); return; }
        response = incoming;
        if (!acceptStatus(incoming.statusCode)) { finish(new Error(statusError(incoming.statusCode))); return; }
        incoming.on('data', chunk => {
          bytes += chunk.length;
          if (bytes > maxBytes) finish(new Error('PROVIDER_OUTPUT_LIMIT'));
          else chunks.push(chunk);
        });
        incoming.on('error', () => finish(new Error('PROVIDER_REQUEST_FAILED')));
        incoming.on('aborted', () => finish(new Error('PROVIDER_REQUEST_FAILED')));
        incoming.on('end', () => {
          if (settled) return;
          try { finish(null, parse(Buffer.concat(chunks).toString('utf8'))); }
          catch { finish(new Error('PROVIDER_RESPONSE_INVALID')); }
        });
      });
    } catch { finish(new Error('PROVIDER_REQUEST_FAILED')); return; }
    req.on('error', () => finish(new Error(signal?.aborted ? 'PROVIDER_CANCELED' : 'PROVIDER_REQUEST_FAILED')));
    signal?.addEventListener('abort', abort, { once: true });
    if (signal?.aborted) abort();
    if (!settled) {
      if (body !== null && body !== undefined) req.end(body);
      else if (endRequest) req.end();
    }
  });
}

function abortableDelay(ms, signal, errorCode = 'PROVIDER_CANCELED') {
  return new Promise((resolve, reject) => {
    const abort = () => { clearTimeout(timer); reject(new Error(errorCode)); };
    const timer = setTimeout(() => { signal?.removeEventListener('abort', abort); resolve(); }, ms);
    signal?.addEventListener('abort', abort, { once: true });
    if (signal?.aborted) abort();
  });
}

module.exports = { httpsRequest, abortableDelay, defaultStatusError };
