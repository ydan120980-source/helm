'use strict';
// Session spelling follows steipete/CodexBar CursorAppAuth.swift (MIT).
// Windows fixed location verified against ham0806/ai-usage-bar. No browser DB.
const fs = require('node:fs'), path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');
const { readDatabase, query } = require('../m1/sqlite-memory');
const SAFE_STORAGE_PREFIX = 'cursor-safe-storage:v1:';
function cursorContext(value) { return value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).join(',') === 'subject' && typeof value.subject === 'string' && /^[A-Za-z0-9._-]{1,256}$/.test(value.subject) ? { subject: value.subject } : undefined; }
function assertRegularLocalFile(target, maxBytes) {
  for (let part = target; ; part = path.dirname(part)) { if (fs.lstatSync(part).isSymbolicLink()) throw Error(); if (part === path.dirname(part)) break; }
  const stat = fs.statSync(target); if (!stat.isFile() || stat.size > maxBytes) throw Error();
}
function defaultUnprotectDpapi(dpapiBytes) {
  if (process.platform !== 'win32') throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
  const executable = require('./system-tools').windowsPowerShell(process.env);
  const script = '$in=[Console]::In.ReadLine().Trim();if(-not $in){exit 1};Add-Type -AssemblyName System.Security;$b=[Convert]::FromBase64String($in);$u=[System.Security.Cryptography.ProtectedData]::Unprotect($b,$null,[System.Security.Cryptography.DataProtectionScope]::CurrentUser);[Console]::Out.Write([Convert]::ToBase64String($u))';
  const out = execFileSync(executable, ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', script], { input: dpapiBytes.toString('base64') + '\n', encoding: 'utf8', windowsHide: true, timeout: 5000, shell: false });
  return Buffer.from(out.trim(), 'base64');
}
function decryptWindowsSafeStorage(raw, { localStatePath, unprotectDpapi = defaultUnprotectDpapi } = {}) {
  const payload = Buffer.from(raw.slice(SAFE_STORAGE_PREFIX.length), 'base64');
  if (payload.length < 3 + 12 + 16 || payload.subarray(0, 3).toString('ascii') !== 'v10') throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
  if (!localStatePath || !fs.existsSync(localStatePath)) throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
  try {
    assertRegularLocalFile(localStatePath, 4 * 1024 * 1024);
    const localState = JSON.parse(fs.readFileSync(localStatePath, 'utf8'));
    const encryptedKeyB64 = localState?.os_crypt?.encrypted_key;
    if (typeof encryptedKeyB64 !== 'string' || !encryptedKeyB64) throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
    const encryptedKey = Buffer.from(encryptedKeyB64, 'base64');
    if (encryptedKey.length <= 5 || encryptedKey.subarray(0, 5).toString('ascii') !== 'DPAPI') throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
    const masterKey = unprotectDpapi(encryptedKey.subarray(5));
    if (!Buffer.isBuffer(masterKey) || masterKey.length !== 32) throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
    const nonce = payload.subarray(3, 15), tag = payload.subarray(payload.length - 16), ciphertext = payload.subarray(15, payload.length - 16);
    const decipher = crypto.createDecipheriv('aes-256-gcm', masterKey, nonce);
    decipher.setAuthTag(tag);
    return Buffer.concat([decipher.update(ciphertext), decipher.final()]).toString('utf8');
  } catch (error) {
    if (error.message === 'PROVIDER_CREDENTIAL_UNSUPPORTED') throw error;
    throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED', { cause: error });
  }
}
function cursorCredential(raw, now = Date.now(), options = {}) {
  if (raw instanceof Uint8Array) {
    const bytes = Buffer.from(raw); let utf16 = bytes.length % 2 === 0 && bytes.length > 0;
    for (let i = 0; utf16 && i < bytes.length; i += 2) if (!bytes[i] || bytes[i] >= 128 || bytes[i + 1]) utf16 = false;
    raw = bytes.toString(utf16 ? 'utf16le' : 'utf8');
  }
  if (typeof raw === 'string' && raw.startsWith(SAFE_STORAGE_PREFIX)) {
    raw = decryptWindowsSafeStorage(raw, options);
  }
  if (typeof raw === 'string' && /^curs[A-Za-z0-9._-]+$/.test(raw)) throw Error('PROVIDER_CREDENTIAL_UNSUPPORTED');
  if (typeof raw !== 'string' || raw.length > 16000 || !/^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/.test(raw)) throw Error('PROVIDER_CLIENT_CREDENTIAL_MISSING');
  let payload; try { payload = JSON.parse(Buffer.from(raw.split('.')[1], 'base64url').toString('utf8')); } catch { throw Error('PROVIDER_CLIENT_CREDENTIAL_MISSING'); }
  const subject = typeof payload.sub === 'string' ? payload.sub.split('|').at(-1) : null, context = cursorContext({ subject });
  if (!context || !Number.isSafeInteger(payload.exp) || payload.exp <= 0 || payload.exp > 8640000000000) throw Error('PROVIDER_CLIENT_CREDENTIAL_MISSING');
  if (payload.exp * 1000 <= now + 60000) throw Error('PROVIDER_AUTH_REQUIRED');
  return { credential: 'WorkosCursorSessionToken=' + subject + '%3A%3A' + raw, expiresAt: new Date(payload.exp * 1000).toISOString(), context: { cursor: context } };
}
async function readCursor(environment, signal, options = {}) {
  if (signal.aborted) throw Error('PROVIDER_CANCELED');
  const file = path.join(environment.appData, 'Cursor/User/globalStorage/state.vscdb');
  const localStatePath = path.join(environment.appData, 'Cursor/Local State');
  try {
    for (const target of [file, file + '-wal']) {
      if (!fs.existsSync(target)) { if (target === file) throw Error(); continue; }
      assertRegularLocalFile(target, 64 * 1024 * 1024);
    }
    const raw = await readDatabase(file, { reads: 0 }, db => query(db, "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken' LIMIT 1")[0]?.value ?? query(db, "SELECT value FROM ItemTable WHERE key = 'cursorAuth/cachedAccessToken' LIMIT 1")[0]?.value);
    if (signal.aborted) throw Error('PROVIDER_CANCELED');
    return cursorCredential(raw, Date.now(), { localStatePath, ...options });
  } catch (error) { throw Error(['PROVIDER_AUTH_REQUIRED', 'PROVIDER_CANCELED', 'PROVIDER_CREDENTIAL_UNSUPPORTED'].includes(error.message) ? error.message : 'PROVIDER_CLIENT_CREDENTIAL_MISSING', { cause: error }); }
}
module.exports = { readCursor, cursorCredential, cursorContext, decryptWindowsSafeStorage };
