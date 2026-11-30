'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {create}=require('../../design/desktop-reference/sessions-model'),usageMath=require('../../src/m1/usage-math'),displayValues=require('../../design/desktop-reference/display-values');
const day=(date='2026-10-26',values={})=>({date,totalTokens:10,records:1,pricedTokens:10,estimatedCostUsd:1,estimatedCostUpperUsd:3,inputUncached:6,output:2,cacheRead:2,cacheWrite:0,reasoning:0,...values});
const session=(key='a',values={})=>({key,agent:'codex',cwd:'C:\\Project',project:'Project',id:'long-session-identifier',models:['gpt-4.1'],start:'2026-10-26T09:00:00Z',end:'2026-10-26T09:30:00Z',days:[day()],resumable:true,...values});
function fixture(sessions=[],options={}){const state={list:{today:'2026-10-26',timezone:'UTC',sessions,unattributed:{}},agent:'all',range:'today',sort:'cost',query:'',...options};return {state,model:create(state,{usageMath,displayValues,agentCatalog:{agents:{codex:{name:'Codex'},claude:{name:'Claude & Code'}}}},{now:()=>Date.parse('2026-10-26T10:00:00Z')})};}

test('session time tips retain the native local full-date format across day and DST boundaries',()=>{
 const {model}=fixture();
 for(const start of ['2026-01-01T00:00:00Z','2026-03-08T06:59:59Z','2026-11-01T05:30:00Z','2026-12-31T23:59:59Z']){
  const end=new Date(Date.parse(start)+3600000).toISOString(),row=session('format',{start,end});row.totals=model.within(row,'0000-01-01','9999-12-31');
  const tip=model.sessionView(row,{total:row.totals.total}).timeTip;
  assert(tip.startsWith('开始: '+new Date(start).toLocaleString('zh-CN',{hour12:false})+'\n结束: '+new Date(end).toLocaleString('zh-CN',{hour12:false})+'\n'));
 }
});
test('within preserves range boundaries, upper bounds, unpriced fields and reported savings',()=>{const {model}=fixture(),s=session('a',{days:[day('2026-10-25'),day('2026-10-26',{estimatedCostUsd:null,estimatedCostUpperUsd:null,pricedTokens:0}),day('2026-10-27',{cacheSavingsUsd:.25})]});assert.equal(model.within(s,'2026-10-20','2026-10-24'),null);assert.deepEqual(model.within(s,'2026-10-26','2026-10-26'),{total:10,records:1,cost:null,upper:null,savings:null,priced:0});assert.deepEqual(model.within(s,'2026-10-25','2026-10-27'),{total:30,records:3,cost:2,upper:6,savings:.25,priced:20});});
test('S5 page summary uses group upper bounds, retaining the existing page/group totals',()=>{const {model}=fixture([session(),session('b',{cwd:'D:\\Other',project:'Other',days:[day(undefined,{estimatedCostUsd:2,estimatedCostUpperUsd:6})]})]);const view=model.pageSummary();assert.equal(view.cost,3);assert.equal(view.upper,9);assert.equal(view.total,20);assert.equal(view.sessions,2);assert.equal(view.estimate.text,displayValues.cost(3,9,1).text);});
test('groups merge case-insensitive directories, leave unknown last and search every model/id/agent',()=>{const {model,state}=fixture([session(),session('b',{cwd:'c:\\project',agent:'claude',models:['first','secret-model']}),session('u',{cwd:null,project:null,id:null})]);assert.deepEqual(model.groups().map(g=>g.sessions.length),[2,1]);assert.equal(model.groups().at(-1).unknown,true);state.query=' SECRET-MODEL ';assert.deepEqual(model.groups().flatMap(g=>g.sessions.map(s=>s.key)),['b']);state.query='claude & code';assert.equal(model.groups()[0].sessions.length,1);state.query='long-session';assert.equal(model.groups()[0].sessions.length,2);state.query='absent';assert.deepEqual(model.groups(),[]);});
test('single-group details match full grouping across projects, pins, collections, time, ranges, queries and unknown amounts',()=>{
 const rows=[session('a'),session('b',{cwd:'c:\\project',agent:'claude',days:[day(undefined,{estimatedCostUsd:null,estimatedCostUpperUsd:null,pricedTokens:0})]}),session('p',{cwd:'D:\\Pinned'}),session('u',{cwd:null,project:null,id:null}),session('old',{cwd:'D:\\Old',days:[day('2026-10-01')],end:'2026-10-01T10:00:00Z'})];
 const {model,state}=fixture(rows,{labels:{p:{pinned:true},a:{group:'work'},b:{group:'work',archived:true}}});
 for(const group of ['project','collection','time'])for(const range of ['today','all'])for(const query of ['','Project','absent']){
  Object.assign(state,{group,range,query});const all=model.groups();for(const key of [...rows.map(row=>row.key),'missing'])assert.deepEqual(model.groupFor(key),all.find(entry=>entry.sessions.some(row=>row.key===key))||null,{group,range,query,key});
 }
});
test('sorts keep cost/token/recent tie-breaks and missing groups remain last',()=>{const {model,state}=fixture([session('a'),session('b',{cwd:'D:\\Other',days:[day(undefined,{totalTokens:30,pricedTokens:30,estimatedCostUsd:.5,estimatedCostUpperUsd:.5})],end:'2026-10-26T09:40:00Z'}),session('u',{cwd:null,project:null,days:[day(undefined,{estimatedCostUsd:99,estimatedCostUpperUsd:99})]})]);assert.deepEqual(model.groups().map(g=>g.sessions[0].key),['a','b','u']);state.sort='tokens';assert.deepEqual(model.groups().map(g=>g.sessions[0].key),['b','a','u']);state.sort='recent';assert.deepEqual(model.groups().map(g=>g.sessions[0].key),['b','a','u']);});
test('breakdown distinguishes all unknown, partial reporting and explicit zero; rate requires complete inputs',()=>{const {model,state}=fixture(),s=session('a',{days:[day('2026-10-25',{inputUncached:null,cacheRead:null,cacheWrite:null}),day('2026-10-26',{cacheWrite:null})]});state.range='all';const parts=model.breakdown(s);assert.deepEqual(parts.cacheWrite,{value:null,partial:false});assert.deepEqual(parts.cacheRead,{value:2,partial:true});assert.equal(model.cacheRate(parts),null);assert.equal(model.fieldText(parts.cacheRead),'2（部分未报告）');s.days=[day(undefined,{inputUncached:0,cacheRead:0})];assert.equal(model.cacheRate(model.breakdown(s)),null);s.days=[day()];assert.equal(model.cacheRate(model.breakdown(s)),.25);assert.equal(model.fieldText({value:0,partial:false}),'0');});
test('duration formatting retains rounding, missing badge and same/cross-day time rules',()=>{const {model}=fixture();assert.deepEqual(model.durationParts(23.999*3600000),{unit:'d',days:1,hours:0});assert.equal(model.durationBadge(null,null),'');assert.equal(model.durationBadge('invalid','invalid'),'');assert.equal(model.durationText('2026-10-26T00:00:00Z','2026-10-26T00:00:00Z'),'持续约 1 秒');assert.equal(model.span(session()),'09:00–09:30');assert.match(model.span(session('a',{start:'2026-10-25T23:00:00Z'})),/10\/25.*23:00.*10\/26.*09:30/);});
test('G2 absent IDs are unrecorded; raw/escaped summaries have identical visible text',()=>{const {model,state}=fixture([session('a',{agent:'claude'})]);assert.equal(model.shortId(null),'未记录');assert.equal(model.shortId('123456789012345678'),'12345678…5678');assert.equal(model.agentSummary(state.list.sessions),'Claude & Code 1');assert.equal(model.displayModel('unknown'),'模型未记录');});
test('S9 keeps future same-day end times active and unknown details remain unpriced',()=>{const {model}=fixture(),s=session('a',{end:'2026-10-26T11:00:00Z',cwd:null,id:null,days:[day(undefined,{inputUncached:null,cacheRead:null,estimatedCostUsd:null,estimatedCostUpperUsd:null,pricedTokens:0})]});s.totals=model.within(s,'2026-10-26','2026-10-26');const detail=model.inspectorView(s,{name:'未知项目',total:10});assert.equal(detail.isRecent,true);assert.equal(detail.rateText,null);assert.equal(detail.estimate.lower,null);assert.equal(detail.partsRows[2].part.value,null);assert.match(detail.reason,/不能生成恢复命令/);assert.equal(model.recent({...s,end:'2026-10-25T23:59:59Z'}),false);});

