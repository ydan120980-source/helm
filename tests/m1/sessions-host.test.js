'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),vm=require('node:vm'),path=require('node:path');
const source=fs.readFileSync(path.join(__dirname,'../../design/desktop-reference/sessions-host.js'),'utf8');
function fixture(protocol){const calls={list:[],summary:[],text:[],resume:[],folder:[],toast:[]},events=new EventTarget();let current='usage',now=1000;const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no;});return {promise,resolve,reject};};const bridge={sessions(){const pending=deferred();calls.list.push(pending);return pending.promise;},sessionSummary(selection){const pending=deferred();calls.summary.push({...pending,selection});return pending.promise;},onUpdate(){throw Error('status-only subscription must not invalidate session facts');},async copyText(text){calls.text.push(text);},async copyResume(key){calls.resume.push(key);},async openFolder(key){calls.folder.push(key);return {opened:true};}};const window={transcriptContinuation:protocol,usageBridge:bridge,sessionsModel:{create:()=>({today:()=> '2026-10-26'})},usageData:{toast:text=>calls.toast.push(text)},dispatchEvent:event=>events.dispatchEvent(event),addEventListener:(...args)=>events.addEventListener(...args)};vm.runInNewContext(source,{window,Date:{now:()=>now},location:{search:''},document:{getElementById:()=>({dataset:{currentView:current}})},Event,URLSearchParams,navigator:{}});return {host:window.sessionsHost,calls,update:()=>events.dispatchEvent(new Event('usage-data-change')),show:value=>{current=value;},advance:ms=>{now+=ms;},bridge};}
const flush=()=>new Promise(resolve=>setImmediate(resolve));

