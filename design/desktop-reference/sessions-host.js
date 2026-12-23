'use strict';
// M5: metadata/usage only. The small summary service is independent of the page.
(()=>{
 const bridge=window.usageBridge,demo=new URLSearchParams(location.search).has('demo'),snapshotOnly=!bridge&&!demo&&window.previewUsage?.schemaVersion==='LocalUsagePreviewV1';
 const state={list:null,listRange:null,error:false,loading:false,stale:true,drill:null,range:'today',labels:{},reading:null,also:[],compare:null,all:null},summaries=new Map();let labelsRead=null;let drills=0;let epoch=0,reading=null,reloadPending=false,recentList=null,recentReading=null,recentEpoch=0,recentStale=false,recentFailed=false,recentFailures=0,recentRetryAfter=0,holds=0,allReading=null,allEpoch=0;
 const nowMs=()=>typeof Date?.now==='function'?Date.now():0,backoffMs=failures=>Math.min(30000,3000*Math.pow(2,Math.max(0,failures-1)));
 const visible=()=>document.getElementById('main')?.dataset.currentView==='sessions',publish=()=>window.dispatchEvent(new Event('sessions-change'));
 const model=()=>window.sessionsModel.create({list:state.list,agent:'all',range:'today',sort:'cost',query:''},window),toast=text=>window.usageData?.toast(text);
 const demoPayload=()=>{const list=model().demoList();return window.settingsHost?.demo.get()==='empty'?{...list,sessions:[],unattributed:{}}:list;};
 async function load(range=state.range,force=true){
  if(!['today','7','30','all'].includes(range))throw Error('SESSION_SELECTION_INVALID');
  const alreadyCovers=!force&&state.list&&!state.stale&&!state.error&&(state.listRange===range||state.listRange==='all');
  if(range!==state.range){state.range=range;if(!alreadyCovers){state.stale=true;epoch++;if(reading)reloadPending=true;}}
  if(snapshotOnly){state.list=null;state.listRange=null;publish();return;}
  void loadLabels();
  if(!bridge){state.list=demoPayload();state.listRange='all';state.stale=false;if(holds)state.all=state.list;publish();return;}
  if(alreadyCovers){publish();return;}
  if(reading)return reading;
  if(!force&&state.list&&!state.stale&&!state.error&&state.listRange===state.range)return;
  const reqRange=state.range,version=epoch;state.loading=true;publish();
  reading=(async()=>{try{const list=await bridge.sessions({range:reqRange});if(version===epoch){state.list=list;state.listRange=reqRange;state.error=false;state.stale=false;if(reqRange==='all'&&holds)state.all=list;}}catch{state.error=true;if(state.list&&visible())toast('会话列表刷新失败，显示的是上一次的结果。');}finally{reading=null;state.loading=false;const rerun=reloadPending||(version!==epoch&&visible());reloadPending=false;if(rerun)void load();else publish();}})();return reading;
 }
 // Names and pins the person gives sessions (SESSIONS-NEXT-20261101.md): the app's own file, read once.
 function loadLabels(){if(labelsRead)return labelsRead;labelsRead=(async()=>{try{if(bridge?.sessionLabels){state.labels=await bridge.sessionLabels()||{};publish();}}catch{labelsRead=null;}})();return labelsRead;}
 // How far a conversation was read: only the turn number, saved quietly; a failed save costs nothing.
 async function position(key,turn){try{if(bridge?.setSessionLabel)state.labels=await bridge.setSessionLabel(key,{turn:turn>0?turn:null})||{};}catch{/* Not remembered this time. */}}
 async function label(key,patch){
  if(!/^[a-f0-9]{64}$/.test(key)&&!/^d\d+0+$/.test(key))return false;
  if(!bridge){const next={...state.labels[key],...patch};for(const name of ['alias','pinned','group'])if(!next[name])delete next[name];state.labels={...state.labels};if(Object.keys(next).length)state.labels[key]=next;else delete state.labels[key];publish();return true;}
  try{state.labels=await bridge.setSessionLabel(key,patch)||{};publish();return true;}catch{toast(patch.alias!==undefined?'保存会话名称失败':patch.group!==undefined?'保存分组失败':'置顶失败');return false;}
 }
 // The reading view (SESSIONS-READER-20261101.md): one session at a time, read from its file on request, never kept here.
 // Agents with a conversation reader derive from the canonical built-in agent catalogue.
 const isReadable=agent=>Boolean(window.agentCatalog?.isBuiltin?.(agent));
 // Several conversations may be open side by side (UI-SESSIONS-MULTI-20261102.md); each keeps its place when another closes.
 const MAX_ALSO=2,target=(session,slot)=>({key:session.key,slot,agent:session.agent,name:session.name||session.title||null,project:session.project||null,start:session.start,end:session.end,find:typeof session.find==='string'?session.find.slice(0,120):null,file:typeof session.file==='string'?session.file:null,itemIndex:Number.isInteger(session.itemIndex)&&session.itemIndex>=0?session.itemIndex:null,turn:Number.isInteger(session.turn)&&session.turn>0?session.turn:null});let slots=0;
 function read(session){if(!session||!isReadable(session.agent)){state.reading=null;state.also=[];publish();return;}state.also=state.also.filter(pane=>pane.key!==session.key);state.reading=target(session,state.reading?.slot??0);publish();}
 function readAlso(session){if(!state.reading||!isReadable(session?.agent)||state.reading.key===session.key||state.also.some(pane=>pane.key===session.key)||state.also.length>=MAX_ALSO)return;state.also=[...state.also,target(session,++slots)];publish();}
 function readInSlot(slot,session){if(!isReadable(session?.agent)||state.reading?.key===session.key||state.also.some(pane=>pane.key===session.key))return;if(state.reading?.slot===slot)state.reading=target(session,slot);else state.also=state.also.map(pane=>pane.slot===slot?target(session,slot):pane);publish();}
 function closePane(key){if(state.reading?.key===key){const [next,...rest]=state.also;state.reading=next??null;state.also=next?rest:[];}else state.also=state.also.filter(pane=>pane.key!==key);publish();}
 function compare(keys){state.compare=Array.isArray(keys)&&keys.length?keys.slice(0,2):null;publish();}
 // Figures of a conversation for a comparison: read when asked, no text of the conversation, not kept here.
 // Every session, whatever range the page shows, while something needs them: the reading page and the quick switch. It is let go with the last of them.
 async function loadAll(force=false){if(snapshotOnly){state.all=null;return;}if(!bridge){if(holds)state.all=demoPayload();publish();return;}if(allReading){if(force)allEpoch++;return allReading;}
  // The page already owns these exact saved facts. Share its reference while a reader
  // holds all. Consumers already see it through their fallback to state.list.
  if(!force&&holds&&state.listRange==='all'&&state.list&&!state.stale&&!state.loading){
   state.all=state.list;
   return;
  }
  const version=allEpoch;allReading=(async()=>{try{const list=await bridge.sessions({range:'all'});if(version===allEpoch&&holds)state.all=list;}catch{/* The page's own list stands in. */}finally{allReading=null;if(version!==allEpoch&&holds)void loadAll();else publish();}})();return allReading;}
 function holdAll(){holds++;if(!state.all)void loadAll();return ()=>{holds--;if(!holds){state.all=null;allEpoch++;}};}
 async function reloadAll(){allEpoch++;if(holds)await loadAll(true);if(visible())await load(state.range,true);}
 const demoInteractive=()=>!bridge&&!snapshotOnly;
 function demoSessionFor(key){
  const list=state.all?.sessions||state.list?.sessions||recentList?.sessions||[];
  return list.find(item=>item.key===key)||null;
 }
 function buildDemoTranscript(key){
  const session=demoSessionFor(key);
  const title=session?.title||'优化本地采集与交互体验';
  const project=session?.project||'helm';
  const agent=session?.agent||'codex';
  const baseMs=Date.parse(session?.start||new Date().toISOString())||Date.now();
  const at=mins=>new Date(baseMs+mins*60000).toISOString();
  const mainFile=project==='docs-site'?'docs/guide/getting-started.md':project==='shader-lab'?'src/shaders/grid.wgsl':'ui/src/pages/quota/guide.tsx';
  const testFile=project==='docs-site'?'tests/docs-nav.test.js':'tests/m1/quota-models.test.js';
  const diffText=`@@ -18,6 +18,12 @@\n-  return <Sheet open={!away} title="连接你的 Agent">\n+  return <Sheet open={!away} title={step === "discover" ? "欢迎使用 Helm" : "连接账号"}>\n+    {/* 单容器连续 3 步过渡，不再销毁弹窗 */}\n+    <StepIndicator current={step} />\n`;
  const items=[
   {kind:'user',time:at(0),text:`帮我在 ${project} 里完成「${title}」，改动前先定位关键文件并核对现有测试。`},
   {kind:'thinking',time:at(1),text:`先定位 ${mainFile} 和对应测试 ${testFile}，核对现有状态更新路径与边界条件，再做最小化改造。`},
   {kind:'tool',time:at(2),tool:{name:'read_file',summary:`读取 ${mainFile}`,output:`已读取 128 行：确认状态管理与现有事件契约。`,error:false}},
   {kind:'tool',time:at(4),tool:{name:'edit_file',summary:`更新 ${mainFile}`,output:diffText,error:false,change:{files:[{path:mainFile,kind:'edit',added:26,removed:8}],length:diffText.length}}},
   {kind:'assistant',time:at(5),usage:142800,text:`已完成核心改动并保持原有对外契约不变：\n\n1. 在 \`${mainFile}\` 中收敛了主路径状态流转，消除重复重挂载；\n2. 保留了原有快捷键与无障碍焦点回退；\n3. 下面运行单元测试验证回归。`},
   {kind:'user',time:at(8),text:'跑一下类型检查和测试，顺便确认示例模式也能正常点击交互。'},
   {kind:'tool',time:at(9),tool:{name:'run_command',summary:'npm run typecheck:ui && npm test',commands:['npm run typecheck:ui','node --test '+testFile],output:`✓ TypeScript 0 errors\n✓ ${testFile} 14/14 passing (412ms)`,error:false}},
   {kind:'tool',time:at(11),tool:{name:'edit_file',summary:`补充回归用例 ${testFile}`,output:`+ test('preserves continuous flow and demo preview', ...)`,error:false,change:{files:[{path:testFile,kind:'edit',added:18,removed:2}],length:96}}},
   {kind:'assistant',time:at(12),usage:96400,text:`验证全部通过：\n\n\`\`\`text\nTypecheck: PASS (0 errors)\nUnit tests: 14 / 14 PASS\n\`\`\`\n\n示例模式与本机真实路径均已对齐，你可以直接在右侧检查器切换查看本次修改的文件与执行的命令。`}
  ];
  return {schemaVersion:'TranscriptV2',agent,stamp:'demo-v1-'+key.slice(0,8),items,truncated:false,turns:2,tools:4,failed:0};
 }
 // Which other sessions changed a file: one batch per call, continued from its next offset; nothing is kept here.
 async function fileHistory(request){
  if(bridge?.transcriptFileHistory)return bridge.transcriptFileHistory(request);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  const sessions=(state.all?.sessions||state.list?.sessions||[]).slice(0,3);
  return {schemaVersion:'TranscriptFileHistoryV1',file:request?.path||'',results:sessions.map((s,i)=>({key:s.key,agent:s.agent,name:s.title||s.project||'示例会话',time:s.end,calls:i===0?2:1,added:26-i*6,removed:8-i*2})),searched:sessions.length,total:sessions.length,next:null};
 }
 async function facts(key){
  if(bridge?.transcriptFacts)return bridge.transcriptFacts(key);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  const t=buildDemoTranscript(key),session=demoSessionFor(key);
  const files=[];
  for(const item of t.items)for(const f of item.tool?.change?.files||[])files.push({path:f.path,added:f.added,removed:f.removed,calls:1});
  return {schemaVersion:'TranscriptFactsV1',agent:t.agent,stamp:t.stamp,turns:t.turns,tools:t.tools,failed:t.failed,commands:1,compactions:0,images:0,subagents:0,reported:session?.days?.reduce((n,d)=>n+d.totalTokens,0)??239200,first:t.items[0]?.time||null,last:t.items[t.items.length-1]?.time||null,files,truncated:false};
 }
 async function renameGroup(from,to){for(const [key,value] of Object.entries(state.labels))if(value.group===from)await label(key,{group:to});}
 async function transcript(key,previous){
  if(bridge?.transcript){const protocol=window.transcriptContinuation;if(!protocol)return bridge.transcript(key);return protocol.merge(previous,await bridge.transcript(key,protocol.request(previous)));}
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  return buildDemoTranscript(key);
 }
 // Search across conversations: one batch per call, continued from its next offset; results are not kept here.
 // One item in full and find over the full text of the open conversation; nothing is kept here.
 async function part(key,request){
  if(bridge?.transcriptPart)return bridge.transcriptPart(key,request);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  const t=buildDemoTranscript(key),item=t.items[request?.index??0];
  const text=request?.field==='output'||request?.field==='diff'?item?.tool?.output||'':item?.text||'';
  return {text,offset:0,total:text.length,next:null,clipped:false};
 }
 async function stamp(key){
  if(bridge?.transcriptStamp)return bridge.transcriptStamp(key);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  return {stamp:'demo-v1-'+key.slice(0,8)};
 }
 async function find(key,request){
  if(bridge?.transcriptFind)return bridge.transcriptFind(key,request);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  const needle=String(request?.query||'').trim().toLowerCase();
  if(!needle)return {hits:[],total:0};
  const t=buildDemoTranscript(key),hits=[];let total=0;
  t.items.forEach((item,index)=>{
   const hay=[item.text,item.tool?.summary,item.tool?.output].filter(Boolean).join('\n').toLowerCase();
   let pos=0,count=0;
   while((pos=hay.indexOf(needle,pos))!==-1){count++;pos+=needle.length;}
   if(count){hits.push({index,count});total+=count;}
  });
  return {hits,total};
 }
 // Copy a turn or save the conversation as Markdown (full text), and open a link the person clicked.
 async function copyTurns(key,request){
  try{
   if(bridge?.transcriptCopy){await bridge.transcriptCopy(key,request);toast(request?.plain?'已复制这条消息':'已复制这一轮');return true;}
   if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
   const t=buildDemoTranscript(key),text=t.items.map(item=>item.text||item.tool?.summary||'').filter(Boolean).join('\n\n');
   if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(text);
   toast(request?.plain?'已复制示例消息':'已复制示例对话内容');return true;
  }catch(error){if(/TRANSCRIPT_CHANGED/.test(String(error?.message)))throw error;toast('复制失败');return false;}
 }
 async function exportMarkdown(key,request){
  try{
   if(bridge?.transcriptExport){const result=await bridge.transcriptExport(key,request);if(result?.saved)toast('已导出对话');return Boolean(result?.saved);}
   if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
   toast('示例对话已准备好；桌面应用会弹出系统保存窗口导出 Markdown。');return true;
  }catch(error){if(/TRANSCRIPT_CHANGED/.test(String(error?.message)))throw error;toast('导出失败');return false;}
 }
 async function openLink(url){try{if(!bridge?.openLink)throw Error('LINK_PREVIEW');await bridge.openLink(url);return true;}catch{toast('无法打开这个链接');return false;}}
 async function search(request){
  if(bridge?.searchTranscripts)return bridge.searchTranscripts(request);
  if(!demoInteractive())throw Error('TRANSCRIPT_PREVIEW');
  const needle=String(request?.query||'').trim().toLowerCase();
  const list=(state.all?.sessions||state.list?.sessions||[]);
  const results=[];
  for(const session of list){
   const t=buildDemoTranscript(session.key);
   const snippets=[];let hits=0;
   for(const item of t.items){
    const raw=item.text||item.tool?.summary||'';
    const idx=needle?raw.toLowerCase().indexOf(needle):-1;
    if(idx!==-1){
     hits++;
     if(snippets.length<2)snippets.push({kind:item.kind,before:raw.slice(Math.max(0,idx-24),idx),match:raw.slice(idx,idx+needle.length),after:raw.slice(idx+needle.length,idx+needle.length+36)});
    }
   }
   if(hits)results.push({key:session.key,hits,snippets});
  }
  return {schemaVersion:'TranscriptSearchV1',results,searched:list.length,total:list.length,next:null};
 }
 // The recent list behind the summary card and the widgets. It has its own version, so a change of the page's range cannot
 // void it; what is on screen stays while newer data is read; a failed read says so and tries again with the next data.
 async function loadRecent(){if(snapshotOnly){recentList=null;return;}if(recentReading)return recentReading;const version=recentEpoch;recentReading=(async()=>{try{const list=bridge?await bridge.sessions({recent:true}):model().demoList();if(version===recentEpoch){recentList=list;recentStale=false;}recentFailed=false;recentFailures=0;recentRetryAfter=0;}catch{recentFailed=true;recentFailures=Math.min(recentFailures+1,5);recentRetryAfter=nowMs()+backoffMs(recentFailures);}finally{recentReading=null;publish();}})();return recentReading;}
 function wantRecent(){
  // The list and the right-hand overview share a statistics owner. Let the
  // page's selected range arrive before requesting the secondary recent rows.
  if(recentReading||visible()&&state.loading)return;
  if(recentFailed&&nowMs()<recentRetryAfter)return;
  if(!recentList||recentStale||recentFailed)void loadRecent();
 }
 function summary(date=model().today(),modelName='all'){
  if(!bridge?.sessionSummary)return null;
  const key=JSON.stringify([date,modelName]);let entry=summaries.get(key);
  if(entry&&entry.value===null&&!entry.pending&&nowMs()>=entry.retryAfter)entry=null;
  if(!entry){if(!summaries.has(key)&&summaries.size>=8)summaries.delete(summaries.keys().next().value);const prevFailures=summaries.get(key)?.failures||0,version=epoch;entry={value:null,pending:true,failures:prevFailures,retryAfter:0};summaries.set(key,entry);void bridge.sessionSummary({date,model:modelName}).then(value=>{if(version===epoch&&summaries.get(key)===entry){entry.value=value;entry.pending=false;entry.failures=0;entry.retryAfter=0;publish();}}).catch(()=>{if(version===epoch&&summaries.get(key)===entry){entry.pending=false;entry.failures=Math.min(entry.failures+1,5);entry.retryAfter=nowMs()+backoffMs(entry.failures);}});}
  return entry.value;
 }
 function count({agent='all',date=model().today(),model:modelName='all'}={}){if(bridge?.sessionSummary){const value=summary(date,modelName);return value?agent==='all'?value.count:value.agents[agent]||0:null;}if(!state.list)return null;return state.list.sessions.filter(s=>(agent==='all'||s.agent===agent)&&(modelName==='all'||s.models.includes(modelName))&&s.days.some(row=>row.date===date)).length;}
 async function copyText(text,kind='inspector'){
  const success=kind==='project'?'已复制项目工作目录路径':kind==='id'?'已复制完整会话 ID':'已复制到剪贴板',failure=kind==='project'?'复制项目路径失败':kind==='id'?'复制会话 ID失败':'复制失败';
  try{if(bridge?.copyText)await bridge.copyText(text);else if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(text);else throw Error('COPY_UNAVAILABLE');toast(success);return true;}catch{toast(failure);return false;}
 }
 async function openFolder(key,kind='row'){
  if(kind==='project'&&!key){toast('该项目未记录有效的工作目录');return false;}
  if(!bridge){toast('界面预览不调用系统资源管理器；桌面应用里会在资源管理器中打开对应工作目录。');return false;}
  try{const result=await bridge.openFolder(key);if(result?.opened)toast(kind==='project'?'已在文件资源管理器中打开项目目录':'已在文件资源管理器中打开工作目录');return Boolean(result?.opened);}catch(error){toast(error?.message?.includes('DIRECTORY_MISSING')?'工作目录在磁盘上不存在':kind==='row'&&error?.message?.includes('DIRECTORY_NOT_FOUND')?'该会话未记录有效的工作目录':kind==='project'?'打开项目目录失败':'打开工作目录失败');return false;}
 }
 async function copyResume(key){
  if(!bridge){
   if(demoInteractive()){
    const session=demoSessionFor(key),cmd=(session?.agent||'codex')+' --resume '+(session?.id||'demo0000');
    try{if(navigator.clipboard?.writeText)await navigator.clipboard.writeText(cmd);}catch{/* Clipboard optional in preview */}
    toast('已复制示例恢复命令：'+cmd);return true;
   }
   toast('界面预览不复制命令；桌面应用里会把恢复命令复制到剪贴板。');return false;
  }
  try{await bridge.copyResume(key);toast('已复制恢复命令，粘贴到 PowerShell 里执行即可回到该会话。');return true;}catch{toast('无法生成这个会话的恢复命令。');return false;}
 }
 // Other pages open the sessions page on an Agent and range; the page may mount after the request.
 function drillDown(agent='all',range='today',query=null){state.drill={agent,range,query:typeof query==='string'?query.slice(0,120):null,seq:++drills};publish();}
 function trimMemory(){if(bridge?.sessionSummary&&!visible()&&!state.reading&&!holds){state.list=null;state.listRange=null;state.stale=true;}}
 window.sessionsHost=Object.freeze({get:()=>state,list:()=>state.list,load,ensure:range=>load(range,false),reloadAll,labels:()=>state.labels,label,position,read,readAlso,readInSlot,closePane,compare,facts,renameGroup,holdAll,fileHistory,readable:isReadable,transcript,stamp,part,find,copyTurns,exportMarkdown,openLink,search,recent:()=>recentList,recentFailed:()=>recentFailed,loadRecent,wantRecent,summary,count,openFolder,copyResume,copyText,drillDown,snapshotOnly,trimMemory});
 // The pre-migration reader kept for the widgets, the usage page and the home page (list/loaded/reload/count).
 window.sessionsUi=Object.freeze({count,reload:load,drillDown,list:()=>state.list,get loaded(){return Boolean(state.list);}});
 window.addEventListener('ui-view-change',event=>{if(event.detail==='sessions'&&(!state.list||state.stale))void load(state.range,false);});
 // Collection busy/checkedAt notifications do not change the session facts.
 // The snapshot owner emits this only for changed facts (including repricing).
 window.addEventListener('usage-data-change',()=>{epoch++;state.stale=true;summaries.clear();recentEpoch++;recentStale=true;recentFailed=false;recentFailures=0;recentRetryAfter=0;allEpoch++;if(holds)void loadAll(true);if(visible())void load();else publish();});
 window.addEventListener('demo-state-change',()=>{void load();if(holds)void loadAll(true);});
 if(!bridge)void load();
})();