test('time grouping follows the last activity day, pinned sessions lead and names come from the person or the Agent',()=>{
  const sessions=[session('a',{end:'2026-10-26T09:30:00Z'}),session('b',{end:'2026-10-25T09:30:00Z',days:[day('2026-10-25')],title:'Agent title'}),session('c',{end:'2026-10-21T09:30:00Z',days:[day('2026-10-21')]}),session('d',{end:'2026-10-01T09:30:00Z',days:[day('2026-10-01')]}),session('e',{end:'2026-09-01T09:30:00Z',days:[day('2026-09-01')]}),session('f',{cwd:'D:\\Other',project:'Other'})];
  const {model,state}=fixture(sessions,{range:'all',group:'time',labels:{a:{alias:'My name',pinned:true},b:{pinned:false}}});
  assert.deepEqual(model.groups().map(group=>[group.kind,group.name,group.sessions.map(item=>item.key).join()]),[['pinned','置顶','a'],['time','今天','f'],['time','昨天','b'],['time','近 7 天','c'],['time','近 30 天','d'],['time','更早','e']]);
  const rows=model.groups().flatMap(group=>group.sessions);
  assert.equal(rows.find(item=>item.key==='a').name,'My name');assert.equal(rows.find(item=>item.key==='b').name,'Agent title');assert.equal(rows.find(item=>item.key==='c').name,null);
  assert.equal(model.groupView(model.groups()[1]).pathText,'Other','a time group names its projects, not a directory');
  state.group='project';assert.deepEqual(model.groups().map(group=>group.kind),['pinned','project','project']);
  state.query='my name';assert.deepEqual(model.groups().flatMap(group=>group.sessions.map(item=>item.key)),['a']);
  state.query='agent title';assert.deepEqual(model.groups().flatMap(group=>group.sessions.map(item=>item.key)),['b']);
});
test('inspectorView projects range-scoped e2e primary and decode secondary perf without zero fabrication',()=>{
  const s=session('perf',{days:[day('2026-10-25',{perf:{durationMs:2000,durationRecords:1,e2eMs:2000,e2eRecords:1,e2eOutputTokens:100}}),day('2026-10-26',{perf:{durationMs:6000,durationRecords:1,firstTokenMs:2000,firstTokenRecords:1,e2eMs:6000,e2eRecords:1,e2eOutputTokens:600,decodeMs:4000,decodeRecords:1,decodeOutputTokens:600}})],perf:{durationMs:8000,durationRecords:2,firstTokenMs:2000,firstTokenRecords:1,e2eMs:8000,e2eRecords:2,e2eOutputTokens:700,decodeMs:4000,decodeRecords:1,decodeOutputTokens:600},modelStats:[{provider:'openai',model:'gpt-4.1',totalTokens:10,records:1,inputUncached:6,output:2,cacheRead:2,cacheWrite:0,reasoning:0,estimatedCostUsd:null,estimatedCostUpperUsd:null,perf:{durationMs:6000,durationRecords:1,firstTokenMs:2000,firstTokenRecords:1,e2eMs:6000,e2eRecords:1,e2eOutputTokens:600,decodeMs:4000,decodeRecords:1,decodeOutputTokens:600}}]});
  const {model,state}=fixture([s]);
  const todayGroup=model.groups()[0];
  const todayDetail=model.inspectorView(todayGroup.sessions[0],todayGroup);
  assert.equal(todayDetail.perf.speedKind,'e2e');
  assert.equal(todayDetail.perf.speed,'≈ 100 tok/s');
  assert.equal(todayDetail.perf.decodeSpeed,'≈ 150 tok/s');
  assert.equal(todayDetail.perf.ttft,'2.0s');
  assert.equal(todayDetail.perf.duration,'6.0s');
  assert.equal(todayDetail.modelDetails.length,1);
  assert.equal(todayDetail.modelDetails[0].cacheRate,'25.0%');
  assert.equal(todayDetail.modelDetails[0].perf.speedKind,'e2e');
  assert.equal(todayDetail.modelDetails[0].perf.speed,'≈ 100 tok/s');
  state.range='all';
  const allGroup=model.groups()[0];
  const allPerf=model.inspectorView(allGroup.sessions[0],allGroup).perf;
  assert.equal(allPerf.speedKind,'e2e');
  assert.equal(allPerf.speed,'≈ 88 tok/s');
  assert.equal(allPerf.decodeSpeed,'≈ 150 tok/s');
});
