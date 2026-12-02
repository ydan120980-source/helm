'use strict';
const { fileURLToPath } = require('node:url');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { SOURCES, filesUnder, readBytes, projectRoot, threadIndexes, codexStateDbs, threadNames } = require('./policy');
const { readDatabase, query } = require('./sqlite-memory');
const { normalize, number, parseTsMs, timingMs } = require('./normalize');
const extended = require('./extended-sources');
const antigravity = require('./antigravity');
const batch1 = require('./batch1-sources');
const extra = require('./batch1-extra-sources');
const {selectUsageSnapshot,keepIdentity} = require('./usage-snapshot');
const sessions = require('./sessions');
// Claude Code writes synthetic error, refusal and interrupt records with a null speed and
// zero tokens (usage_wire.rs:92 in ccusage records the same rule). They carry no model work,
// so they must be dropped before the turn anchor is consumed — otherwise they eat the anchor
// and the real answer after them loses its duration. A zero-token record whose iterations do
// carry usage is a different thing: a real answer whose top-level counters stayed at zero.
function claudeIterationUsage(usage) {
  if (!Array.isArray(usage.iterations)) return null;
  let input = 0, output = 0, read = 0, write = 0, saw = false;
  for (const iteration of usage.iterations) {
    if (!iteration || typeof iteration !== 'object' || Array.isArray(iteration)) continue;
    for (const [field, value] of [['input', iteration.input_tokens], ['output', iteration.output_tokens], ['read', iteration.cache_read_input_tokens]]) {
      if (Number.isSafeInteger(value) && value > 0) { saw = true; if (field === 'input') input += value; else if (field === 'output') output += value; else read += value; }
    }
    const split = iteration.cache_creation;
    let splitWrite = 0, sawSplit = false;
    if (split && typeof split === 'object') {
      for (const value of [split.ephemeral_5m_input_tokens, split.ephemeral_1h_input_tokens]) if (Number.isSafeInteger(value) && value >= 0) { sawSplit = true; if (value > 0) { saw = true; splitWrite += value; } }
    }
    if (sawSplit && splitWrite > 0) write += splitWrite;
    else if (Number.isSafeInteger(iteration.cache_creation_input_tokens) && iteration.cache_creation_input_tokens > 0) {
      saw = true; write += iteration.cache_creation_input_tokens;
    }
  }
  return saw ? { input, output, read, write } : null;
}
function claudeSynthetic(message) {
  const usage = message.usage;
  if (!usage) return true;
  if (typeof message.model === 'string' && message.model.trim().toLowerCase() === '<synthetic>') return true;
  // null in a guarded member is the explicit "this record is not real work" signal.
  if (usage.speed === null) return true;
  const zero = !(usage.input_tokens > 0) && !(usage.output_tokens > 0) && !(usage.cache_read_input_tokens > 0) && !(usage.cache_creation_input_tokens > 0);
  // Zero tokens alone is not enough: a record whose iterations or nested cache_creation carry usage is real.
  const split = usage.cache_creation;
  const hasSplit = split && typeof split === 'object' && !Array.isArray(split) && ((split.ephemeral_5m_input_tokens > 0) || (split.ephemeral_1h_input_tokens > 0));
  return zero && claudeIterationUsage(usage) === null && !hasSplit;
}
// The top-level counters normally carry the usage, but a real answer can leave them at zero
// and put the counts in its iterations instead. Prefer the top level when it reports
// anything, otherwise fall back to the iteration sums.
function claudeUsage(usage) {
  const reported = (usage.input_tokens > 0) || (usage.output_tokens > 0) || (usage.cache_read_input_tokens > 0) || (usage.cache_creation_input_tokens > 0);
  if (reported) return usage;
  const iterations = claudeIterationUsage(usage);
  if (iterations) {
    return { ...usage, input_tokens: iterations.input, output_tokens: iterations.output, cache_read_input_tokens: iterations.read, cache_creation_input_tokens: iterations.write };
  }
  const split = usage.cache_creation;
  if (split && typeof split === 'object') {
    const w5 = Number.isSafeInteger(split.ephemeral_5m_input_tokens) && split.ephemeral_5m_input_tokens > 0 ? split.ephemeral_5m_input_tokens : 0;
    const w1 = Number.isSafeInteger(split.ephemeral_1h_input_tokens) && split.ephemeral_1h_input_tokens > 0 ? split.ephemeral_1h_input_tokens : 0;
    if (w5 + w1 > 0) return { ...usage, cache_creation_input_tokens: w5 + w1 };
  }
  return usage;
}
function claudeCacheWrite1h(usage) {
  if (Array.isArray(usage.iterations)) {
    let sum = 0, saw = false;
    for (const iteration of usage.iterations) {
      const value = iteration?.cache_creation?.ephemeral_1h_input_tokens;
      if (Number.isSafeInteger(value) && value >= 0) { saw = true; sum += value; }
    }
    if (saw) return sum;
  }
  const value = usage.cache_creation?.ephemeral_1h_input_tokens;
  return Number.isSafeInteger(value) && value > 0 ? value : 0;
}
// Codex emits estimate token_count snapshots whose five token buckets are all zero
// while total_tokens still carries an earlier count (CodexRawUsage::is_empty in
// ccusage excludes total_tokens). Dropping them avoids 0-token total-mismatch rows.
function isCodexUsageEmpty(usage) {
  const input = number(usage.input_tokens), output = number(usage.output_tokens);
  if (input === null || output === null) return false;
  return input === 0 && output === 0 &&
    (number(usage.cached_input_tokens ?? usage.cache_read_input_tokens) ?? 0) === 0 &&
    (number(usage.cache_write_input_tokens) ?? 0) === 0 &&
    (number(usage.reasoning_output_tokens) ?? 0) === 0;
}
function normalizeCodexServiceTier(value) {
  if (typeof value !== 'string') return null;
  const name = value.trim().toLowerCase();
  if (name === 'default' || name === 'standard') return 'standard';
  if (name === 'fast' || name === 'priority') return 'fast';
  if (name === 'flex' || name === 'ultrafast') return name;
  return null;
}
const CODEX_AUTO_REVIEW_FALLBACKS = require('./model-rules.json').codexAutoReviewFallbacks;
function resolveCodexModel(model, tsMs) {
  if (model !== 'codex-auto-review') return model;
  if (!Number.isFinite(tsMs)) return 'gpt-5';
  const date = new Date(tsMs).toISOString().slice(0, 10);
  for (const [releasedOn, target] of CODEX_AUTO_REVIEW_FALLBACKS) {
    if (releasedOn <= date) return target;
  }
  return 'gpt-5';
}
// Sources whose session ID and working directory have a recorded basis (SESSIONS-LAYER1).
const SESSION_SOURCES = new Set(['codex', 'claude', 'opencode', 'mimo', 'workbuddy', 'gemini', 'deepseek']);
function createCodexParser(salt, fallbackSession) {
  const records = [], context = { session: fallbackSession, model: 'unknown', entry: 'unknown', serviceTier: null };
  const laneSignatures = new Map(), seen = new Map(), seenResponseIds = new Set();
  const note = (session, cwd, name = null) => { const entry = sessions.observe('codex', session, cwd, salt, name); if (entry) sessions.merge(seen, [entry]); };
  let previous = null, previousSignature = null, seenTur = false, turnStartMs = null, firstTokenMs = null;
  const pushObject = obj => {
    if (!obj || typeof obj !== 'object') return;
    const p = obj.payload || {};
    const rowTsMs = parseTsMs(obj.timestamp);
    if (obj.type === 'session_meta') {
      context.session = p.id || context.session;
      context.provider = p.model_provider;
      const origin = String(p.originator || p.source || '');
      context.entry = /desktop|vscode|app/i.test(origin) ? 'desktop' : /cli/i.test(origin) ? 'cli' : 'unknown';
      context.fork = Boolean(p.forked_from_id || p.forked_from);
      context.canonicalSession = p.forked_from_id || p.forked_from || context.session;
      if (p.id) {
        let entry = sessions.observe('codex', p.id, p.cwd, salt, null);
        const subSpawn = p.source?.subagent?.thread_spawn ?? p.source?.subagent;
        const parentTid = (typeof subSpawn?.parent_thread_id === 'string' ? subSpawn.parent_thread_id : typeof subSpawn?.parentThreadId === 'string' ? subSpawn.parentThreadId : typeof p.parent_thread_id === 'string' ? p.parent_thread_id : null);
        if (entry && parentTid && parentTid !== context.session) {
          const role = subSpawn?.agent_nickname ?? subSpawn?.agent_role ?? subSpawn?.role ?? p.agent_role ?? null;
          entry = sessions.withSubagent(entry, 'codex', parentTid, role, salt);
        }
        if (entry) sessions.merge(seen, [entry]);
      }
      return;
    }
    if (obj.type === 'turn_context') {
      if (p.model) context.model = p.model;
      if (rowTsMs !== null) { turnStartMs = rowTsMs; firstTokenMs = null; }
      return;
    }
    if (obj.type === 'response_item') {
      if (p.type === 'function_call_output' || p.type === 'custom_tool_call_output' || (p.type === 'message' && p.role === 'user')) {
        if (rowTsMs !== null) { turnStartMs = rowTsMs; firstTokenMs = null; }
      } else if (p.type === 'reasoning' || p.type === 'function_call' || p.type === 'custom_tool_call' || (p.type === 'message' && p.role === 'assistant')) {
        if (firstTokenMs === null && turnStartMs !== null && rowTsMs !== null) firstTokenMs = rowTsMs;
      }
      return;
    }
    if (obj.type === 'event_msg') {
      if (p.type === 'thread_settings_applied') {
        const ts = p.thread_settings;
        if (ts && typeof ts === 'object') {
          if (ts.model) context.model = ts.model;
          if (ts.model_provider_id) context.provider = ts.model_provider_id;
          if (typeof ts.service_tier === 'string') context.serviceTier = normalizeCodexServiceTier(ts.service_tier);
          else if (Object.hasOwn(ts, 'service_tier')) context.serviceTier = null;
          if (ts.cwd) note(context.session, ts.cwd);
        }
        return;
      }
      if (p.type === 'user_message' || p.type === 'task_started') {
        if (rowTsMs !== null) { turnStartMs = rowTsMs; firstTokenMs = null; }
        return;
      }
      if (p.type === 'agent_reasoning') {
        if (firstTokenMs === null && turnStartMs !== null && rowTsMs !== null) firstTokenMs = rowTsMs;
        return;
      }
      if (p.type === 'item_completed') {
        const started = parseTsMs(p.started_at_ms);
        if (firstTokenMs === null && turnStartMs !== null && started !== null && started >= turnStartMs) firstTokenMs = started;
        return;
      }
    }
    if (obj.type === 'token_usage_record') {
      const usage = p.usage;
      if (!usage || typeof usage !== 'object' || Array.isArray(usage) || isCodexUsageEmpty(usage)) return;
      seenTur = true;
      if (p.model) context.model = p.model;
      if (p.model_provider_id) context.provider = p.model_provider_id;
      const rid = typeof p.response_id === 'string' && p.response_id ? p.response_id : null;
      if (rid) {
        if (seenResponseIds.has(rid)) return;
        seenResponseIds.add(rid);
      }
      const canonId = String(context.canonicalSession || context.session);
      const id = rid ? 'tur:' + canonId + ':' + rid : JSON.stringify(['tur', context.canonicalSession || context.session, obj.timestamp, usage]);
      const durationMs = rowTsMs !== null && turnStartMs !== null ? rowTsMs - turnStartMs : null;
      const ttftMs = firstTokenMs !== null && turnStartMs !== null ? firstTokenMs - turnStartMs : null;
      const tier = typeof p.service_tier === 'string' ? normalizeCodexServiceTier(p.service_tier) : context.serviceTier;
      const model = resolveCodexModel(context.model, rowTsMs);
      const r = normalize('codex', usage, { ...context, model, time: obj.timestamp, id, durationMs, firstTokenMs: ttftMs }, salt, 'inclusive');
      turnStartMs = null; firstTokenMs = null;
      if (r) records.push({ ...r, requestInputTokens: number(usage.input_tokens), accountingKind: 'token-usage-record', ...(tier ? { serviceTier: tier } : {}) });
      return;
    }
    if (obj.type !== 'event_msg' || p.type !== 'token_count' || !p.info) return;
    if (seenTur) return;
    if (p.info.model || p.info.model_name) context.model = p.info.model || p.info.model_name;
    const cumulative = p.info.total_token_usage, last = p.info.last_token_usage;
    const signature = JSON.stringify([cumulative, last]), lane = p.rate_limits?.limit_id || p.limit_id || 'default';
    if (cumulative && (signature === previousSignature || laneSignatures.get(lane) === signature)) { previous = cumulative; return; }
    previousSignature = signature; if (cumulative) laneSignatures.set(lane, signature);
    let usage = last;
    if (!usage && cumulative && !(context.fork && !previous)) {
      usage = {};
      const reset = previous && cumulative.total_tokens < previous.total_tokens;
      for (const [key, value] of Object.entries(cumulative)) if (number(value) !== null) usage[key] = Math.max(0, value - (reset ? 0 : previous?.[key] ?? 0));
    }
    previous = cumulative || previous;
    if (!usage || isCodexUsageEmpty(usage)) return;
    const id = JSON.stringify([context.canonicalSession || context.session, obj.timestamp, cumulative || usage]);
    const durationMs = rowTsMs !== null && turnStartMs !== null ? rowTsMs - turnStartMs : null;
    const ttftMs = firstTokenMs !== null && turnStartMs !== null ? firstTokenMs - turnStartMs : null;
    const tier = typeof p.service_tier === 'string' ? normalizeCodexServiceTier(p.service_tier) : context.serviceTier;
    const model = resolveCodexModel(context.model, rowTsMs);
    const r = normalize('codex', usage, { ...context, model, time: obj.timestamp, id, durationMs, firstTokenMs: ttftMs }, salt, 'inclusive');
    turnStartMs = null; firstTokenMs = null;
    if (r) records.push({ ...r, requestInputTokens: last ? number(last.input_tokens) : null, ...(tier ? { serviceTier: tier } : {}) });
  };
  return { pushObject, finish: () => { records.sessions = [...seen.values()]; return records; } };
}
function parseObjects(agent, objects, salt, fallbackSession) {
  if (agent === 'kilo') return extra.kilo(objects,salt);
  if (agent === 'gemini') return extended.gemini(objects, salt, fallbackSession);
  if (agent === 'cursor') return extended.cursor(objects, salt);
  if (agent === 'codex') {
    const parser = createCodexParser(salt, fallbackSession);
    for (const obj of objects) parser.pushObject(obj);
    return parser.finish();
  }
  const records = []; let current = null;
  const seen = new Map(), claudeAnchors = new Map(), claudeMsgAnchors = new Map();
  const note = (session, cwd, name = null) => { const entry = SESSION_SOURCES.has(agent) && sessions.observe(agent, session, cwd, salt, name); if (entry) sessions.merge(seen, [entry]); };
  for (let rowIndex = 0; rowIndex < objects.length; rowIndex++) {
    const obj = objects[rowIndex];
    if (!obj || typeof obj !== 'object') continue;
    if (agent === 'claude') {
      const message = obj.message, rowTsMs = parseTsMs(obj.timestamp);
      if (typeof obj.sessionId === 'string') { current = obj.sessionId; note(obj.sessionId, obj.cwd); }
      const sid = typeof obj.sessionId === 'string' ? obj.sessionId : (current ?? fallbackSession);
      // A /rename writes a custom-title row; summary is Claude Code's own title row. Never message text.
      if (obj.type === 'custom-title') { note(typeof obj.sessionId === 'string' ? obj.sessionId : current ?? fallbackSession, null, obj.customTitle); continue; }
      if (obj.type === 'summary' && typeof obj.summary === 'string') {
        const targetId = typeof obj.sessionId === 'string' ? obj.sessionId : current ?? fallbackSession;
        const existing = sessions.observe(agent, targetId, null, salt);
        if (!existing || !seen.get(existing.key)?.title) note(targetId, null, obj.summary);
        continue;
      }
      if (obj.type !== 'assistant') { if (rowTsMs !== null) claudeAnchors.set(sid, rowTsMs); continue; }
      if (!message?.usage) continue;
      // Claude Code writes synthetic error, refusal and interrupt records with a null speed
      // and zero tokens. They are not a model's work, so they are dropped before the turn
      // anchor is consumed — otherwise they eat the anchor and the real answer that follows
      // loses its duration. A zero-token record whose iterations do carry usage is NOT
      // synthetic: it is a real answer whose top-level counters were left at zero.
      if (claudeSynthetic(message)) continue;
      const usage = claudeUsage(message.usage);
      const msgId = typeof message.id === 'string' && message.id.length > 0 ? message.id : null;
      let start;
      if (msgId) {
        const key = sid + '\0' + msgId;
        if (claudeMsgAnchors.has(key)) start = claudeMsgAnchors.get(key);
        else if (claudeAnchors.has(sid)) { start = claudeAnchors.get(sid); claudeAnchors.delete(sid); claudeMsgAnchors.set(key, start); }
      } else {
        start = claudeAnchors.get(sid); claudeAnchors.delete(sid);
      }
      const durationMs = rowTsMs !== null && start !== undefined ? rowTsMs - start : null;
      const r = normalize(agent, usage, { id: message.id || obj.uuid, session: obj.sessionId || fallbackSession, model: message.model, time: obj.timestamp, entry: 'cli', durationMs }, salt, 'exclusive');
      if (r) {
        if (typeof r.inputUncached === 'number') r.requestInputTokens = r.inputUncached + (r.cacheRead ?? 0) + (r.cacheWrite ?? 0);
        const write1h = claudeCacheWrite1h(usage);
        if (write1h > 0) r.cacheWrite1h = Math.min(write1h, r.cacheWrite ?? write1h);
        records.push(r);
      }
    } else if (agent === 'workbuddy') {
      const data = obj.providerData;
      // Every project JSONL row carries the session's working directory.
      if (typeof obj.cwd === 'string') note(obj.sessionId || fallbackSession, obj.cwd);
      const usage = data?.rawUsage || data?.usage || obj.usage;
      if (!usage) continue;
      const durationMs = timingMs(data?.durationMs ?? data?.latencyMs ?? obj.durationMs ?? obj.latencyMs);
      const firstTokenMs = timingMs(data?.firstTokenMs ?? data?.ttftMs ?? obj.firstTokenMs ?? obj.ttftMs);
      const r = normalize(agent, usage, { id: data?.messageId || obj.id, model: data?.requestModelId || obj.model, time: obj.timestamp, session: obj.sessionId || fallbackSession, durationMs, firstTokenMs }, salt, 'inclusive');
      if (r) {
        if (typeof r.inputUncached === 'number') r.requestInputTokens = r.inputUncached + (r.cacheRead ?? 0) + (r.cacheWrite ?? 0);
        records.push(r);
      }
    } else {
      if (obj.role !== 'assistant' || !obj.tokens) continue;
      note(obj.sessionID || obj.session_id, null);
      const createdMs = parseTsMs(obj.time?.created), completedMs = parseTsMs(obj.time?.completed);
      const durationMs = createdMs !== null && completedMs !== null ? completedMs - createdMs : null;
      const r = normalize(agent, obj.tokens, { id: obj.id, session: obj.sessionID || obj.session_id || fallbackSession, model: obj.modelID || obj.model?.id || obj.model, provider: obj.providerID || obj.model?.providerID, time: obj.time?.created ?? obj.timestamp, entry: obj.entry || 'unknown', durationMs }, salt, 'exclusive');
      if (r) {
        if (typeof r.inputUncached === 'number') r.requestInputTokens = r.inputUncached + (r.cacheRead ?? 0) + (r.cacheWrite ?? 0);
        records.push(r);
      }
    }
  }
  records.sessions = [...seen.values()];
  return records;
}
// Session metadata from a session table: id, working directory and Agent-owned
// title/custom_title columns when present. Sessions without usage are dropped
// when scanSources finishes (keeping cross-file title merges intact).
function sessionRows(agent, db, table, column, salt) {
  const tables = new Set(query(db, "SELECT name FROM sqlite_master WHERE type='table'").map(row => row.name));
  if (!tables.has(table)) return [];
  const columns = new Set(query(db, 'PRAGMA table_info("' + table + '")').map(row => row.name));
  if (!columns.has('id') || !columns.has(column)) return [];
  const titleCols = [
    columns.has('custom_title') ? '"custom_title"' : 'NULL AS "custom_title"',
    columns.has('title') ? '"title"' : 'NULL AS "title"',
    columns.has('parent_id') ? '"parent_id"' : 'NULL AS "parent_id"',
  ].join(', ');
  const found = new Map();
  for (const row of query(db, 'SELECT id, "' + column + '" AS directory, ' + titleCols + ' FROM "' + table + '"')) {
    const chosenTitle = sessions.title(row.custom_title) ?? sessions.title(row.title);
    let entry = sessions.observe(agent, row.id, row.directory, salt, chosenTitle);
    if (entry && typeof row.parent_id === 'string' && row.parent_id && row.parent_id !== String(row.id)) {
      entry = sessions.withSubagent(entry, agent, row.parent_id, chosenTitle, salt);
    }
    if (entry) sessions.merge(found, [entry]);
  }
  return [...found.values()];
}
function parseCodexStateDb(db, salt) {
  const tables = new Set(query(db, "SELECT name FROM sqlite_master WHERE type='table'").map(r => r.name));
  if (!tables.has('threads')) { const empty = []; empty.sessions = []; return empty; }
  const columns = new Set(query(db, 'PRAGMA table_info("threads")').map(c => c.name));
  if (!columns.has('id') || !columns.has('tokens_used')) { const empty = []; empty.sessions = []; return empty; }
  const select = ['id', 'tokens_used', 'model', 'model_provider', 'originator', 'source', 'parent_thread_id', 'agent_nickname', 'agent_role', 'cwd', 'name', 'title', 'created_at', 'created_at_ms', 'updated_at', 'updated_at_ms']
    .map(name => columns.has(name) ? '"' + name + '"' : 'NULL AS "' + name + '"').join(', ');
  const records = [], found = new Map();
  for (const row of query(db, 'SELECT ' + select + ' FROM "threads"')) {
    if (!row.id) continue;
    const idStrMeta = String(row.id);
    const chosenTitle = sessions.title(row.name) ?? sessions.title(row.title);
    let meta = sessions.observe('codex', row.id, row.cwd, salt, chosenTitle);
    if (meta) {
      let sourceObj = null;
      if (typeof row.source === 'string' && row.source.trimStart().startsWith('{')) {
        try { sourceObj = JSON.parse(row.source); } catch { sourceObj = null; }
      }
      const subSpawn = sourceObj?.subagent?.thread_spawn ?? sourceObj?.subagent;
      const parentTid = (typeof row.parent_thread_id === 'string' && row.parent_thread_id) ? row.parent_thread_id : (typeof subSpawn?.parent_thread_id === 'string' ? subSpawn.parent_thread_id : null);
      if (parentTid && parentTid !== idStrMeta) {
        const role = row.agent_nickname ?? row.agent_role ?? subSpawn?.agent_nickname ?? subSpawn?.agent_role ?? null;
        meta = sessions.withSubagent(meta, 'codex', parentTid, role, salt);
      }
      sessions.merge(found, [meta]);
    }
    if (row.tokens_used === null || row.tokens_used === undefined || !(Number(row.tokens_used) > 0)) continue;
    const idStr = String(row.id);
    const timeMs = [row.created_at_ms, row.created_at, row.updated_at_ms, row.updated_at].map(parseTsMs).find(ms => ms !== null && ms > 0);
    if (timeMs === undefined) continue;
    const origin = String((row.originator !== null && row.originator !== undefined && row.originator !== '') ? row.originator : (row.source ?? ''));
    const entry = /desktop|vscode|app/i.test(origin) ? 'desktop' : /cli|exec/i.test(origin) ? 'cli' : 'unknown';
    const model = typeof row.model === 'string' && row.model.trim() ? row.model.trim() : 'unknown';
    const provider = typeof row.model_provider === 'string' && row.model_provider.trim() ? row.model_provider.trim() : undefined;
    const record = normalize('codex', { total_tokens: row.tokens_used }, { id: 'aggregate:' + idStr, session: idStr, time: timeMs, model, provider, entry }, salt, 'inclusive');
    if (record) {
      records.push({ ...record, accountingKind: 'session-aggregate' });
    }
  }
  records.sessions = [...found.values()];
  return records;
}
async function parseDatabase(agent, file, salt, audit) {
  return readDatabase(file, audit, db => {
    if (agent === 'codex') return parseCodexStateDb(db, salt);
    if (agent === 'qoder') {
      const tables = new Set(query(db, "SELECT name FROM sqlite_master WHERE type='table'").map(r => r.name));
      if (!tables.has('chat_message')) { const empty = []; empty.sessions = []; return empty; }
      const columns = new Set(query(db, 'PRAGMA table_info("chat_message")').map(c => c.name));
      if (!columns.has('id') || !columns.has('token_info')) { const empty = []; empty.sessions = []; return empty; }
      const select = ['id', 'session_id', 'token_info', 'model_info', 'gmt_create']
        .map(name => columns.has(name) ? '"' + name + '"' : 'NULL AS "' + name + '"').join(', ');
      const where = columns.has('role') ? "WHERE role = 'assistant' AND token_info IS NOT NULL AND token_info <> ''" : "WHERE token_info IS NOT NULL AND token_info <> ''";
      return extra.qoderDatabase(query(db, 'SELECT ' + select + ' FROM "chat_message" ' + where), salt);
    }
    if (agent === 'continue') return extra.continueRows(query(db,'SELECT id, model, provider, tokens_prompt, tokens_generated, timestamp FROM tokens_generated'),salt);
    if (agent === 'kilo') {
      const records = extra.kiloDatabase(query(db,'SELECT id, session_id, data FROM message'),salt);
      records.sessions = sessionRows(agent, db, 'session', 'directory', salt);
      return records;
    }
    if (agent === 'cursor') {
      const records = []; let invalid = false;
      for (const row of query(db,'SELECT run_id, agent_id, model, created_at, started_at, usage_json FROM runs WHERE usage_json IS NOT NULL')) {
        let usage; try { usage = JSON.parse(row.usage_json); } catch { invalid = true; continue; }
        const parsed = extended.cursor([{runId:row.run_id,agentId:row.agent_id,model:{id:row.model},createdAt:row.created_at,startedAt:row.started_at,usage}],salt);
        records.push(...parsed); for (const warning of parsed.warnings || []) invalid ||= warning === 'SOURCE_ROW_INVALID';
      }
      if (invalid) records.warnings = ['SOURCE_ROW_INVALID'];
      return records;
    }
    if (agent === 'zcode') {
      // The first-token columns were added to model_usage over time, so ask for them only
      // when this build has them; older databases otherwise fail the whole read.
      const columns = new Set(query(db, 'PRAGMA table_info(model_usage)').map(column => column.name));
      const wanted = ['id', 'session_id', 'provider_id', 'model_id', 'started_at', 'completed_at', 'first_token_at', 'time_to_first_token_ms', 'input_tokens', 'output_tokens', 'reasoning_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens', 'provider_total_tokens', 'computed_total_tokens'];
      const projection = wanted.map(name => columns.has(name) ? name : 'NULL AS "' + name + '"').join(', ');
      const records = extended.zcode(query(db, 'SELECT ' + projection + ' FROM model_usage'), salt);
      records.sessions = sessionRows(agent, db, 'session', 'directory', salt);
      return records;
    }
    if (agent === 'workbuddy') {
      const records = query(db, 'SELECT session_id, used, updated_at FROM session_usage WHERE used IS NOT NULL').map(row => {
        const record = normalize(agent, { total_tokens: row.used }, { id: 'aggregate:' + row.session_id, session: row.session_id, time: row.updated_at, model: 'unknown' }, salt);
        return record ? { ...record, accountingKind: 'session-aggregate' } : null;
      }).filter(Boolean);
      records.sessions = sessionRows(agent, db, 'sessions', 'cwd', salt);
      return records;
    }
    const tables = new Set(query(db, "SELECT name FROM sqlite_master WHERE type='table'").map(row => row.name));
    const rows = [];
    // Do not pass database-sized arrays as function arguments: large histories
    // exceed V8's argument limit and used to be reported as a parse failure.
    if (tables.has('message')) for (const row of query(db, 'SELECT id, session_id, data FROM message')) rows.push(row);
    if (tables.has('session_message')) for (const row of query(db, "SELECT id, session_id, data, type FROM session_message WHERE type='assistant'")) rows.push(row);
    if (!tables.has('message') && !tables.has('session_message')) throw new Error('DATABASE_SCHEMA_UNSUPPORTED');
    const versions = agent === 'mimo' && tables.has('session') ? new Map(query(db, 'SELECT id, version FROM session').map(row => [row.id, row.version])) : new Map();
    const objects = []; let invalid = false;
    for (const row of rows) {
      let data; try { data = JSON.parse(row.data); } catch { invalid = true; continue; }
      if (!data || typeof data !== 'object' || Array.isArray(data)) { invalid = true; continue; }
      const version = versions.get(row.session_id);
      objects.push({ ...data, role: data.role || row.type, id: data.id || row.id, session_id: row.session_id, entry: typeof version === 'string' ? version.startsWith('desktop-') ? 'desktop' : 'cli' : 'unknown' });
    }
    const records = parseObjects(agent, objects, salt, 'database');
    // OpenCode and MiMo Code keep the working directory and their own session title
    // on the session / session_v2 rows (SESSIONS-NEXT-20261101.md); no other column is read.
    if (agent === 'opencode' || agent === 'mimo') {
      const metaById = new Map();
      for (const tableName of ['session', 'session_v2']) {
        if (!tables.has(tableName)) continue;
        const columns = new Set(query(db, 'PRAGMA table_info("' + tableName + '")').map(column => column.name));
        if (!columns.has('directory')) continue;
        for (const row of query(db, 'SELECT id, directory' + (columns.has('title') ? ', title' : '') + ' FROM "' + tableName + '"')) {
          const prev = metaById.get(row.id);
          metaById.set(row.id, {
            directory: sessions.directory(row.directory) ?? prev?.directory ?? null,
            title: sessions.title(row.title) ?? prev?.title ?? null,
          });
        }
      }
      if (metaById.size) {
        records.sessions = records.sessions.map(entry => {
          const row = metaById.get(entry.id);
          return { ...entry, cwd: row?.directory ?? entry.cwd, title: row?.title ?? entry.title ?? null };
        });
      }
    }
    if (invalid) records.warnings = ['SOURCE_ROW_INVALID'];
    return records;
  });
}
// Every input a file's parse depends on: its bytes, plus committed WAL pages for
// databases. Size and modification time stand in for those bytes.
// An Antigravity transcript's models and working directory come from two databases
// beside it, so those (and their WALs) are part of the transcript's stamp.
function fileStamp(file, agent) {
  const stat = fs.statSync(file); let stamp = stat.size + ':' + stat.mtimeMs;
  if (file.endsWith('.db') || file.endsWith('.sqlite')) {
    try { const wal = fs.statSync(file + '-wal'); stamp += '|wal:' + wal.size + ':' + wal.mtimeMs; } catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
  if (agent === 'antigravity') for (const companion of antigravity.companions(file)) { try { stamp += '|db:' + fileStamp(companion); } catch (error) { if (error.code !== 'ENOENT') throw error; } }
  return stamp;
}
// The stamps of the side files a source's session titles come from (Codex's thread index).
// Continue's own list of its sessions, beside its usage database: id, title, time and folder, never a message.
function continueIndexes(selectedRoots) {
  return (selectedRoots.continue || []).filter(root => path.basename(root) === 'devdata.sqlite').map(root => path.join(path.dirname(path.dirname(root)), 'sessions')).flatMap(dir => { try { return filesUnder('transcript:continue-index', dir, { reads: 0 }).filter(file => path.dirname(file) === dir); } catch { return []; } });
}
function continueSessions(selectedRoots, salt, audit) {
  const seen = [];
  for (const file of continueIndexes(selectedRoots)) {
    let rows; try { rows = JSON.parse(readBytes(file, audit).toString('utf8')); } catch { continue; }
    for (const row of Array.isArray(rows) ? rows.slice(0, 5000) : []) {
      const millis = Number(row?.dateCreated), at = Number.isFinite(millis) && millis > 0 ? new Date(millis) : new Date(row?.dateCreated ?? NaN);
      if (Number.isNaN(at.getTime())) continue;
      let cwd; try { cwd = typeof row.workspaceDirectory === 'string' && row.workspaceDirectory.startsWith('file:') ? fileURLToPath(row.workspaceDirectory) : row.workspaceDirectory; } catch { cwd = null; }
      const meta = sessions.observe('continue', row.sessionId, cwd, salt, row.title);
      if (meta) seen.push({ ...meta, at: at.toISOString() });
    }
  }
  return seen;
}
function cursorTranscriptFiles(selectedRoots) {
  const out = [];
  for (const root of selectedRoots.cursor || []) {
    try { out.push(...filesUnder('transcript:cursor', root, { reads: 0 })); } catch { /* ignore */ }
  }
  return [...new Set(out)];
}
async function cursorComposerMetadata(selectedRoots, audit) {
  const byId = new Map();
  const defaultRoot = path.resolve(path.join(os.homedir(), '.cursor', 'projects')).toLowerCase();
  const usesDefault = (selectedRoots.cursor || []).some(r => typeof r === 'string' && path.resolve(r).toLowerCase() === defaultRoot);
  if (!usesDefault) return byId;
  const appData = process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
  const dbPath = path.join(appData, 'Cursor', 'User', 'globalStorage', 'state.vscdb');
  try {
    const stat = fs.lstatSync(dbPath);
    if (!stat.isFile() || stat.isSymbolicLink() || stat.size > 512 * 1024 * 1024) return byId;
    await readDatabase(dbPath, audit, db => {
      const tables = new Set(query(db, "SELECT name FROM sqlite_master WHERE type='table'").map(r => r.name));
      if (!tables.has('composerHeaders')) return;
      for (const row of query(db, 'SELECT composerId, createdAt, lastUpdatedAt, value FROM composerHeaders')) {
        if (typeof row.composerId !== 'string' || !row.composerId) continue;
        let parsed = null;
        try { parsed = typeof row.value === 'string' ? JSON.parse(row.value) : null; } catch { /* ignore invalid json */ }
        const title = sessions.title(parsed?.name);
        const ms = [row.lastUpdatedAt, parsed?.lastUpdatedAt, row.createdAt, parsed?.createdAt].map(parseTsMs).find(v => v !== null && v > 0);
        const at = ms ? new Date(ms).toISOString() : null;
        let cwd = null;
        const repos = Array.isArray(parsed?.trackedGitRepos) ? parsed.trackedGitRepos : [];
        for (const repo of repos) {
          const candidate = typeof repo === 'string' ? repo : (repo?.rootPath ?? repo?.path ?? repo?.fsPath ?? null);
          const valid = sessions.directory(candidate);
          if (valid) { cwd = valid; break; }
        }
        if (!cwd && typeof parsed?.workspaceIdentifier?.uri === 'string' && parsed.workspaceIdentifier.uri.startsWith('file:')) {
          try { cwd = sessions.directory(fileURLToPath(parsed.workspaceIdentifier.uri)); } catch { /* ignore */ }
        }
        byId.set(row.composerId, { title, at, cwd });
      }
    });
  } catch { /* companion DB optional */ }
  return byId;
}
async function cursorSessions(selectedRoots, salt, audit) {
  const files = cursorTranscriptFiles(selectedRoots);
  if (!files.length) return [];
  const composerMeta = await cursorComposerMetadata(selectedRoots, audit);
  const seen = [];
  for (const file of files.slice(0, 5000)) {
    const id = path.basename(file, '.jsonl');
    if (!id) continue;
    let mtimeIso = null;
    try {
      const stat = fs.statSync(file);
      if (Number.isFinite(stat.mtimeMs) && stat.mtimeMs > 0) mtimeIso = new Date(stat.mtimeMs).toISOString();
    } catch { continue; }
    const comp = composerMeta.get(id);
    const at = comp?.at ?? mtimeIso;
    if (!at) continue;
    const meta = sessions.observe('cursor', id, comp?.cwd ?? null, salt, comp?.title ?? null);
    if (meta) seen.push({ ...meta, at });
  }
  return seen;
}
function indexStamps(agent, selectedRoots) {
  if (agent === 'continue') return continueIndexes(selectedRoots).map(file => { try { return fileStamp(file, agent); } catch { return null; } });
  if (agent === 'cursor') return cursorTranscriptFiles(selectedRoots).slice(0, 5000).map(file => { try { return fileStamp(file, agent); } catch { return null; } });
  if (agent !== 'codex') return [];
  const codexRoots = selectedRoots.codex || [];
  return [...threadIndexes(codexRoots), ...codexStateDbs(codexRoots)].map(file => { try { return fileStamp(file, agent); } catch { return null; } });
}
function canonicalJsonlFiles(files) {
  const fold = value => process.platform === 'win32' ? value.toLowerCase() : value;
  const chosen = [], byStem = new Map();
  for (const file of files) {
    const stem = file.endsWith('.zstd') ? file.slice(0, -5) : file.endsWith('.zst') ? file.slice(0, -4) : file;
    const key = fold(stem), rank = file.endsWith('.jsonl') ? 2 : file.endsWith('.jsonl.zst') ? 1 : 0;
    if (byStem.has(key)) {
      const idx = byStem.get(key);
      if (rank > chosen[idx].rank) chosen[idx] = { file, rank };
    } else {
      byStem.set(key, chosen.length);
      chosen.push({ file, rank });
    }
  }
  return chosen.map(item => item.file);
}
// Files that hold the same calls as another listed file are read once.
function canonical(agent, files) { return agent === 'deepseek' ? extended.canonicalFiles(files) : agent === 'antigravity' ? antigravity.canonical(files) : (agent === 'codex' || agent === 'claude') ? canonicalJsonlFiles(files) : files; }
function listFiles(agent, selectedRoots, audit) {
  let detected = false, files = []; const errors = [];
  for (const root of selectedRoots[agent] || []) {
    if (fs.existsSync(root)) detected = true;
    // Only fixed codes leave the listing: an OS error message would carry the path.
    try {
      const listed = filesUnder(agent, root, audit); files.push(...listed);
      if (listed.limited) errors.push('SOURCE_LIMIT');
      if (listed.aliased) errors.push('SOURCE_ALIAS_REJECTED');
      if (listed.unreadable) errors.push('SOURCE_UNREADABLE');
    } catch (error) { errors.push(/^[A-Z_]+$/.test(error.message) ? error.message : 'SOURCE_UNREADABLE'); }
  }
  return { detected, files: [...new Set(files)], errors };
}
// One walk of every root, shared by the stamp, the refresh and the scan of the same
// collection. Each stage used to list the folders and stat every file again, so a
// refresh walked the same tree three times and stat'ed every file twice.
function* surveyEntries(selectedRoots, audit) {
  for (const agent of SOURCES) {
    const listed = listFiles(agent, selectedRoots, audit);
    yield;
    const stamps = new Map();
    for (const file of listed.files) {
      try { stamps.set(file, fileStamp(file, agent)); } catch { stamps.set(file, null); }
      yield;
    }
    yield { agent, detected: listed.detected, errors: [...listed.errors], all: listed.files, files: canonical(agent, listed.files).slice(), stamps, index: indexStamps(agent, selectedRoots) };
  }
}
function survey(selectedRoots, audit) {
  const agents = [];
  for (const entry of surveyEntries(selectedRoots, audit)) if (entry) agents.push(entry);
  return { agents };
}
async function surveyWithCheckpoint(selectedRoots, audit, checkpoint) {
  const agents = [];
  for (const entry of surveyEntries(selectedRoots, audit)) {
    if (entry) agents.push(entry);
    const wait = checkpoint();
    if (wait) await wait;
  }
  return { agents };
}
// Changes whenever a scan could produce a different result.
function sourceStamp(selectedRoots, salt, audit, prepared = null) {
  const hash = crypto.createHash('sha256').update(salt);
  const walk = prepared || survey(selectedRoots, audit);
  for (const entry of walk.agents) {
    hash.update(JSON.stringify([entry.agent, selectedRoots[entry.agent] || [], entry.detected, entry.errors, entry.index]));
    for (const file of entry.all) hash.update('\0' + file + '\0' + (entry.stamps.get(file) ?? 'unreadable'));
  }
  return hash.digest('hex');
}
async function parseFile(agent, file, salt, audit) {
  const outcome = { records: null, sessions: [], partial: false, skipped: 0, errors: [], failure: null };
  try {
    let parsed;
    if (file.endsWith('.db') || file.endsWith('.sqlite')) parsed = await parseDatabase(agent, file, salt, audit);
    else if (/\.csv$/i.test(file)) parsed = extended.cursorCsv(readBytes(file, audit).toString('utf8'), salt);
    else if (agent === 'codex') {
      const bytes = readBytes(file, audit);
      const text = (file.endsWith('.zst') || file.endsWith('.zstd')) ? extended.decodeZstd(bytes) : bytes.toString('utf8');
      const parser = createCodexParser(salt, path.basename(file));
      let pos = 0;
      while (pos < text.length) {
        let nl = text.indexOf('\n', pos);
        if (nl === -1) nl = text.length;
        const line = text.slice(pos, nl);
        pos = nl + 1;
        if (!line.trim()) continue;
        try { parser.pushObject(JSON.parse(line)); } catch { outcome.partial = true; outcome.skipped++; }
      }
      parsed = parser.finish();
    } else {
      const bytes = readBytes(file, audit);
      const text = agent === 'deepseek' ? extended.decodeDeepseek(bytes, file.endsWith('.zstd'), () => { outcome.partial = true; outcome.errors.push('DEEPSEEK_LOG_INCOMPLETE'); })
        : (agent === 'claude' && (file.endsWith('.zst') || file.endsWith('.zstd'))) ? extended.decodeZstd(bytes)
        : bytes.toString('utf8');
      const objects = [];
      if (file.endsWith('.json')) objects.push(JSON.parse(text));
      else for (const line of text.split('\n')) {
        if (!line.trim()) continue;
        try { objects.push(JSON.parse(line)); } catch { outcome.partial = true; outcome.skipped++; if (agent === 'deepseek') break; }
      }
      parsed = agent === 'kilo' ? batch1.cline(objects,salt,file,'kilo') : agent === 'qwen' ? extra.qwen(objects,salt) : agent === 'kimi' ? extra.kimi(objects,salt,file) : agent === 'qoder' ? extra.qoder(objects,salt,path.basename(file,'.jsonl')) : ['copilot','cline','pi'].includes(agent) ? batch1.parse(agent, objects, salt, file) : agent === 'deepseek' ? extended.deepseek(objects, salt, file) : agent === 'antigravity' ? await antigravity.parse(objects, file, salt, audit) : parseObjects(agent, objects, salt, path.basename(file));
      if (agent === 'deepseek') {
        const header = objects[0];
        let dsTitle = null, dsLabel = null, dsParent = null, dsIsSub = false;
        for (let i = 1; i < objects.length; i++) {
          const ev = objects[i];
          if (ev?.type === 'session/title' && typeof ev.data?.title === 'string') {
            const clean = sessions.title(ev.data.title);
            if (clean) dsTitle = clean;
          } else if (ev?.type === 'subagent/descriptor') {
            dsIsSub = true;
            if (!dsLabel && typeof ev.data?.label === 'string') dsLabel = sessions.title(ev.data.label);
            if (!dsParent) {
              const p = ev.data?.parentSessionId ?? ev.data?.parentId ?? ev.data?.parent_id;
              if (typeof p === 'string' && p) dsParent = p;
            }
          }
        }
        let entry = header?.type === 'session' ? sessions.observe(agent, header.id, header.cwd, salt, dsTitle ?? dsLabel) : null;
        if (entry && (dsIsSub || dsParent)) entry = sessions.withSubagent(entry, agent, dsParent, dsLabel, salt);
        parsed.sessions = entry ? [entry] : [];
      }
      if (agent === 'gemini') {
        const cwd = projectRoot(file, audit), found = new Map();
        for (const obj of objects) {
          const gTitle = typeof obj?.summary === 'string' ? obj.summary : (typeof obj?.title === 'string' ? obj.title : null);
          const entry = sessions.observe(agent, obj?.sessionId ?? obj?.$set?.sessionId, cwd, salt, gTitle);
          if (entry) sessions.merge(found, [entry]);
        }
        parsed.sessions = [...found.values()];
      }
    }
    outcome.errors.push(...parsed.warnings || []);
    outcome.records = [...parsed];
    // Companion SQLite metadata tables for WorkBuddy and Codex hold titles for sessions
    // whose detailed usage lives in JSONL files; scanSources filters final sessions by retained usage.
    const fileParentDir = path.basename(path.dirname(file));
    const grandDir = fileParentDir === 'subagents' ? path.basename(path.dirname(path.dirname(file))) : null;
    const subagentParentId = grandDir && grandDir !== 'agent-transcripts' && grandDir !== 'projects' ? grandDir : null;
    const roleHint = subagentParentId ? path.basename(file).replace(/\.jsonl(?:\.zstd?)?$/, '').replace(/^agent-/, '') : null;
    const enrichedSessions = subagentParentId
      ? (parsed.sessions || []).map(entry => (entry.id !== subagentParentId && !entry.parentKey ? sessions.withSubagent(entry, agent, subagentParentId, roleHint || null, salt) : entry))
      : (parsed.sessions || []);
    const keepCompanionMetadata = (agent === 'workbuddy' || agent === 'codex') && (file.endsWith('.db') || file.endsWith('.sqlite'));
    if (keepCompanionMetadata) {
      outcome.sessions = enrichedSessions;
    } else {
      const used = new Set(outcome.records.map(record => record.sessionKey));
      outcome.sessions = enrichedSessions.filter(entry => used.has(entry.key) || entry.isSubagent === true || (agent === 'qoder' && typeof entry.at === 'string'));
    }
  } catch (error) { outcome.failure = /^[A-Z_]+$/.test(error.message) ? error.message : 'SOURCE_PARSE_FAILED'; }
  return outcome;
}
// Public scans detach their results. The ledger owner's internal scan can share
// immutable ordinary observations; cross-source owners still need private copies
// because reconciliation below replaces their contents in place.
function scanOutcome(outcome, borrowRecords) {
  return { ...outcome, records: borrowRecords ? outcome.records.map(record => record.sharedKey ? structuredClone(record) : Object.freeze(record)) : structuredClone(outcome.records) };
}
const outcomeSignature = text => crypto.createHash('sha256').update(text).digest('hex');
function remember(cache,key,stamp,signature) {
  if(cache.fingerprints.size>=100000&&!cache.fingerprints.has(key))cache.fingerprints.delete(cache.fingerprints.keys().next().value);
  cache.fingerprints.set(key,{stamp,signature});
}
const listingSignature = walk => JSON.stringify(walk.agents.map(entry => [entry.agent, entry.detected, entry.errors, entry.index]));
async function parsedFile(agent, file, salt, audit, cache, knownStamp, borrowRecords) {
  if (!cache) return parseFile(agent, file, salt, audit);
  const key = agent + '\0' + file; cache.seen.add(key);
  let stamp = knownStamp === undefined ? null : knownStamp;
  if (knownStamp === undefined) { try { stamp = fileStamp(file, agent); } catch {} }
  const hit = cache.files.get(key);
  if (hit && stamp !== null && hit.stamp === stamp) return scanOutcome(hit.outcome, borrowRecords);
  const outcome = await parseFile(agent, file, salt, audit);
  if (outcome.failure || stamp === null) {cache.files.delete(key);cache.fingerprints?.delete(key);}
  else {
    cache.files.set(key, { stamp, outcome });
    if (cache.fingerprints) remember(cache,key,stamp,outcomeSignature(JSON.stringify(outcome)));
    return scanOutcome(outcome, borrowRecords);
  }
  return outcome;
}
// Re-parses only files whose stamp changed and reports whether any parse outcome,
// file or listing differs from what the cache held. Identical outcomes merge into an
// identical scan, so an unchanged report lets the caller skip the merge entirely.
async function refreshCache(selectedRoots, salt, audit, cache, prepared = null, checkpoint = null) {
  if (cache.salt !== salt) { cache.files.clear(); cache.fingerprints?.clear();cache.salt = salt; cache.listing = null; }
  const report = { changed: false, failures: 0 }, seen = new Set();
  const walk = prepared || survey(selectedRoots, audit);
  for (const entry of walk.agents) {
    const agent = entry.agent;
    const files = entry.files.map(file => ({ file, knownStamp: entry.stamps.has(file) ? entry.stamps.get(file) : null }));
    if (agent === 'codex') {
      for (const dbFile of codexStateDbs(selectedRoots.codex || [])) {
        let stamp = null;
        try { stamp = fileStamp(dbFile, 'codex'); } catch {}
        files.push({ file: dbFile, knownStamp: stamp });
      }
    }
    for (const { file, knownStamp: stamp } of files) {
      const wait = checkpoint?.();
      if (wait) await wait;
      const key = agent + '\0' + file; seen.add(key);
      const hit = cache.files.get(key);
      const fingerprint=cache.fingerprints?.get(key);
      if (stamp !== null && (hit?.stamp === stamp || fingerprint?.stamp===stamp)) continue;
      const outcome = await parseFile(agent, file, salt, audit);
      if (outcome.failure || stamp === null) { cache.files.delete(key);cache.fingerprints?.delete(key); report.failures++; report.changed = true; continue; }
      const serialized = JSON.stringify(outcome), signature = cache.fingerprints ? outcomeSignature(serialized) : null;
      const changed = fingerprint ? fingerprint.signature !== signature : !hit || JSON.stringify(hit.outcome) !== serialized;
      if (changed) report.changed = true;
      cache.files.set(key, { stamp, outcome });
      if (cache.fingerprints) remember(cache,key,stamp,signature);
    }
  }
  const signature = listingSignature(walk);
  if (cache.listing !== signature) { cache.listing = signature; report.changed = true; }
  for (const key of cache.files.keys()) if (!seen.has(key)) { cache.files.delete(key); report.changed = true; }
  if(cache.fingerprints)for(const key of cache.fingerprints.keys())if(!seen.has(key)){cache.fingerprints.delete(key);report.changed=true;}
  return report;
}
async function scanSources(selectedRoots, salt, audit, { cache = null, report = null, prepared = null, borrowRecords = false, checkpoint = null } = {}) {
  if (cache) { if (cache.salt !== salt) { cache.files.clear();cache.fingerprints?.clear(); cache.salt = salt; } cache.seen = new Set(); }
  const result = {}, physical = new Set(), shared = new Map();
  const walk = prepared || survey(selectedRoots, audit);
  for (const entry of walk.agents) {
    const agent = entry.agent;
    const records = new Map(), detailedSessions = new Set(), seenSessions = new Map(); let fileCount = 0, skipped = 0, partial = false;
    const started = Date.now();
    const detected = entry.detected, errors = new Set(entry.errors);
    let allFiles = entry.files;
    // Export snapshots and SDK runs are alternate Cursor acquisition modes.
    // Their identifiers cannot prove cross-mode identity; refuse ambiguous sums.
    if (agent === 'cursor' && allFiles.some(f => /\.csv$/i.test(f)) && allFiles.some(f => /\.(?:ndjson|db)$/i.test(f))) { errors.add('CURSOR_SOURCE_MODE_CONFLICT'); allFiles = []; }
    // Cumulative shutdown intervals cannot safely be summed with per-call OTel.
    if (agent === 'copilot' && allFiles.some(f => path.basename(f) === 'events.jsonl' && path.basename(path.dirname(path.dirname(f))) === 'session-state') && allFiles.some(f => f.split(path.sep).includes('otel'))) { errors.add('COPILOT_SOURCE_MODE_CONFLICT'); allFiles = []; }
    {
      const files = allFiles;
      const encodingConflicts = new Set();
      if (agent === 'deepseek') {
        const counts = new Map(); for (const file of files) counts.set(path.dirname(file), (counts.get(path.dirname(file)) || 0) + 1);
        for (const [dir,count] of counts) if (count > 1) { encodingConflicts.add(dir); errors.add('DEEPSEEK_ENCODING_CONFLICT'); }
      }
      // Detailed WorkBuddy logs supersede aggregate fallback, never sum them.
      files.sort((a, b) => Number(a.endsWith('.db')) - Number(b.endsWith('.db')));
      for (const file of files) {
        const wait = checkpoint?.();
        if (wait) await wait;
        if (encodingConflicts.has(path.dirname(file))) continue;
        if (Date.now() - started > 180000) { errors.add('SOURCE_TIMEOUT'); if (report) report.failures++; break; }
        if (physical.has(file)) continue;
        fileCount++;
        try {
          const outcome = await parsedFile(agent, file, salt, audit, cache, entry.stamps.has(file) ? entry.stamps.get(file) : undefined, borrowRecords);
          if (outcome.partial) partial = true;
          skipped += outcome.skipped;
          for (const code of outcome.errors) errors.add(code);
          if (outcome.failure) throw new Error(outcome.failure);
          const parsed = outcome.records;
          physical.add(file);
          sessions.merge(seenSessions, outcome.sessions);
          for (const record of parsed) {
            if (record.sharedKey) {
              const owner = shared.get(record.sharedKey);
              if (owner && owner.agent !== agent) {
                const choice = selectUsageSnapshot(owner,record);
                // Earlier results and the shared map retain this object. Replace
                // its snapshot contents while keeping that reference and identity.
                const snapshot = keepIdentity(owner,choice.record);
                for (const key of Object.keys(owner)) if (!Object.hasOwn(snapshot,key)) delete owner[key];
                Object.assign(owner,snapshot);
                if (choice.issue === 'SOURCE_USAGE_CONFLICT') {
                  errors.add(choice.issue);
                  const source = result[owner.agent];
                  if (source) { source.partial = true; if (!source.errors.includes(choice.issue)) source.errors.push(choice.issue); }
                }
                skipped++; continue;
              }
            }
            if (agent === 'workbuddy' || agent === 'codex') {
              if ((file.endsWith('.db') || file.endsWith('.sqlite')) && detailedSessions.has(record.sessionKey)) continue;
              if (!file.endsWith('.db') && !file.endsWith('.sqlite') && record.sessionKey) {
                detailedSessions.add(record.sessionKey);
              }
            }
            const old = records.get(record.id);
            const choice = selectUsageSnapshot(old,record);
            if (choice.issue === 'SOURCE_USAGE_CONFLICT') errors.add(choice.issue);
            records.set(record.id,choice.record);
            if (record.sharedKey) shared.set(record.sharedKey,choice.record);
          }
        } catch (error) { errors.add(/^[A-Z_]+$/.test(error.message) ? error.message : 'SOURCE_PARSE_FAILED'); if (report) report.failures++; }
      }
    }
    if (agent === 'codex') {
      for (const dbFile of codexStateDbs(selectedRoots.codex || [])) {
        const wait = checkpoint?.();
        if (wait) await wait;
        if (Date.now() - started > 180000) { errors.add('SOURCE_TIMEOUT'); if (report) report.failures++; break; }
        if (physical.has(dbFile)) continue;
        fileCount++;
        try {
          const outcome = await parsedFile(agent, dbFile, salt, audit, cache, undefined, borrowRecords);
          if (outcome.partial) partial = true;
          skipped += outcome.skipped;
          for (const code of outcome.errors) errors.add(code);
          if (outcome.failure) throw new Error(outcome.failure);
          physical.add(dbFile);
          sessions.merge(seenSessions, outcome.sessions);
          for (const record of outcome.records) {
            if (record.accountingKind === 'session-aggregate' && detailedSessions.has(record.sessionKey)) continue;
            const old = records.get(record.id);
            const choice = selectUsageSnapshot(old, record);
            if (choice.issue === 'SOURCE_USAGE_CONFLICT') errors.add(choice.issue);
            records.set(record.id, choice.record);
          }
        } catch (error) { errors.add(/^[A-Z_]+$/.test(error.message) ? error.message : 'SOURCE_PARSE_FAILED'); if (report) report.failures++; }
      }
    }
    // Codex keeps thread names (a /rename or its own title) in session_index.jsonl beside its sessions folder.
    if (agent === 'codex' && seenSessions.size) { const names = threadNames(selectedRoots.codex || [], audit); if (names.size) for (const session of seenSessions.values()) { const name = sessions.title(names.get(session.id)); if (name) session.title = name; } }
    let retained = [...records.values()].filter(record => record.accountingKind !== 'session-aggregate' || !detailedSessions.has(record.sessionKey));
    if (agent === 'copilot' && retained.some(record => record.entry === 'cli')) {
      retained = batch1.copilotIntervals(retained);
      for (const code of retained.warnings) errors.add(code);
    }
    const retainedKeys = new Set(retained.map(record => record.sessionKey));
    const finalSessions = [...seenSessions.values()].filter(entry => retainedKeys.has(entry.key));
    const listedRaw = agent === 'continue'
      ? continueSessions(selectedRoots, salt, audit)
      : agent === 'cursor'
        ? await cursorSessions(selectedRoots, salt, audit)
        : agent === 'qoder'
          ? [...seenSessions.values()].filter(entry => !retainedKeys.has(entry.key) && typeof entry.at === 'string')
          : [];
    const finalKeySet = new Set(finalSessions.map(entry => entry.key));
    const listed = [];
    for (const entry of listedRaw) {
      if (finalKeySet.has(entry.key)) {
        const existing = finalSessions.find(item => item.key === entry.key);
        if (existing) {
          if (!existing.title && entry.title) existing.title = entry.title;
          if (!existing.cwd && entry.cwd) existing.cwd = entry.cwd;
        }
      } else {
        listed.push(entry);
      }
    }
    result[agent] = { records: retained, sessions: [...finalSessions, ...listed], detected: detected || listed.length > 0, fileCount, skipped, partial: partial || errors.size > 0, errors: [...errors], durationMs: Date.now() - started };
  }
  if (cache) {
    cache.listing = listingSignature(walk);
    for (const key of cache.files.keys()) if (!cache.seen.has(key)) cache.files.delete(key);
    if (cache.fingerprints) for (const key of cache.fingerprints.keys()) if (!cache.seen.has(key)) cache.fingerprints.delete(key);
  }
  return result;
}
module.exports = { parseObjects, parseDatabase, scanSources, sourceStamp, refreshCache, canonical, survey, surveyWithCheckpoint };
