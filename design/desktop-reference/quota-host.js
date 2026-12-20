'use strict';
// M6: one owner for saved quota state, request serialization, preferences and explicit actions.
// Credentials are call-local arguments only. Published snapshots never contain form secrets.
(()=>{
 const bridge=window.quotaBridge,AUTO='agentusage.quotaAutoRefresh.v1',PREFS='agentusage.quotaCards.v1',FAILED='连接状态读取失败，保留上次显示。';
 let state={accounts:[],pendingLogin:null,executableAvailable:Boolean(bridge)},providerState=null,codex=[],example=false,requesting=false,refreshingAll=false,providerBatch=null,error='',message='',version=0,gridVersion=0,dataSignature='',signature='',loading=null,again=false,providerLoading=null,providerAgain=false,connecting=false,loadTimer=null,providerTimer=null,sourcesTimer=null;
 let raw;try{raw=localStorage.getItem(PREFS);}catch{}const context={prefs:window.quotaModel.parsePrefs(raw),showHidden:false,allLanes:false,live:[]};
 const controls=()=>window.quotaModel.createControls({state,example,requesting,bridge},window),accountStatus=a=>controls().accountStatus(a),disabledRefresh=a=>controls().disabledRefresh(a);
 const memory={agentCatalog:window.agentCatalog,connectionState:window.connectionState,displayValues:window.displayValues,quotaUi:{state:()=>state,accountStatus,disabledRefresh},providerQuotaUi:{state:()=>providerState,codex:()=>codex}};
 const model=window.quotaModel.create(context,memory),savedAuto=()=>{try{return localStorage.getItem(AUTO)==='1min'?'1min':'off';}catch{return'off';}};
 function publish(){const display={...context.prefs};delete display.slide;const facts=JSON.stringify([state,providerState,codex,example,requesting,refreshingAll,providerBatch,display,context.showHidden,context.allLanes]);if(facts!==dataSignature){dataSignature=facts;gridVersion++;}const next=JSON.stringify([gridVersion,context.prefs.slide,error,message,connecting]);if(next===signature)return;signature=next;version++;window.dispatchEvent(new Event('quota-change'));const warned=model.accounts().filter(a=>a.status.warn).length;window.usageData?.badge?.('quota',warned,warned+' 个额度连接需要处理');}
 function save(){try{localStorage.setItem(PREFS,JSON.stringify(context.prefs));}catch{}publish();}
 function providerWarnings(){if(providerState?.cacheError)message='本机额度记录异常，原文件已保留，请重试或重新连接。';else if(providerState?.cleanupError)message='连接已移除，部分本地临时目录未清理完成。';}
 function loadProviders(){if(!bridge?.providers)return Promise.resolve();if(providerLoading){providerAgain=true;return providerLoading;}providerLoading=(async()=>{try{const result=await bridge.providers();if(!result.ok)throw Error();providerState=result.state;if(message===FAILED)message='';const v2=await bridge.getV2();if(v2.ok)codex=v2.state.accounts.filter(row=>row.provider==='codex');providerWarnings();}catch{message=FAILED;}finally{providerLoading=null;publish();if(providerAgain){providerAgain=false;void loadProviders();}}})();return providerLoading;}
 function load(){if(!bridge)return Promise.resolve();if(loading){again=true;return loading;}loading=(async()=>{try{do{again=false;const result=await bridge.get();if(result.ok)state=result.state;}while(again);}catch{}finally{loading=null;publish();}})();return loading;}
 async function action(fn,skipProviders=false){if(requesting)return;requesting=true;error='';publish();try{const result=await fn();if(result?.state)state=result.state;if(!result?.ok)error=result?.error||'操作失败，上次数据保留。';}catch{error='桌面连接失败，上次数据保留。';}finally{requesting=false;publish();if(!skipProviders)void loadProviders();}}
 const readable=row=>!row.busy&&(row.passive||row.credentialReady||row.credentialRetryable)&&!(row.errorCode==='PROVIDER_RATE_LIMITED'&&Date.parse(row.nextRefreshAt)>Date.now());
 async function refreshProvider(row){try{const result=await bridge.providerAction({action:'refresh',id:row.id}),after=result.state?.accounts.find(value=>value.id===row.id);return result.ok&&after&&!after.errorCode?'success':'failed';}catch{return'failed';}}
 function applyDelta(payload){
  if(!payload||payload.delta!==true||!payload.account?.id)return false;
  if(payload.kind==='provider'){
   if(!providerState||!Array.isArray(providerState.accounts))return false;
   const idx=providerState.accounts.findIndex(row=>row.id===payload.account.id);
   if(idx<0)return false;
   const nextAccounts=providerState.accounts.slice();
   nextAccounts[idx]=payload.account;
   providerState={...providerState,accounts:nextAccounts};
   if(typeof payload.operationBusy==='boolean')state={...state,operationBusy:payload.operationBusy};
   publish();
   return true;
  }
  if(payload.kind==='codex'){
   let patched=false;
   if(Array.isArray(codex)){
    const cIdx=codex.findIndex(row=>row.id===payload.account.id);
    if(cIdx>=0){const nextCodex=codex.slice();nextCodex[cIdx]=payload.account;codex=nextCodex;patched=true;}
   }
   if(payload.legacyAccount&&Array.isArray(state.accounts)){
    const sIdx=state.accounts.findIndex(row=>row.id===payload.account.id);
    if(sIdx>=0){const nextState=state.accounts.slice();nextState[sIdx]=payload.legacyAccount;state={...state,accounts:nextState,...(typeof payload.operationBusy==='boolean'?{operationBusy:payload.operationBusy}:{})};patched=true;}
   }
   if(patched){publish();return true;}
  }
  return false;
 }
 function scheduleLoad(delayMs=120){if(loadTimer!==null)return;loadTimer=setTimeout(()=>{loadTimer=null;void load();},delayMs);}
 function scheduleProviderLoad(reloadSources=false,delayMs=120){if(providerTimer!==null)return;providerTimer=setTimeout(()=>{providerTimer=null;void loadProviders();if(reloadSources)void window.sourceConnectionsUi?.reload();},delayMs);}
 function scheduleSourcesReload(delayMs=600){if(sourcesTimer!==null)return;sourcesTimer=setTimeout(()=>{sourcesTimer=null;void window.sourceConnectionsUi?.reload();},delayMs);}
 async function refreshAll(){if(!bridge||example||refreshingAll||requesting||state.pendingLogin||!state.accounts.length&&!providerState?.accounts.length)return;refreshingAll=true;providerBatch=null;publish();try{if(window.__TAURI__){const result=await bridge.refreshAll();if(result?.state){state=result.state;providerBatch=result.state.lastProviderBatch||null;}if(!result?.ok)error=result?.error||'操作失败，上次数据保留。';}else{const rows=providerState?.accounts||[],ready=rows.filter(readable);const[results]=await Promise.all([Promise.all(ready.map(refreshProvider)),state.accounts.length?action(()=>bridge.refreshAll()):null]);providerBatch={success:results.filter(v=>v==='success').length,failed:results.filter(v=>v==='failed').length,skipped:rows.length-ready.length};}}catch{error='桌面连接失败，上次数据保留。';}finally{refreshingAll=false;publish();await loadProviders();}}
 async function closeLogin(){if(bridge&&(state.pendingLogin||requesting)){try{const result=await bridge.cancel();if(result?.state)state=result.state;}catch{error='取消失败，请关闭应用终止本次连接。';}}publish();}
 function setPreference(key,value){if(['measure','range','filter','slide'].includes(key))context.prefs[key]=value;save();}
 function rename(key,value){value=value.trim().slice(0,32);if(value)context.prefs.names[key]=value;else delete context.prefs.names[key];save();}
 function move(key,step){const keys=model.gridView().live.map(i=>i.key),from=keys.indexOf(key),to=from+step;if(from<0||to<0||to>=keys.length)return;[keys[from],keys[to]]=[keys[to],keys[from]];context.prefs.order=keys;save();}
 // 未隐藏的全部卡片，不跟随筛选；只复制本机显式请求的摘要。
 async function copySummary(){const grid=model.gridView();context.live=grid.live;const text=model.summary();if(!text){message='还没有可复制的额度。';publish();return false;}try{const result=await window.usageBridge?.copyText(text);message=result?.ok===false?'额度摘要未能复制。':'已复制 '+(text.split('\n').length-1)+' 张卡片的额度摘要。';publish();return result?.ok!==false;}catch{message='额度摘要未能复制。';publish();return false;}}
 async function connectProvider({route,method,id,alias,credential,project,userAgent,organization,workspace,remember,consent}){
  if(!bridge||connecting)return{ok:false,error:''};const website=route?.websiteLogin&&method==='website',client=route?.clientLogin&&['client','client-new'].includes(method),fresh=method==='client-new';if((website||client)&&!consent)return{ok:false,error:''};connecting=true;publish();
  const params=route?.kind==='google-internal'?{project}:route?.id==='workbuddy-web'&&!website?{userAgent}:route?.id==='claude-web'&&!website&&organization?{organization}:route?.id==='opencode-web'&&!website&&workspace?{workspace}:{};
  const priorAccounts=(providerState?.accounts||[]).filter(item=>item?.adapter===route?.id);
  const priorStamp=id?priorAccounts.find(item=>item.id===id)?.lastAttempt||'':null;
  try{const result=website||client?await bridge[website?'providerWebsiteLogin':'providerClientLogin']({adapter:route.id,alias,id,consent:true,...(fresh?{fresh:true}:{})}):id?await bridge.providerAction({action:'credential',id,credential,...params,remember}):await bridge.providerConnect({adapter:route.id,alias,credential:route.kind==='passive'?null:credential,...params,remember:route.kind!=='passive'&&remember});
   if(!result.ok)return{ok:false,manual:Boolean(client&&route.clientMode==='key'&&result.errorCode==='PROVIDER_CLIENT_CREDENTIAL_MISSING'),error:result.error||'连接未完成，请重试。'};providerState=result.state;providerWarnings();if(website){const afterAccounts=(result.state?.accounts||[]).filter(item=>item?.adapter===route?.id);const verified=id?afterAccounts.some(item=>item.id===id&&item.lastAttempt!==priorStamp&&!item.errorCode):afterAccounts.length>priorAccounts.length;if(!verified)return{ok:false,manual:true,error:'已打开官网登录页；请完成登录，再按下方说明继续连接。'};}await window.sourceConnectionsUi?.reload();return{ok:true,error:''};
  }catch{return{ok:false,error:'连接请求失败，请重试。'};}finally{connecting=false;publish();}
 }
 async function providerAction(kind,id){if(!bridge){if(!demoBoot||!providerState)return;if(kind==='remove'){providerState={...providerState,accounts:(providerState.accounts||[]).filter(a=>a.id!==id)};message='已移除示例账号。';publish();return;}if(kind==='refresh'){const nowIso=new Date().toISOString();providerState={...providerState,accounts:(providerState.accounts||[]).map(a=>a.id===id?{...a,lastAttempt:nowIso,quota:a.quota?{...a.quota,fetchedAt:nowIso}:a.quota}:a)};message='已刷新示例额度数据。';publish();return;}return;}if(kind==='passive-guide'){try{const result=await bridge.providerPassiveGuide(id);message=result.ok?'已复制配置片段；请本人合入现有状态栏配置，避免覆盖原有状态栏功能。未修改设置或网络规则。':result.error;}catch{message='配置片段未能复制。';}publish();return;}try{const result=await bridge.providerAction({action:kind,id});providerState=result.state;message=result.ok?'':result.error;providerWarnings();publish();await window.sourceConnectionsUi?.reload();}catch{message='额度操作未完成，保留上次显示。';publish();}}
 const demoBoot=!bridge&&typeof location!=='undefined'&&(new URLSearchParams(location.search).has('demo')||window.previewUsage?.schemaVersion!=='LocalUsagePreviewV1');
 function makeDemoQuotaV2(provider,plan,pools){
  const fetchedAt=new Date().toISOString(),fresh={state:'fresh',reason:null};
  return {schemaVersion:'AccountQuotaV2',provider,fetchedAt,incomplete:false,provenance:{kind:'demo',version:null},entitlement:{plan,state:'active',observedAt:fetchedAt,validUntil:null,cancelAt:null,issues:[],verificationRequired:false,freshness:fresh},pools,resetCredits:null,coverage:{fresh:pools.length,stale:0,cached:0,missing:0},partial:false,hasMeasurements:true};
 }
 function makeDemoWindow(id,label,role,cadence,durationMins,remainingPercent,hoursUntilReset){
  const now=Date.now(),fetchedAt=new Date(now).toISOString();
  return {id,label,unit:'percent',currency:null,total:null,used:null,reserved:null,remaining:null,remainingMode:'reported',remainingSource:'demo',usedPercent:100-remainingPercent,remainingPercent,availability:'available',requiresEntitlement:false,observedAt:fetchedAt,issues:[],state:'ok',freshness:{state:'fresh',reason:null},currentlyUsable:remainingPercent>0,role,cadence,durationMins,resetsAt:hoursUntilReset!==null?new Date(now+hoursUntilReset*3600000).toISOString():null};
 }
 function makeDemoBalance(id,label,unit,currency,total,remaining){
  const fetchedAt=new Date().toISOString();
  return {id,label,unit,currency,total:String(total),used:String(Math.max(0,total-remaining)),reserved:null,remaining:String(remaining),remainingMode:'reported',remainingSource:'demo',usedPercent:null,remainingPercent:null,availability:'available',requiresEntitlement:false,observedAt:fetchedAt,issues:[],state:'ok',freshness:{state:'fresh',reason:null},currentlyUsable:remaining>0,kind:'balance',validFrom:null,expiresAt:null};
 }
 function demoAccountFor(provider,alias){
  const now=Date.now(),fetchedAt=new Date(now).toISOString();
  if(provider==='antigravity')return {id:'demo-antigravity-'+(alias||'1'),adapter:'antigravity-cli',alias:alias||'工作账号',provider:'antigravity',status:'ready',errorCode:null,busy:false,remembered:true,credentialExpiresAt:null,passive:false,errorMessage:null,credentialReady:true,credentialRetryable:false,lastAttempt:fetchedAt,quota:makeDemoQuotaV2('antigravity','Pro',[{id:'gemini',label:'Gemini Models',scope:'model',modelIds:[],windows:[makeDemoWindow('ag-week','每周','primary','weekly',10080,76,94),makeDemoWindow('ag-5h','5 小时','secondary','rolling',300,100,4.5)],balances:[]}])};
  if(provider==='claude')return {id:'demo-claude-'+(alias||'1'),adapter:'claude-oauth',alias:alias||'个人账号',provider:'claude',status:'ready',errorCode:null,busy:false,remembered:true,credentialExpiresAt:null,passive:false,errorMessage:null,credentialReady:true,credentialRetryable:false,lastAttempt:fetchedAt,quota:makeDemoQuotaV2('claude','Max',[{id:'claude-main',label:'Claude 额度',scope:'account',modelIds:[],windows:[makeDemoWindow('cl-5h','5 小时','primary','rolling',300,16,1.8),makeDemoWindow('cl-week','每周','secondary','weekly',10080,62,82)],balances:[]}])};
  if(provider==='workbuddy')return {id:'demo-workbuddy-'+(alias||'1'),adapter:'workbuddy-web',alias:alias||'个人积分',provider:'workbuddy',status:'ready',errorCode:null,busy:false,remembered:true,credentialExpiresAt:null,passive:false,errorMessage:null,credentialReady:true,credentialRetryable:false,lastAttempt:fetchedAt,quota:makeDemoQuotaV2('workbuddy','积分包',[{id:'wb-wallet',label:'可用积分',scope:'account',modelIds:[],windows:[],balances:[makeDemoBalance('wb-total','可用积分','credits',null,3300,3298)]}])};
  if(provider==='deepseek')return {id:'demo-deepseek-'+(alias||'1'),adapter:'deepseek-web',alias:alias||'DeepSeek 账户',provider:'deepseek',status:'ready',errorCode:null,busy:false,remembered:true,credentialExpiresAt:null,passive:false,errorMessage:null,credentialReady:true,credentialRetryable:false,lastAttempt:fetchedAt,quota:makeDemoQuotaV2('deepseek','按量余额',[{id:'ds-wallet',label:'人民币账户',scope:'account',modelIds:[],windows:[],balances:[makeDemoBalance('ds-cny','总可用余额','currency','CNY',100,42.6)]}])};
  const cap=model.capabilities().find(item=>item.provider===provider);
  return {id:'demo-'+provider+'-'+Date.now(),adapter:cap?.adapters?.[0]?.id||provider,alias:alias||cap?.name||provider,provider,status:'ready',errorCode:null,busy:false,remembered:true,credentialExpiresAt:null,passive:false,errorMessage:null,credentialReady:true,credentialRetryable:false,lastAttempt:fetchedAt,quota:makeDemoQuotaV2(provider,'示例订阅',[{id:provider+'-main',label:'主周期',scope:'account',modelIds:[],windows:[makeDemoWindow(provider+'-w1','每周','primary','weekly',10080,82,72)],balances:[]}])};
 }
 function demoCapabilities(){
  const routeDefs={
   antigravity:[{id:'antigravity-cli',name:'Antigravity 官方登录',experimental:false,websiteLogin:false,clientLogin:true,clientOnly:false,clientMode:null,kind:'oauth',provenance:'official',note:'复用本机 Antigravity 登录读取额度。'}],
   claude:[{id:'claude-oauth',name:'Claude Code 官方登录',experimental:false,websiteLogin:false,clientLogin:true,clientOnly:false,clientMode:null,kind:'oauth',provenance:'official',note:'复用本机 Claude Code 授权读取额度。'}],
   cursor:[{id:'cursor-web',name:'Cursor 网页登录',experimental:false,websiteLogin:true,clientLogin:true,clientOnly:false,clientMode:null,kind:'cookie',provenance:'web',note:'复用本机登录或在浏览器授权读取。'}],
   workbuddy:[{id:'workbuddy-web',name:'WorkBuddy 客户端登录',experimental:false,websiteLogin:true,clientLogin:true,clientOnly:false,clientMode:null,kind:'cookie',provenance:'web',note:'复用 WorkBuddy 登录态读取积分。'}],
   deepseek:[{id:'deepseek-web',name:'DeepSeek 账户登录',experimental:false,websiteLogin:true,clientLogin:true,clientOnly:false,clientMode:null,kind:'cookie',provenance:'web',note:'读取 DeepSeek 账户可用余额。'}],
   gemini:[{id:'gemini-code-assist',name:'Gemini CLI 登录',experimental:false,websiteLogin:false,clientLogin:true,clientOnly:false,clientMode:null,kind:'google-internal',provenance:'official',note:'复用本机 Gemini CLI 登录读取额度。'}],
   opencode:[{id:'opencode-zen',name:'OpenCode 登录',experimental:false,websiteLogin:false,clientLogin:true,clientOnly:false,clientMode:null,kind:'oauth',provenance:'official',note:'在浏览器授权连接 OpenCode 额度。'}],
   zcode:[{id:'zcode-device',name:'ZCode 浏览器授权',experimental:false,websiteLogin:false,clientLogin:true,clientOnly:false,clientMode:null,kind:'oauth',provenance:'official',note:'在浏览器授权连接 ZCode 额度。'}],
   mimo:[{id:'mimo-web',name:'MiMo Code 网页登录',experimental:false,websiteLogin:true,clientLogin:false,clientOnly:false,clientMode:null,kind:'cookie',provenance:'web',note:'通过浏览器登录读取 MiMo Code 额度。'}],
   qoder:[{id:'qoder-web',name:'Qoder 账户登录',experimental:false,websiteLogin:true,clientLogin:true,clientOnly:false,clientMode:null,kind:'cookie',provenance:'web',note:'读取 Qoder 积分池周期。'}]
  };
  const planned=new Set(['copilot','cline','qwen','kilo','kimi']);
  return Object.entries(window.agentCatalog.agents).filter(([,meta])=>!meta.custom).map(([provider,meta])=>({
   provider,
   name:meta.name,
   mode:provider==='codex'?'official-cli':planned.has(provider)?'planned':routeDefs[provider]?'connectable':'usage-only',
   adapters:routeDefs[provider]||[],
   reason:provider==='codex'?'通过官方 CLI 独立授权连接。':planned.has(provider)?'读取待接入':routeDefs[provider]?'支持一键体验连接。':'仅统计本机用量。'
  }));
 }
 function buildExampleBundle(){
  const fetchedAt=new Date().toISOString();
  const codexList=[{id:'example-codex-0',alias:'个人 · 示例',plan:'Plus',status:'ready',quota:{fetchedAt,resetCredits:2,windows:[{name:'codex',durationMins:300,usedPercent:24,remainingPercent:76,resetsAt:new Date(Date.now()+3.2*3600000).toISOString()},{name:'codex',durationMins:10080,usedPercent:38,remainingPercent:62,resetsAt:new Date(Date.now()+96*3600000).toISOString()}]}}];
  const providerAccounts=[demoAccountFor('antigravity','账号 1'),demoAccountFor('claude','个人账号'),demoAccountFor('workbuddy','账号 2'),demoAccountFor('deepseek','DeepSeek 账户')];
  return {codexList,providerAccounts};
 }
 function toggleExample(){
  example=!example;
  if(example){
   const bundle=buildExampleBundle();
   state={...state,accounts:bundle.codexList};
   providerState={schemaVersion:'ProviderQuotaStateV1',experimentalEnabled:true,refreshConcurrency:{},capabilities:demoCapabilities(),cacheError:null,cleanupError:null,pendingWebsiteLogin:null,accounts:bundle.providerAccounts};
  }else{
   state={...state,accounts:[]};
   providerState={schemaVersion:'ProviderQuotaStateV1',experimentalEnabled:true,refreshConcurrency:{},capabilities:demoCapabilities(),cacheError:null,cleanupError:null,pendingWebsiteLogin:null,accounts:[]};
  }
  publish();
 }
 function connectDemo(agent,alias){
  if(bridge||!demoBoot)return;
  example=true;
  const fetchedAt=new Date().toISOString();
  if(agent==='codex'){
   const nextAccount={id:'example-codex-'+Date.now(),alias:alias||'Codex 示例账号',plan:'Plus',status:'ready',quota:{fetchedAt,resetCredits:2,windows:[{name:'codex',durationMins:300,usedPercent:18,remainingPercent:82,resetsAt:new Date(Date.now()+4.2*3600000).toISOString()},{name:'codex',durationMins:10080,usedPercent:28,remainingPercent:72,resetsAt:new Date(Date.now()+110*3600000).toISOString()}]}};
   state={...state,accounts:[...state.accounts.filter(a=>a.alias!==nextAccount.alias),nextAccount]};
   publish();
   return;
  }
  const existing=providerState?.accounts||[];
  const nextRow=demoAccountFor(agent,alias);
  providerState={schemaVersion:'ProviderQuotaStateV1',experimentalEnabled:true,refreshConcurrency:{},capabilities:demoCapabilities(),cacheError:null,cleanupError:null,pendingWebsiteLogin:null,accounts:[...existing.filter(a=>!(a.provider===agent&&a.alias===nextRow.alias)),nextRow]};
  publish();
 }
 window.quotaHost=Object.freeze({version:()=>version,gridVersion:()=>gridVersion,get:()=>({state,providerState,codex,example,requesting,refreshingAll,providerBatch,error,message,connecting,prefs:context.prefs,showHidden:context.showHidden,allLanes:context.allLanes}),state:()=>state,providers:()=>providerState,codex:()=>codex,model,accountStatus,disabledRefresh,available:Boolean(bridge),load,loadProviders,refreshAll,copySummary,toggleExample,connectDemo,canAdd:()=>Boolean(bridge&&!example&&!state.pendingLogin&&!requesting&&state.executableAvailable),login:alias=>action(()=>bridge.login(alias.trim()||'Codex 账号')),closeLogin,choose:()=>{if(bridge&&!state.operationBusy&&!requesting)void action(()=>bridge.chooseExecutable());},refresh:id=>{if(!bridge){if(!demoBoot)return;const nowIso=new Date().toISOString();state={...state,accounts:state.accounts.map(v=>v.id===id?{...v,quota:v.quota?{...v.quota,fetchedAt:nowIso}:v.quota}:v)};message='已刷新示例额度数据。';publish();return;}const a=state.accounts.find(v=>v.id===id);if(!example&&!(a&&disabledRefresh(a)))void action(()=>bridge.refresh(id));},remove:id=>{if(!bridge){if(!demoBoot)return;state={...state,accounts:state.accounts.filter(v=>v.id!==id)};message='已移除示例账号。';publish();return;}if(!example)void action(()=>bridge.remove(id));},setAuto:value=>{value=value==='off'?'off':'1min';try{localStorage.setItem(AUTO,value);}catch{}void action(()=>bridge.setAutoRefresh(value));},setPreference,rename,move,toggleHidden:key=>{context.prefs.hidden=context.prefs.hidden.includes(key)?context.prefs.hidden.filter(v=>v!==key):[...context.prefs.hidden,key];save();},showHidden:()=>{context.showHidden=!context.showHidden;publish();},allLanes:()=>{context.allLanes=!context.allLanes;publish();},reorder:(keys,focused)=>{context.prefs.order=model.mergeOrder(model.gridView().live,keys);if(focused&&keys.includes(focused))message='已移到第 '+(keys.indexOf(focused)+1)+' 位。';save();},providerAction,connectProvider,cancelProvider:()=>{if(connecting)void bridge.providerWebsiteCancel().catch(()=>{});},guide:async id=>{try{const result=await bridge.providerGuide(id);return result.ok?'':result.error;}catch{return'官方说明未能打开。';}},setMessage:text=>{message=text;publish();}});
 const unsubscribers=[bridge?.onUpdate(()=>{scheduleLoad();scheduleProviderLoad(false);}),bridge?.onProviderUpdate(payload=>{if(applyDelta(payload)){scheduleSourcesReload();return;}scheduleProviderLoad(true);})];window.addEventListener('pagehide',()=>{if(loadTimer!==null){clearTimeout(loadTimer);loadTimer=null;}if(providerTimer!==null){clearTimeout(providerTimer);providerTimer=null;}if(sourcesTimer!==null){clearTimeout(sourcesTimer);sourcesTimer=null;}for(const unsubscribe of unsubscribers)unsubscribe?.();});
 // Memory-only reads restore display. The service owns the one shared automatic-refresh timer.
 if(bridge){void action(()=>bridge.get(),true).then(()=>{if(savedAuto()==='1min'&&state.autoRefresh==='off'&&!example)void action(()=>bridge.setAutoRefresh('1min'));});void loadProviders();document.title='Helm';}
 if(demoBoot&&!example)toggleExample();
 else publish();
})();