test('following sends only checkpoint metadata and merges into the current displayed transcript without retaining it',async()=>{
 const protocol=require('../../src/m1/transcript-continuation'),{host,bridge}=fixture(protocol),calls=[];
 let current={schemaVersion:'TranscriptV2',agent:'codex',stamp:'one',turns:1,tools:0,failed:0,truncated:false,items:[{kind:'user',time:null,text:'synthetic question'}]};
 bridge.transcript=async(key,proof)=>{calls.push({key,proof});return protocol.make(current,'own-session',proof);};
 const first=await host.transcript('opaque'),original=first.items[0];current={...current,stamp:'two',items:[...current.items,{kind:'assistant',time:null,text:'synthetic reply'}]};
 const second=await host.transcript('opaque',first);assert.equal(second.items[0],original);assert.equal(second.items[1].text,'synthetic reply');assert.equal(second.stamp,'two');
 assert.deepEqual(Object.keys(calls[1].proof).sort(),['count','digests']);assert.equal(calls[1].proof.count,1);assert.equal(JSON.stringify(host.get()).includes('synthetic question'),false);
 current={...current,stamp:'three',items:[{kind:'user',time:null,text:'rewritten original'}]};const third=await host.transcript('opaque',second);assert.equal(third.items.length,1);assert.equal(third.items[0].text,'rewritten original');
 const legacy=fixture();let legacyArgs;legacy.bridge.transcript=async(...args)=>{legacyArgs=args;return current;};assert.equal(await legacy.host.transcript('opaque',second),current);assert.deepEqual(legacyArgs,['opaque']);
});
test('holdAll shares the fresh all-range saved list, releases the hold, and never treats a partial range as all',async()=>{
 const {host,calls}=fixture(),load=host.load('all');calls.list[0].resolve({sequence:1,sessions:[{key:'saved-only'}]});await load;
 const release=host.holdAll();assert.equal(calls.list.length,1,'no duplicate full-list IPC');assert.equal(host.get().all,host.get().list,'one saved-facts reference');
 const releaseAgain=host.holdAll();release();assert.equal(host.get().all,host.get().list);releaseAgain();assert.equal(host.get().all,null);
 const partial=host.load('today');calls.list[1].resolve({sequence:1,sessions:[]});await partial;const end=host.holdAll();assert.equal(calls.list.length,3);calls.list[2].resolve({sequence:1,sessions:[{key:'outside-today'}]});await flush();assert.notEqual(host.get().all,host.get().list);end();assert.equal(host.get().all,null);
});
test('small summaries do not load full sessions, cache at most eight keys and ignore evicted/epoch results',async()=>{const {host,calls,update}=fixture();assert.equal(calls.list.length,0);assert.equal(host.count(),null);assert.equal(host.count(),null);assert.equal(calls.summary.length,1);calls.summary[0].resolve({count:3,agents:{codex:3}});await flush();assert.equal(host.count(),3);assert.equal(host.count({agent:'claude'}),0);for(let index=1;index<=8;index++)host.summary('2026-10-'+index);assert.equal(calls.summary.length,9);assert.equal(host.count(),null,'oldest key was evicted');assert.equal(calls.summary.length,10);const pending=calls.summary.at(-1);update();pending.resolve({count:99,agents:{}});await flush();assert.equal(host.count(),null,'old epoch cannot populate the new cache');assert.equal(calls.list.length,0);});
test('full list serializes, rejects old epochs, keeps saved data on failure and defers hidden reload',async()=>{const {host,calls,update,show}=fixture();show('sessions');const first=host.load();assert.equal(calls.list.length,1);assert.equal(host.get().loading,true);host.load();assert.equal(calls.list.length,1);update();calls.list[0].resolve({sequence:1});await first;await flush();assert.equal(host.list(),null);assert.equal(calls.list.length,2);calls.list[1].resolve({sequence:2});await flush();assert.equal(host.list().sequence,2);assert.equal(host.get().stale,false);const retry=host.load();calls.list[2].reject(new Error('synthetic'));await retry;assert.equal(host.list().sequence,2);assert.equal(host.get().error,true);assert.match(calls.toast.at(-1),/上一次/);show('usage');update();assert.equal(host.get().stale,true);assert.equal(calls.list.length,3);});
test('explicit actions pass exact text or opaque keys to existing bridge methods only',async()=>{const {host,calls}=fixture(),text="C:\\it's $(calc) `x`; dir";assert.equal(await host.copyText(text,'project'),true);assert.equal(await host.copyResume('opaque-session-key'),true);assert.equal(await host.openFolder('opaque-session-key'),true);assert.deepEqual(calls.text,[text]);assert.deepEqual(calls.resume,['opaque-session-key']);assert.deepEqual(calls.folder,['opaque-session-key']);assert.equal(calls.list.length,0);assert.equal(calls.summary.length,0);});
test('snapshot-only never invents sessions; the explicit synthetic demo follows its empty state',async()=>{let empty=false;function preview(snapshotOnly){const events=new EventTarget(),window={previewUsage:snapshotOnly?{schemaVersion:'LocalUsagePreviewV1'}:null,sessionsModel:require('../../design/desktop-reference/sessions-model'),usageMath:require('../../src/m1/usage-math'),displayValues:require('../../design/desktop-reference/display-values'),agentCatalog:require('../../src/m1/agent-catalog'),settingsHost:{demo:{get:()=>empty?'empty':'all'}},dispatchEvent:event=>events.dispatchEvent(event),addEventListener:(...args)=>events.addEventListener(...args)};vm.runInNewContext(source,{window,location:{search:snapshotOnly?'':'?demo=1'},document:{getElementById:()=>({dataset:{currentView:'sessions'}})},Event,URLSearchParams,navigator:{}});return {host:window.sessionsHost,change:()=>events.dispatchEvent(new Event('demo-state-change'))};}const snapshot=preview(true);assert.equal(snapshot.host.snapshotOnly,true);assert.equal(snapshot.host.list(),null);await snapshot.host.load();assert.equal(snapshot.host.count(),null);const demo=preview(false);assert.equal(demo.host.snapshotOnly,false);assert.equal(demo.host.count({agent:'codex'}),2);assert.equal(demo.host.count({agent:'claude'}),0);empty=true;demo.change();assert.equal(demo.host.list().sessions.length,0);assert.equal(demo.host.count(),0);});
test('A19: summary transient failure does not poison cache forever and retries only after cooldown backoff',async()=>{
 const {host,calls,advance}=fixture();
 assert.equal(host.summary('2026-10-26','all'),null);
 assert.equal(calls.summary.length,1);
 calls.summary[0].reject(new Error('transient store busy'));
 await flush();
 // Immediate re-read within cooldown must not loop
 assert.equal(host.summary('2026-10-26','all'),null);
 assert.equal(calls.summary.length,1,'must not retry immediately on re-render');
 // After 3s cooldown, next read retries and recovers without needing usage-data-change
 advance(3100);
 assert.equal(host.summary('2026-10-26','all'),null);
 assert.equal(calls.summary.length,2,'retries after cooldown expires');
 calls.summary[1].resolve({count:5,agents:{codex:5}});
 await flush();
 assert.equal(host.count({agent:'codex'}),5);
});
test('R1 regressions: concurrent loadAll retries after usage-data-change, hidden in-flight load stays deferred, trimMemory resets listRange, and demo empty applies to holdAll',async()=>{
 const {host,calls,update,show}=fixture();
 // 1. Concurrent loadAll() + usage-data-change must retry automatically rather than stranding state.all as null.
 const release=host.holdAll();
 assert.equal(calls.list.length,1);
 update();
 calls.list[0].resolve({sequence:1,sessions:[{key:'stale'}]});
 await flush();
 assert.equal(calls.list.length,2,'loadAll retries when epoch advanced mid-flight');
 calls.list[1].resolve({sequence:2,sessions:[{key:'fresh'}]});
 await flush();
 assert.equal(host.get().all?.sequence,2);
 release();
 // 2. In-flight load() hidden when usage-data-change fires must defer reload until visible again.
 show('sessions');
 const inflight=host.load('today');
 assert.equal(calls.list.length,3);
 show('usage');
 update();
 calls.list[2].resolve({sequence:3,sessions:[]});
 await inflight;
 await flush();
 assert.equal(calls.list.length,3,'hidden page must not reissue background bridge.sessions');
 // 3. trimMemory() clears listRange alongside list.
 show('sessions');
 const loaded=host.load('all');
 calls.list[3].resolve({sequence:4,sessions:[{key:'a'}]});
 await loaded;
 assert.equal(host.get().listRange,'all');
 show('usage');
 host.trimMemory();
 assert.equal(host.get().list,null);
 assert.equal(host.get().listRange,null);
 // 4. Demo empty mode must also return empty sessions for holdAll().
 const events=new EventTarget(),win={previewUsage:null,sessionsModel:require('../../design/desktop-reference/sessions-model'),usageMath:require('../../src/m1/usage-math'),displayValues:{mergePerf:()=>null,formatPerf:()=>null},agentCatalog:require('../../src/m1/agent-catalog'),settingsHost:{demo:{get:()=>'empty'}},dispatchEvent:e=>events.dispatchEvent(e),addEventListener:(...a)=>events.addEventListener(...a)};
 vm.runInNewContext(source,{window:win,location:{search:'?demo=1'},document:{getElementById:()=>({dataset:{currentView:'usage'}})},Event,URLSearchParams,navigator:{}});
 const relDemo=win.sessionsHost.holdAll();
 assert.equal(win.sessionsHost.get().all?.sessions?.length,0);
 relDemo();
});
