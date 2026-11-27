'use strict';
// Remaining first-batch local usage projections. No config/model guessing or IO.
const path = require('node:path');
const {normalize,number,timestamp,digest,parseTsMs} = require('./normalize');
const {selectUsageSnapshot} = require('./usage-snapshot');
const {observe, merge: mergeSessions} = require('./sessions');
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const id = value => typeof value === 'string' && value.length > 0 && value.length <= 512 && !/[\x00-\x1f\x7f]/.test(value) ? value : null;
function rows() { const result=[];result.warnings=[];result.sessions=[];return result; }
function warn(result,code='SOURCE_ROW_INVALID') { if(!result.warnings.includes(code))result.warnings.push(code); }
function add(result,agent,usage,info,salt,semantics='exclusive') {
  if(!info.id){warn(result);return null;}
  const record=normalize(agent,usage,info,salt,semantics);
  if(!record){warn(result);return null;}
  if(Object.values(usage).some(value=>value!=null&&number(value)===null)){record.quality='partial';warn(result);}
  result.push(record);return record;
}
// Resolve overlap only when the reported total proves it. Missing/contradictory
// evidence keeps output unknown and pricing disabled, with a reported total or
// conservative lower bound retained. A zero total is never treated as a hint.
function outputInfo(input,output,read,write,reasoning,total,inclusive) {
  const base=number(input)!==null&&number(output)!==null?input+output+(inclusive?0:(number(read)??0)+(number(write)??0)):null;
  const r=number(reasoning),t=number(total);
  const separate=r!==null&&r>0&&base!==null&&t===base+r;
  const known=r===0||base!==null&&t===base||separate;
  return {separate,known,total:t,base};
}
function preserveOverlap(result,record,evidence) {
  if(!record||evidence.known)return;
  record.output=null;if(record.quality==='measured')record.quality='partial';
  if(evidence.total!==null&&evidence.total>0)record.totalTokens=evidence.total;
  warn(result,'USAGE_UNREPORTED');
}
function qwen(objects,salt) {
  const result=rows(),occurrences=new Map();
  for(const row of objects){
    if(row?.type!=='assistant'||!object(row.usageMetadata))continue;
    const u=row.usageMetadata,session=id(row.sessionId),time=timestamp(row.timestamp);
    if(!session||!time){warn(result);continue;}
    const key=JSON.stringify([session,time]),occurrence=occurrences.get(key)||0;occurrences.set(key,occurrence+1);
    const evidence=outputInfo(u.promptTokenCount,u.candidatesTokenCount,u.cachedContentTokenCount,null,u.thoughtsTokenCount,u.totalTokenCount,true);
    const record=add(result,'qwen',{input:u.promptTokenCount,output:u.candidatesTokenCount,cacheReadTokens:u.cachedContentTokenCount,reasoning:u.thoughtsTokenCount,totalTokens:u.totalTokenCount},
      {id:JSON.stringify([session,time,occurrence]),session,model:row.model,time,entry:'cli',outputExcludesReasoning:evidence.separate},salt,'inclusive');
    preserveOverlap(result,record,evidence);
    const meta=observe('qwen',session,row.cwd ?? null,salt);if(meta)result.sessions.push(meta);
  }
  return result;
}
function kilo(objects,salt) {
  const result=rows();
  for(const row of objects){
    if(row?.role!=='assistant'||!object(row.tokens))continue;
    const u=row.tokens,session=id(row.sessionID??row.session_id),message=id(row.id),time=row.time?.created??row.timestamp;
    const createdMs=parseTsMs(row.time?.created),completedMs=parseTsMs(row.time?.completed);
    const durationMs=createdMs!==null&&completedMs!==null?completedMs-createdMs:null;
    const evidence=outputInfo(u.input,u.output,u.cache?.read,u.cache?.write,u.reasoning,u.total,false);
    const record=add(result,'kilo',{input:u.input,output:u.output,cacheReadTokens:u.cache?.read,cacheWriteTokens:u.cache?.write,reasoning:u.reasoning,totalTokens:u.total},
      {id:session&&message?JSON.stringify(['cli',session,message]):null,session,model:row.modelID,provider:row.providerID,time,entry:'cli',outputExcludesReasoning:evidence.separate,durationMs},salt);
    preserveOverlap(result,record,evidence);
    if(record){
      // Kilo CLI inherits the OpenCode message schema. Use the same recorded
      // call evidence to suppress migrated/copied DBs across these sources.
      record.sharedKey=digest(salt,JSON.stringify(['shared-opencode-schema/2',message,record.timestamp,record.model]));
      record.sharedRecordIds=['opencode','mimo'].map(agent=>digest(salt,agent+':'+message)).concat(record.id);
    }
    const meta=observe('kilo',session,null,salt);if(meta)result.sessions.push(meta);
  }
  return result;
}
function kiloDatabase(data,salt) {
  const objects=[];let invalid=false;
  for(const row of data){
    let value;try{value=JSON.parse(row.data);}catch{invalid=true;continue;}
    if(!object(value)){invalid=true;continue;}
    objects.push({id:row.id,session_id:row.session_id,role:value.role,tokens:value.tokens,modelID:value.modelID,providerID:value.providerID,time:value.time});
  }
  const result=kilo(objects,salt);if(invalid)warn(result);return result;
}
function kimi(objects,salt,file) {
  const result=rows(),parts=file.split(path.sep),agentLayout=parts.at(-3)==='agents';
  const session=id(agentLayout?parts.at(-4):parts.at(-2)),lane=agentLayout?id(parts.at(-2)):'main',occurrences=new Map();
  for(const row of objects){
    const modern=row?.type==='usage.record';
    if(modern&&row.usageScope!=='turn')continue;
    if(!modern&&row?.message?.type!=='StatusUpdate')continue;
    const payload=row.message?.payload,u=modern?row.usage:payload?.token_usage;
    if(!object(u))continue;
    const time=modern?timestamp(row.time):typeof row.timestamp==='number'?timestamp(row.timestamp*1000):null;
    if(!session||!lane||!time){warn(result);continue;}
    const key=JSON.stringify([session,lane,time]),occurrence=occurrences.get(key)||0;occurrences.set(key,occurrence+1);
    const message=modern?null:id(payload?.message_id);
    const model=modern&&typeof row.model==='string'&&!row.model.startsWith('__')?row.model:undefined;
    add(result,'kimi',{input:modern?u.inputOther:u.input_other,output:u.output,cacheReadTokens:modern?u.inputCacheRead:u.input_cache_read,cacheWriteTokens:modern?u.inputCacheCreation:u.input_cache_creation,totalTokens:modern?undefined:u.total},
      {id:JSON.stringify([session,lane,modern?'code':'cli',message??time,message?0:occurrence]),session,model,time,entry:'cli'},salt);
  }
  const meta=observe('kimi',session,null,salt);if(meta)result.sessions.push(meta);
  return result;
}
function continueRows(data,salt) {
  const result=rows();
  for(const row of data){
    const time=typeof row.timestamp==='string'&&/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(row.timestamp)?row.timestamp.replace(' ','T')+'Z':null;
    const record=add(result,'continue',{input:row.tokens_prompt,output:row.tokens_generated},
      {id:Number.isSafeInteger(row.id)&&time?JSON.stringify([row.id,time]):null,model:row.model,provider:row.provider,time,entry:'desktop'},salt,'inclusive');
    if(record){record.quality='partial';record.measurementBasis='client-estimated';warn(result,'SOURCE_USAGE_ESTIMATED');}
  }
  return result;
}
function cleanQoderModel(value) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim().replace(/^(?:qoder-cn|qoder)\//i, '');
  if (!trimmed || /^(?:auto|<synthetic>)$/i.test(trimmed)) return null;
  return trimmed;
}
function qoderCacheWrite1h(usage) {
  const value = usage?.cache_creation?.ephemeral_1h_input_tokens;
  return Number.isSafeInteger(value) && value > 0 ? value : 0;
}
function qoder(objects, salt, fallbackSession = null) {
  const result = rows(), seen = new Map(), snapshots = new Map(), anchors = new Map(), occurrences = new Map();
  let session = id(fallbackSession), cwd = null, runtimeModel = null, runtimeProvider = null, lastBusinessModel = null;
  const note = (sid, dir = null, title = null, at = null) => {
    const meta = observe('qoder', sid, dir, salt, title);
    if (meta) {
      if (at) meta.at = at;
      mergeSessions(seen, [meta]);
    }
  };
  const hasPositive = (u, keys) => keys.some(k => { const v = number(u?.[k]); return v !== null && v > 0; });
  const pushSnap = record => {
    if (!record) return;
    const choice = selectUsageSnapshot(snapshots.get(record.id), record);
    if (choice.issue) warn(result, choice.issue);
    snapshots.set(record.id, choice.record);
  };
  for (const row of objects) {
    if (!object(row)) continue;
    const rowSession = id(row.sessionId ?? row.session_id) ?? session;
    if (rowSession) session = rowSession;
    const rowCwd = typeof row.cwd === 'string' ? row.cwd : typeof row.relocatedCwd === 'string' ? row.relocatedCwd : null;
    if (rowCwd) cwd = rowCwd;
    const rowTimeVal = row.timestamp ?? row.time;
    const rowTsMs = parseTsMs(rowTimeVal);
    const rowIso = timestamp(rowTimeVal);
    if (row.type === 'workspace-directories') {
      const firstDir = Array.isArray(row.directories) ? row.directories.find(d => typeof d === 'string' && d.trim()) : null;
      if (firstDir) cwd = firstDir;
      note(rowSession, cwd, null, rowIso);
      continue;
    }
    if (row.type === 'runtime-config') {
      const m = cleanQoderModel(row.model);
      if (m) runtimeModel = m;
      if (typeof (row.provider ?? row.providerId) === 'string' && (row.provider ?? row.providerId).trim()) runtimeProvider = (row.provider ?? row.providerId).trim();
      note(rowSession, cwd, null, rowIso);
      continue;
    }
    if (row.type === 'ai-title' || row.type === 'custom-title') {
      const title = typeof row.customTitle === 'string' ? row.customTitle : typeof row.aiTitle === 'string' ? row.aiTitle : typeof row.title === 'string' ? row.title : null;
      note(rowSession, cwd, title, rowIso);
      continue;
    }
    if (row.type === 'user') {
      const bm = cleanQoderModel(row.businessModelKey);
      if (bm) lastBusinessModel = bm;
      if (rowSession && rowTsMs !== null) anchors.set(rowSession, rowTsMs);
      note(rowSession, cwd, null, rowIso);
      continue;
    }
    const isCompleted = row.type === 'model.response.completed';
    if (row.type !== 'assistant' && !isCompleted) {
      if (rowIso) note(rowSession, cwd, null, rowIso);
      continue;
    }
    const msg = object(row.message) ? row.message : null;
    const data = isCompleted && object(row.data) ? row.data : null;
    const u = isCompleted ? data : (object(msg?.usage) ? msg.usage : object(row.usage) ? row.usage : null);
    note(rowSession, cwd, null, rowIso);
    const model = cleanQoderModel(msg?.model ?? data?.model ?? row.model) ?? lastBusinessModel ?? runtimeModel ?? 'unknown';
    const provider = (typeof (data?.provider ?? row.provider ?? row.providerId) === 'string' && (data?.provider ?? row.provider ?? row.providerId).trim())
      ? (data?.provider ?? row.provider ?? row.providerId).trim() : (runtimeProvider ?? undefined);
    const allTokenKeys = ['input_tokens','inputTokens','prompt_tokens','promptTokenCount','output_tokens','outputTokens','completion_tokens','candidatesTokenCount','cache_read_input_tokens','cacheReadInputTokens','cached_tokens','cachedContentTokenCount','cache_creation_input_tokens','cacheCreationInputTokens','thinking_tokens','reasoning_tokens','thoughtsTokenCount','total_tokens','totalTokens','totalTokenCount'];
    if (!object(u) || !hasPositive(u, allTokenKeys)) {
      // Managed Qoder models may scrub usage or emit only credits/context_usage_ratio.
      // Never fabricate char/4 estimates or zero-fill token counts.
      warn(result, 'USAGE_UNREPORTED');
      continue;
    }
    const time = timestamp(row.timestamp ?? row.time);
    if (!rowSession || !time) { warn(result); continue; }
    const start = anchors.get(rowSession);
    const durationMs = rowTsMs !== null && start !== undefined && rowTsMs >= start ? rowTsMs - start : null;
    if (anchors.has(rowSession)) anchors.delete(rowSession);
    const reqId = id(msg?.id) ?? id(row.request_id) ?? id(row.ids?.request_id) ?? id(row.uuid);
    let recordId = reqId;
    if (!recordId) {
      const occKey = JSON.stringify([rowSession, time]);
      const occ = occurrences.get(occKey) || 0;
      occurrences.set(occKey, occ + 1);
      recordId = JSON.stringify([rowSession, time, occ]);
    }
    const isGeminiShape = u.promptTokenCount != null || u.candidatesTokenCount != null || u.cachedContentTokenCount != null || u.thoughtsTokenCount != null || u.totalTokenCount != null;
    const isOpenAiShape = !isGeminiShape && u.input_tokens == null && u.inputTokens == null && (u.prompt_tokens != null || u.completion_tokens != null);
    const scratch = rows();
    let rec;
    if (isGeminiShape) {
      const evidence = outputInfo(u.promptTokenCount, u.candidatesTokenCount, u.cachedContentTokenCount, null, u.thoughtsTokenCount, u.totalTokenCount, true);
      rec = add(scratch, 'qoder', {
        input: u.promptTokenCount, output: u.candidatesTokenCount, cacheReadTokens: u.cachedContentTokenCount,
        reasoning: u.thoughtsTokenCount, totalTokens: u.totalTokenCount
      }, { id: recordId, session: rowSession, model, provider, time, entry: 'cli', outputExcludesReasoning: evidence.separate, durationMs }, salt, 'inclusive');
      preserveOverlap(scratch, rec, evidence);
    } else if (isOpenAiShape) {
      rec = add(scratch, 'qoder', {
        input: u.prompt_tokens, output: u.completion_tokens,
        cacheReadTokens: u.cached_tokens ?? u.prompt_tokens_details?.cached_tokens,
        cacheWriteTokens: u.cache_creation_input_tokens ?? u.cache_write_tokens,
        reasoning: u.reasoning_tokens ?? u.completion_tokens_details?.reasoning_tokens,
        totalTokens: u.total_tokens
      }, { id: recordId, session: rowSession, model, provider, time, entry: 'cli', durationMs }, salt, 'inclusive');
    } else {
      const writeVal = u.cache_creation_input_tokens ?? u.cacheCreationInputTokens ?? (object(u.cache_creation) ? ((number(u.cache_creation.ephemeral_5m_input_tokens) ?? 0) + (number(u.cache_creation.ephemeral_1h_input_tokens) ?? 0)) : undefined);
      rec = add(scratch, 'qoder', {
        input: u.input_tokens ?? u.inputTokens, output: u.output_tokens ?? u.outputTokens,
        cacheReadTokens: u.cache_read_input_tokens ?? u.cacheReadInputTokens,
        cacheWriteTokens: writeVal,
        reasoning: u.thinking_tokens ?? u.reasoning_tokens ?? u.reasoningTokens,
        totalTokens: u.total_tokens ?? u.totalTokens
      }, { id: recordId, session: rowSession, model, provider, time, entry: 'cli', durationMs }, salt, 'exclusive');
      if (rec) {
        if (typeof rec.inputUncached === 'number') rec.requestInputTokens = rec.inputUncached + (rec.cacheRead ?? 0) + (rec.cacheWrite ?? 0);
        const w1h = qoderCacheWrite1h(u);
        if (w1h > 0) rec.cacheWrite1h = Math.min(w1h, rec.cacheWrite ?? w1h);
      }
    }
    for (const code of scratch.warnings) warn(result, code);
    pushSnap(rec);
  }
  result.push(...snapshots.values());
  result.sessions = [...seen.values()];
  return result;
}
function qoderDatabase(data, salt) {
  const result = rows(), seen = new Map();
  let invalid = false;
  for (const row of data) {
    let tokenInfo;
    try { tokenInfo = typeof row.token_info === 'string' ? JSON.parse(row.token_info) : row.token_info; } catch { invalid = true; continue; }
    if (!object(tokenInfo)) { invalid = true; continue; }
    const prompt = number(tokenInfo.prompt_tokens ?? tokenInfo.input_tokens);
    const completion = number(tokenInfo.completion_tokens ?? tokenInfo.output_tokens);
    const cached = number(tokenInfo.cached_tokens ?? tokenInfo.cache_read_input_tokens);
    const sid = id(row.session_id);
    if (sid) { const meta = observe('qoder', sid, null, salt); if (meta) mergeSessions(seen, [meta]); }
    if ((prompt === null || prompt === 0) && (completion === null || completion === 0)) {
      warn(result, 'USAGE_UNREPORTED');
      continue;
    }
    let model = null;
    if (typeof row.model_info === 'string' && row.model_info.trim()) {
      try {
        const parsedModel = JSON.parse(row.model_info);
        model = cleanQoderModel(typeof parsedModel === 'string' ? parsedModel : parsedModel?.model_key ?? parsedModel?.modelKey ?? parsedModel?.model ?? parsedModel?.id ?? parsedModel?.name);
      } catch {
        model = cleanQoderModel(row.model_info);
      }
    }
    const rowId = id(row.id != null ? String(row.id) : null);
    add(result, 'qoder', {
      input: tokenInfo.prompt_tokens ?? tokenInfo.input_tokens,
      output: tokenInfo.completion_tokens ?? tokenInfo.output_tokens,
      cacheReadTokens: cached !== null ? cached : undefined,
      totalTokens: tokenInfo.total_tokens
    }, { id: rowId ? 'ide:' + rowId : null, session: sid, model: model ?? 'unknown', time: row.gmt_create, entry: 'desktop' }, salt, 'inclusive');
  }
  if (invalid) warn(result);
  result.sessions = [...seen.values()];
  return result;
}
module.exports={qwen,kilo,kiloDatabase,kimi,continueRows,qoder,qoderDatabase};
