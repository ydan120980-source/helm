'use strict';
// The session list the window accepts: a whitelist over Store.sessionList(). It carries
// the local session ID and working directory for display, but never the resume command
// (built in the main process on copy) and is never written by the statistics export.
(function(root,factory){if(typeof module==='object'&&module.exports)module.exports=factory(require('./agent-catalog'));else root.sessionListContract=factory(root.agentCatalog);})(typeof window==='object'?window:globalThis,function(builtin){
const ENTRIES = new Set(['desktop', 'cli', 'sdk', 'export', 'harness', 'unknown']);
const COUNTS = ['totalTokens', 'records', 'partialRecords', 'pricedTokens', 'boundedTokens'];
const NULLABLE = ['inputUncached', 'output', 'cacheRead', 'cacheWrite', 'reasoning', 'estimatedCostUsd', 'estimatedCostUpperUsd'];
const KNOWN = ['inputUncached', 'output', 'cacheRead', 'cacheWrite', 'reasoning', 'outputPlain'];
const PERF_FIELDS = ['durationMs', 'durationRecords', 'firstTokenMs', 'firstTokenRecords', 'decodeMs', 'decodeRecords', 'e2eMs', 'e2eRecords', 'decodeOutputTokens', 'e2eOutputTokens'];
const MAX_MODEL_STATS = 256;
function plainObject(value) { return Boolean(value) && typeof value === 'object' && !Array.isArray(value); }
function text(value, limit) { return typeof value === 'string' && value.length > 0 && value.length <= limit && !/[\0-\x1f\x7f]/.test(value) ? value : null; }
function count(value, nullable) { if (value === null && nullable) return null; if (!Number.isFinite(value) || value < 0) throw new Error('INVALID_SESSION_LIST'); return value; }
const entries = value => (Array.isArray(value) ? value : []).map(entry => ENTRIES.has(entry) ? entry : 'unknown').filter((entry, index, all) => all.indexOf(entry) === index);
const models = value => (Array.isArray(value) ? value : []).map(model => text(model, 180) || '模型未记录').slice(0, 24);
const knownUsage = value => Object.fromEntries(Object.entries(value || {}).filter(([key, amount]) => KNOWN.includes(key) && Number.isFinite(amount) && amount >= 0));
const perfMap = value => Object.fromEntries(Object.entries(plainObject(value) ? value : {}).filter(([key, amount]) => PERF_FIELDS.includes(key) && Number.isFinite(amount) && amount > 0));
function modelStats(value) {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value) || value.length > MAX_MODEL_STATS) throw new Error('INVALID_SESSION_LIST');
  return value.map(item => {
    if (!plainObject(item)) throw new Error('INVALID_SESSION_LIST');
    const stat = {
      provider: text(item.provider, 180) || 'unknown',
      model: text(item.model, 180) || '模型未记录',
      totalTokens: count(item.totalTokens ?? 0, false),
      records: count(item.records ?? 0, false),
      inputUncached: count(item.inputUncached ?? null, true),
      output: count(item.output ?? null, true),
      cacheRead: count(item.cacheRead ?? null, true),
      cacheWrite: count(item.cacheWrite ?? null, true),
      reasoning: count(item.reasoning ?? null, true),
      estimatedCostUsd: count(item.estimatedCostUsd ?? null, true),
      estimatedCostUpperUsd: count(item.estimatedCostUpperUsd ?? null, true),
    };
    const perf = perfMap(item.perf);
    if (Object.keys(perf).length > 0) stat.perf = perf;
    return stat;
  });
}
function day(row) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(row?.date)) throw new Error('INVALID_SESSION_LIST');
  const selected = { date: row.date };
  for (const field of COUNTS) selected[field] = count(row[field] ?? 0, false);
  for (const field of NULLABLE) selected[field] = count(row[field] ?? null, true);
  selected.knownUsage = knownUsage(row.knownUsage);
  const perf = perfMap(row.perf);
  if (Object.keys(perf).length > 0) selected.perf = perf;
  return selected;
}
// Validate packed values directly into the final day. The codec checks row
// dimensions/indices first; counts, nulls, dates and usage use the same rules as
// ordinary object selection. No expanded intermediate day or field-pair arrays.
function selectPackedDay(date, values, selectedUsage, selectedPerf) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) throw new Error('INVALID_SESSION_LIST');
  const selected = { date };
  for (let index = 0; index < COUNTS.length; index++) selected[COUNTS[index]] = count(values[index + 1] ?? 0, false);
  for (let index = 0; index < NULLABLE.length; index++) selected[NULLABLE[index]] = count(values[COUNTS.length + index + 1] ?? null, true);
  selected.knownUsage = selectedUsage;
  if (selectedPerf && Object.keys(selectedPerf).length > 0) selected.perf = selectedPerf;
  return selected;
}
function createSelector(catalog=builtin.agents, selectArray=(value,select)=>select(value)) {
 const sourceTypes=new Set(Object.keys(catalog)), checkedTimes=new Set();
 const time = value => {
   if (typeof value !== 'string' || value.length > 40) return null;
   if (checkedTimes.has(value)) return value;
   if (Number.isNaN(Date.parse(value))) return null;
   if (checkedTimes.size < 4096) checkedTimes.add(value);
   return value;
 };
 return session=>{
    if (!/^[a-f0-9]{64}$/.test(session?.key) || !sourceTypes.has(session.agent) || !Array.isArray(session.days) || session.days.length > 4000) throw new Error('INVALID_SESSION_LIST');
    const start = time(session.start), end = time(session.end);
    if (!start || !end) throw new Error('INVALID_SESSION_LIST');
    const selected = {
      key: session.key, agent: session.agent,
      entries: selectArray(session.entries, entries),
      models: selectArray(session.models, models),
      start, end, id: text(session.id, 200), cwd: text(session.cwd, 1024), title: text(session.title, 200), project: text(session.project, 260), resumable: session.resumable === true,
      days: session.days.map(day)
    };
    const perf = perfMap(session.perf);
    if (Object.keys(perf).length > 0) selected.perf = perf;
    const stats = modelStats(session.modelStats);
    if (stats.length > 0) selected.modelStats = stats;
    const parentKey = typeof session.parentKey === 'string' && /^[a-f0-9]{64}$/.test(session.parentKey) && session.parentKey !== session.key ? session.parentKey : null;
    const parentId = text(session.parentId, 200);
    const subagentRole = text(session.subagentRole, 120);
    const isSubagent = session.isSubagent === true || parentKey !== null;
    if (isSubagent) selected.isSubagent = true;
    if (parentKey) selected.parentKey = parentKey;
    if (parentId) selected.parentId = parentId;
    if (subagentRole) selected.subagentRole = subagentRole;
    return selected;

 };
}
function selectSessions(list, catalog=builtin.agents) {
 const sourceTypes=new Set(Object.keys(catalog));
 if(list?.schemaVersion!=='SessionListV1'||!Array.isArray(list.sessions)||list.sessions.length>250000)throw Error('INVALID_SESSION_LIST');
 const sessions=list.sessions.map(createSelector(catalog));
  // Records without a session identity, per Agent and local day.
  const unattributed = Object.fromEntries(Object.entries(list.unattributed || {}).filter(([agent, days]) => sourceTypes.has(agent) && days && typeof days === 'object').map(([agent, days]) => [agent, Object.fromEntries(Object.entries(days).filter(([date, value]) => /^\d{4}-\d{2}-\d{2}$/.test(date) && Number.isSafeInteger(value) && value > 0))]));
  const fallbackTz = (() => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'; } catch { return 'UTC'; } })();
  return { schemaVersion: 'SessionListV1', sequence: count(list.sequence ?? 0, false), timezone: text(list.timezone, 64) || fallbackTz, today: /^\d{4}-\d{2}-\d{2}$/.test(list.today) ? list.today : null, sessions, unattributed };
}
return { selectSessions, createSelector, selectPackedDay, knownUsage, perfMap, modelStats, COUNTS, NULLABLE };
});
