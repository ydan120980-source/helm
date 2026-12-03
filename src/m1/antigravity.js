'use strict';
// Antigravity (Google) local conversations, under each product's directory:
//   <product>/brain/<conversation>/.system_generated/logs/transcript_full.jsonl
//   <product>/conversations/<conversation>.db
//   <product>/conversation_summaries.db
// Usage per model call comes from the transcript's PLANNER_RESPONSE rows: uncached
// input, output and cache reads, as disjoint buckets. The transcript carries no
// model; the conversation database records one generation per call (gen_metadata,
// ordered by idx), whose field 1.19 is the model ID. Only that field is decoded.
// The working directory is the conversation's single workspace URI in the summary
// database; only conversation_id and workspace_uris are read there.
// Contract: AGENT-INTEGRATION-CONTRACT-20261005.md, section "Antigravity".
const fs = require('node:fs');
const path = require('node:path');
const { fileURLToPath } = require('node:url');
const sessions = require('./sessions');
const { normalize, number } = require('./normalize');
const { readDatabase, query } = require('./sqlite-memory');
const { gitCommonDirSync, normalizePath: normalizeWorkspacePath } = require('./project-workspace');
const FULL = 'transcript_full.jsonl', PLAIN = 'transcript.jsonl';
const ENTRY = { antigravity: 'desktop', 'antigravity-ide': 'desktop', 'antigravity-cli': 'cli' };
function locate(file) {
  const conversation = path.dirname(path.dirname(path.dirname(file))), product = path.dirname(path.dirname(conversation));
  return { id: path.basename(conversation), product: path.basename(product), database: path.join(product, 'conversations', path.basename(conversation) + '.db'), summaries: path.join(product, 'conversation_summaries.db') };
}
// Both transcripts list the same model calls; the full one is read when present.
function canonical(files) {
  const listed = new Set(files);
  return files.filter(file => !(path.basename(file) === PLAIN && listed.has(path.join(path.dirname(file), FULL))));
}
function allowed(file) {
  const parts = file.split(path.sep);
  return [FULL, PLAIN].includes(parts.at(-1)) && parts.at(-2) === 'logs' && parts.at(-3) === '.system_generated' && parts.at(-5) === 'brain';
}
// Protocol buffer wire format: field number -> values (varints as numbers,
// length-delimited fields as bytes). Malformed input throws.
function message(bytes) {
  const fields = new Map(); let i = 0;
  const varint = () => { let value = 0, scale = 1; for (let n = 0; n < 10; n++) { if (i >= bytes.length) throw new Error('ANTIGRAVITY_METADATA_INVALID'); const byte = bytes[i++]; value += (byte & 127) * scale; if (!(byte & 128)) return value; scale *= 128; } throw new Error('ANTIGRAVITY_METADATA_INVALID'); };
  while (i < bytes.length) {
    const key = varint(), field = Math.floor(key / 8), wire = key % 8; let value;
    if (wire === 0) value = varint();
    else if (wire === 2) { const length = varint(); if (i + length > bytes.length) throw new Error('ANTIGRAVITY_METADATA_INVALID'); value = bytes.subarray(i, i + length); i += length; }
    else if (wire === 1 || wire === 5) { i += wire === 1 ? 8 : 4; continue; }
    else throw new Error('ANTIGRAVITY_METADATA_INVALID');
    if (!fields.has(field)) fields.set(field, []);
    fields.get(field).push(value);
  }
  if (i !== bytes.length) throw new Error('ANTIGRAVITY_METADATA_INVALID');
  return fields;
}
function durationRawMs(fields, field) {
  const bytes = fields.get(field)?.[0];
  if (!(bytes instanceof Uint8Array)) return null;
  try {
    const inner = message(bytes);
    const secs = typeof inner.get(1)?.[0] === 'number' ? inner.get(1)[0] : 0;
    const nanos = typeof inner.get(2)?.[0] === 'number' ? inner.get(2)[0] : 0;
    const ms = Math.round(secs * 1000 + nanos / 1e6);
    return Number.isFinite(ms) && ms >= 0 && ms <= Number.MAX_SAFE_INTEGER ? ms : null;
  } catch { return null; }
}
function clampTimingMs(ms) {
  return ms >= 1 ? Math.min(ms, 3_600_000) : null;
}
// The model ID, timing, reasoning tokens and last_step_index of a generation; undefined for a well-formed
// generation without one (a failed attempt such as 429 RESOURCE_EXHAUSTED), null when the row cannot be decoded.
function metaOf(blob) {
  try {
    const generation = message(blob).get(1)?.[0];
    if (!(generation instanceof Uint8Array)) return null;
    const fields = message(generation), name = fields.get(19)?.[0];
    if (!(name instanceof Uint8Array)) return undefined;
    const f11 = durationRawMs(fields, 11), f12 = durationRawMs(fields, 12);
    const durationMs = f11 !== null && f12 !== null ? clampTimingMs(f11 + f12) : f11 !== null ? clampTimingMs(f11) : f12 !== null ? clampTimingMs(f12) : null;
    const ftCandidate = f11 !== null ? clampTimingMs(f11) : null;
    const firstTokenMs = ftCandidate !== null && (durationMs === null || ftCandidate <= durationMs) ? ftCandidate : null;
    let reasoningTokens = null;
    const f4 = fields.get(4)?.[0];
    if (f4 instanceof Uint8Array) {
      try {
        const r = message(f4).get(9)?.[0];
        if (typeof r === 'number' && Number.isSafeInteger(r) && r >= 0) reasoningTokens = r;
      } catch {}
    }
    let lastStepIndex = null;
    for (const entry of fields.get(20) || []) {
      if (!(entry instanceof Uint8Array)) continue;
      try {
        const kv = message(entry), k = kv.get(1)?.[0];
        if (!(k instanceof Uint8Array) || Buffer.from(k).toString('utf8') !== 'last_step_index') continue;
        const v = kv.get(2)?.[0];
        if (v instanceof Uint8Array) {
          const text = Buffer.from(v).toString('utf8').trim();
          if (/^\d+$/.test(text)) {
            const idx = Number(text);
            if (Number.isSafeInteger(idx) && idx >= 0) { lastStepIndex = idx; break; }
          }
        }
      } catch {}
    }
    return { model: Buffer.from(name).toString('utf8'), firstTokenMs, durationMs, reasoningTokens, lastStepIndex };
  } catch { return null; }
}
// One model per recorded generation, in call order; null when the database is
// missing or unreadable. Failed attempts are left out; an undecodable row stays in
// the list so the counts disagree instead of shifting every later pairing.
async function models(file, audit) {
  const { database } = locate(file);
  if (!fs.existsSync(database)) return null;
  try { return await readDatabase(database, audit, db => query(db, 'SELECT data FROM gen_metadata ORDER BY idx').map(row => metaOf(Buffer.from(row.data))).filter(meta => meta !== undefined)); }
  catch { return null; }
}
function mainRepoRootFromCommonDir(commonDir) {
  if (!commonDir || typeof commonDir !== 'string') return null;
  if (path.basename(commonDir).toLowerCase() !== '.git') return null;
  const parent = path.dirname(commonDir);
  try { return fs.statSync(parent).isDirectory() ? parent : null; } catch { return null; }
}
function resolveWorkspaceUris(uris) {
  if (!Array.isArray(uris)) return null;
  const paths = [];
  for (const uri of uris) {
    if (typeof uri !== 'string' || !uri.startsWith('file://')) continue;
    try {
      const local = fileURLToPath(uri);
      if (local && !paths.some(p => p.toLowerCase() === local.toLowerCase())) paths.push(local);
    } catch { /* ignore malformed URI */ }
  }
  if (!paths.length) return null;
  if (paths.length === 1) return paths[0];
  const commonDirs = [];
  for (const dir of paths) {
    try {
      if (!fs.statSync(dir).isDirectory()) continue;
      const { commonDir } = gitCommonDirSync(dir);
      if (commonDir && !commonDirs.includes(commonDir)) commonDirs.push(commonDir);
    } catch { /* ignore missing directory */ }
  }
  if (commonDirs.length === 1) {
    const mainRoot = mainRepoRootFromCommonDir(commonDirs[0]);
    if (mainRoot) {
      const mainNorm = normalizeWorkspacePath(mainRoot);
      const matched = paths.find(p => normalizeWorkspacePath(p) === mainNorm);
      return matched || mainRoot;
    }
  }
  const existing = paths.find(p => { try { return fs.statSync(p).isDirectory(); } catch { return false; } });
  return existing || paths[0];
}
// The conversation's working directory and its own title from conversation_summaries;
// the preview column is never read.
async function workspace(file, audit) {
  const { id, summaries } = locate(file), none = { cwd: null, title: null };
  if (!/^[\w-]{1,80}$/.test(id) || !fs.existsSync(summaries)) return none;
  try {
    const rows = await readDatabase(summaries, audit, db => { const columns = new Set(query(db, 'PRAGMA table_info("conversation_summaries")').map(row => row.name)); return query(db, "SELECT workspace_uris" + (columns.has('title') ? ', title' : '') + " FROM conversation_summaries WHERE conversation_id = '" + id + "'"); });
    if (rows.length !== 1) return none;
    let cwd = null;
    try { cwd = resolveWorkspaceUris(JSON.parse(rows[0].workspace_uris)); } catch { cwd = null; }
    return { cwd, title: typeof rows[0].title === 'string' ? rows[0].title : null };
  } catch { return none; }
}
function decodeAgQuoted(raw) {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try { const inner = JSON.parse(trimmed); if (typeof inner === 'string' && inner.trim()) return inner.trim(); } catch { /* keep raw */ }
  }
  return trimmed;
}
const AG_SENDER_RE = /\[Message\][^\n]*?\bsender=([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})(?:\s|$)/;
const AG_CONV_ID_RE = /(?:"conversationId"|"conversation_id"|conversationId|Conversation ID)\s*[:=]\s*"?([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})/;
const AG_UUID_RE = /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/;
function extractAgMessageRole(content) {
  const idx = content.indexOf('content=');
  if (idx < 0) return null;
  const line = content.slice(idx + 8).split(/\r?\n/).map(s => s.trim()).find(s => s && !s.startsWith('</SYSTEM_MESSAGE>'));
  if (!line) return null;
  const cleaned = line.replace(/^[#*\->\s]+/, '').trim();
  return cleaned ? [...cleaned].slice(0, 64).join('') : null;
}

async function parse(objects, file, salt, audit) {
  const { id, product } = locate(file);
  const deduped = new Map();
  let hasUserInput = false, childParentId = null, childRoleHint = null, sendMsgRecipient = null;
  const pendingSpawns = [], spawnedChildren = [];
  for (const row of objects) {
    if (!row || typeof row !== 'object') continue;
    if (row.type === 'USER_INPUT') { hasUserInput = true; continue; }
    if (row.type === 'SYSTEM_MESSAGE') {
      if (!hasUserInput && !childParentId && typeof row.content === 'string') {
        const m = AG_SENDER_RE.exec(row.content);
        if (m && m[1] !== id) { childParentId = m[1]; childRoleHint = extractAgMessageRole(row.content); }
      }
      continue;
    }
    if (row.type === 'GENERIC') {
      if (pendingSpawns.length && typeof row.content === 'string') {
        const m = AG_CONV_ID_RE.exec(row.content);
        if (m && m[1] !== id) {
          const [, role] = pendingSpawns.shift();
          spawnedChildren.push([m[1], role]);
        }
      }
      continue;
    }
    if (row.type !== 'PLANNER_RESPONSE') continue;
    if (Array.isArray(row.tool_calls)) {
      for (const call of row.tool_calls) {
        if (call?.name === 'invoke_subagent') {
          const role = decodeAgQuoted(call.args?.Role) ?? decodeAgQuoted(call.args?.TypeName);
          pendingSpawns.push([call.name, role]);
        } else if (call?.name === 'send_message' && !sendMsgRecipient) {
          const rec = decodeAgQuoted(call.args?.Recipient);
          if (rec && AG_UUID_RE.test(rec) && rec !== id) sendMsgRecipient = rec;
        }
      }
    }
    if (number(row.input_tokens) !== null && Number.isSafeInteger(row.step_index)) {
      deduped.set(row.step_index, row);
    }
  }
  if (hasUserInput) {
    childParentId = null;
    childRoleHint = null;
  } else {
    if (childParentId && spawnedChildren.some(([cid]) => cid === childParentId)) {
      childParentId = null;
      childRoleHint = null;
    }
    if (!childParentId && sendMsgRecipient && !spawnedChildren.some(([cid]) => cid === sendMsgRecipient)) {
      childParentId = sendMsgRecipient;
    }
  }
  const calls = [...deduped.values()].sort((a, b) => a.step_index - b.step_index);
  const metas = calls.length ? await models(file, audit) : null;
  const pairedByLen = Array.isArray(metas) && metas.length === calls.length;
  const byStep = new Map();
  if (Array.isArray(metas)) {
    for (const meta of metas) {
      if (meta && meta.lastStepIndex !== null) {
        const target = meta.lastStepIndex + 1;
        byStep.set(target, byStep.has(target) ? null : meta);
      }
    }
  }
  let anyMissingModel = false;
  const records = calls.flatMap((call, index) => {
    const slotMeta = pairedByLen ? metas[index] : null;
    const stepMeta = byStep.get(call.step_index);
    const meta = stepMeta || (slotMeta && slotMeta.lastStepIndex === null ? slotMeta : null);
    const direct = typeof call.model === 'string' && call.model.length > 0 ? call.model : null;
    const model = direct || (meta?.model ? meta.model : null) || 'unknown';
    if (!direct && !meta?.model && (!pairedByLen || slotMeta)) anyMissingModel = true;
    const usage = { input_tokens: call.input_tokens, output_tokens: call.output_tokens, cached_input_tokens: call.cache_read_tokens };
    if (meta && meta.reasoningTokens !== null) {
      const out = number(call.output_tokens);
      if (out === null || meta.reasoningTokens <= out) usage.reasoning_output_tokens = meta.reasoningTokens;
    }
    const record = normalize('antigravity', usage,
      { id: id + ':' + call.step_index, session: id, model, time: call.created_at, entry: ENTRY[product] || 'unknown', ...(meta?.durationMs ? { durationMs: meta.durationMs } : {}), ...(meta?.firstTokenMs ? { firstTokenMs: meta.firstTokenMs } : {}) }, salt, 'exclusive');
    if (record && typeof record.inputUncached === 'number') record.requestInputTokens = record.inputUncached + (record.cacheRead ?? 0);
    return record ? [record] : [];
  });
  if (calls.length && anyMissingModel) records.warnings = ['ANTIGRAVITY_MODEL_UNPAIRED'];
  const place = (calls.length || spawnedChildren.length) ? await workspace(file, audit) : null;
  const outSessions = [];
  if (place && calls.length) {
    let entry = sessions.observe('antigravity', id, place.cwd, salt, place.title);
    if (entry && childParentId) entry = sessions.withSubagent(entry, 'antigravity', childParentId, childRoleHint, salt);
    else if (entry && hasUserInput) entry = { ...entry, isSubagent: false };
    if (entry) outSessions.push(entry);
  }
  if (place) {
    for (const [childId, role] of spawnedChildren) {
      const childEntry = sessions.observe('antigravity', childId, place.cwd, salt, null);
      if (childEntry) outSessions.push(sessions.withSubagent(childEntry, 'antigravity', id, role, salt));
    }
  }
  records.sessions = outSessions;
  return records;
}
module.exports = { allowed, canonical, companions: file => { const { database, summaries } = locate(file); return [database, summaries]; }, message, parse };
