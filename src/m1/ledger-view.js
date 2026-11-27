'use strict';
const {selectUsageSnapshot,keepIdentity}=require('./usage-snapshot');
const {parseTsMs}=require('./normalize');
// Shared in-memory reconciliation for GUI startup and read-only saved queries.
// The GUI supplies a backup callback; a reader supplies none and never persists.
function reconcile(state,beforeChange=()=>{},labels={}) {
  state.duplicateIds ||= {};
  const shared=new Map();
  for(const record of Object.values(state.records))if(record.sharedKey){
    const ownerId=shared.get(record.sharedKey);
    if(ownerId){
      const owner=state.records[ownerId],choice=selectUsageSnapshot(owner,record);
      if(state.duplicateIds[record.id]!==ownerId||choice.record!==owner){
        beforeChange();state.duplicateIds[record.id]=ownerId;state.records[ownerId]=keepIdentity(owner,choice.record);
      }
      if(choice.issue==='SOURCE_USAGE_CONFLICT')for(const agent of [owner.agent,record.agent]){
        const status=state.statuses[agent]||{agent,label:labels[agent],lastSuccess:null};
        state.statuses[agent]={...status,status:status.status==='not-detected'?status.status:'partial',errors:[...new Set([...(status.errors||[]),choice.issue])]};
      }
    }else{
      if(state.duplicateIds[record.id]&&state.records[state.duplicateIds[record.id]]?.sharedKey===record.sharedKey){beforeChange();delete state.duplicateIds[record.id];}
      shared.set(record.sharedKey,record.id);
    }
  }
  const records=Object.values(state.records).filter(record=>!state.duplicateIds[record.id]);
  const detailed=new Set(records.filter(r=>(r.agent==='workbuddy'||r.agent==='codex')&&r.accountingKind!=='session-aggregate'&&r.sessionKey).map(r=>r.agent+'\0'+r.sessionKey));
  for(const record of records)if((record.agent==='workbuddy'||record.agent==='codex')&&record.accountingKind==='session-aggregate'&&detailed.has(record.agent+'\0'+record.sessionKey)){
    beforeChange();delete state.records[record.id];
  }
  const codexTurMin=new Map();
  for(const r of records)if(r.agent==='codex'&&r.accountingKind==='token-usage-record'&&r.sessionKey){
    const ts=parseTsMs(r.timestamp);
    if(ts!==null){const prev=codexTurMin.get(r.sessionKey);if(prev===undefined||ts<prev)codexTurMin.set(r.sessionKey,ts);}
  }
  if(codexTurMin.size){
    const superseded=new Set();
    for(const r of Object.values(state.records))if(r.agent==='codex'&&r.accountingKind!=='token-usage-record'&&r.sessionKey){
      const minTs=codexTurMin.get(r.sessionKey),ts=parseTsMs(r.timestamp);
      if(minTs!==undefined&&ts!==null&&ts>=minTs-10_000)superseded.add(r.id);
    }
    if(superseded.size){
      beforeChange();
      for(const id of superseded)delete state.records[id];
      for(const [k,v] of Object.entries(state.duplicateIds))if(superseded.has(k)||superseded.has(v))delete state.duplicateIds[k];
    }
  }
}
module.exports={reconcile};
