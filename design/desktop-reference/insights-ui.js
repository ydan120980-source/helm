'use strict';
(() => {
  const $=id=>document.getElementById(id),bridge=window.usageBridge;
  const state={draft:'',message:'',error:'',focusBudget:null,view:null,general:null,period:'monthly',project:'all',busy:false,dirty:false,version:0,open:new Set(),budgetOpen:new Set(),capOpen:new Set(),kind:'all',expanded:false};
  const model=window.sourcesModel.createInsights(state,window,()=>window.usageData?.collection?.());
  const {count,money,budgetMoney,cost,agent,PERIODS,budgetStates,budgetLabels,budgetKey,budgetName,attentionItems,item,capability:capabilityView}=model;
  const selection=()=>({period:state.period,project:state.project});
  const budgetOverview=()=>state.general?.budgetOverview;
  // The settings page's reprice block moved to the React layer with the page (M3, 2026-10-25).
  const visiblePage=()=>['projects','stats','sources','sessions','cost'].find(id=>$(id)&&!$(id).hidden);
  let revision=0,projectsDirty=false,sourcesDirty=false;
  function markBackgroundStale(){const page=visiblePage();if(page!=='projects')projectsDirty=true;if(page!=='sources')sourcesDirty=true;}
  function publish(){revision++;window.dispatchEvent(new CustomEvent('insights-change'));}
  function message(text,error=false){
    if(['projects','cost','sources'].includes(visiblePage())){state[error?'error':'message']=text;publish();return;}
    const current=visiblePage(),e=current&&document.querySelector('[data-insight-status="'+current+'"]');
    if(e){e.textContent=text;e.setAttribute('role',error?'alert':'status');}
  }
  function controls(){
    publish();
  }
  function runAction(action,value){
    if(action==='retry')void window.sourcesHost?.load(true);
    else if(action==='source')window.sourcesUi?.focus(value);
    else if(action==='pricing')pricing();
    else if(action==='view')window.usageData.view(value);
    else if(action==='budget')void openBudget(value);
  }
  // The sidebar count and other pages' notice lines follow every read, whether or not the sources page shows.
  function badge(){
    const open=attentionItems().filter(i=>!i.acknowledged),omitted=state.general?.omittedIssues||budgetOverview()?.omittedIssues;
    window.usageData?.badge?.('sources',open.length,(omitted?'已返回的事项中 ':'')+open.length+' 项需要处理');
  }
  function attention(){if(state.general)badge();}
  function openAttention(kind){
    state.kind=kind||'all';state.expanded=false;publish();window.usageData.view('sources');attention();
    // The React page draws the section; it may mount a frame after the view switch.
    const focus=(tries=0)=>{const section=$('sourcesAttentionSection');if(section){section.scrollIntoView({block:'start'});section.querySelector('h2')?.focus({preventScroll:true});}else if(tries<10)requestAnimationFrame(()=>focus(tries+1));};
    requestAnimationFrame(()=>focus());
  }
  async function openBudget(key){
    const row=budgetOverview()?.budgets.find(row=>budgetKey(row)===key);if(!row)return;
    state.period=row.period;state.project=row.state==='scope-missing'?'all':row.scope;
    state.dirty=false;state.budgetOpen.add(key);state.focusBudget=key;
    window.usageData.view('projects');await loadProjects();
  }
  // The sidebar and inline notices use the compact attention response. Only the
  // projects tab and source capabilities need a full workbench view.
  const pendingReads=new Map();
  function once(key,read){if(!pendingReads.has(key)){const p=read().finally(()=>pendingReads.delete(key));pendingReads.set(key,p);}return pendingReads.get(key);}
  function workbench(value){return once(JSON.stringify(value),()=>bridge.workbench(value));}
  async function load(detail,clearMessage){
    if(state.busy)return;
    if(!bridge){if(detail)message('请在桌面应用中查看本机项目与诊断。',true);return;}
    const version=++state.version;
    try{
      const [general,view]=await Promise.all([
        detail==='sources'||!bridge.attention?workbench({period:'total',project:'all'}):once('attention',()=>bridge.attention()),
        detail==='projects'?workbench(selection()):null
      ]);
      if(version!==state.version||state.busy)return;
      state.general=general;
      if(detail==='sources'||!bridge.attention)sourcesDirty=false;
      if(view){
        projectsDirty=false;
        state.view=view;
        if(!state.dirty)state.draft=view.budget.limitUsd==null?'':String(view.budget.limitUsd);
      }
      if(clearMessage){
        if(['projects','cost'].includes(visiblePage()))state.error='';
        else message('',true);
      }
      attention();controls();
    }catch(error){
      if(version!==state.version)return;
      if(detail==='projects'&&state.project!=='all'&&String(error).includes('WORKBENCH_SCOPE_INVALID')){
        state.project='all';state.dirty=false;return loadProjects(clearMessage);
      }
      if(detail)message((detail==='projects'?state.view:state.general)?'刷新失败，保留上一次结果；可重试。':'项目与诊断暂不可用，请重试。',true);
    }
  }
  function loadProjects(clearMessage=true){return load('projects',clearMessage);}
  function loadCurrent(){
    const page=visiblePage();
    return load(page==='sources'?'sources':(page==='projects'||page==='cost'&&document.querySelector('[data-cost-projects]'))?'projects':null,false);
  }
  async function act(task,text,resetDraft=false){
    if(state.busy)return;const origin=document.activeElement;state.busy=true;state.version++;controls();message('',true);message('');
    try{await task();if(resetDraft)state.dirty=false;if(text)message(text);}
    catch{message('操作未完成，原有数据和设置保持不变；请重试。',true);}
    finally{state.busy=false;controls();await loadCurrent();if(origin?.isConnected&&!origin.disabled&&origin.getClientRects().length)origin.focus({preventScroll:true});}
  }
  function pricing(){window.settingsUi.openSection('pricing');}
  function changeSelection(patch){Object.assign(state,patch,{dirty:false});publish();return loadProjects();}
  function saveBudget(raw){
    const text=raw.trim(),value=/^(?:\d+\.?\d*|\.\d+)$/.test(text)?Number(text):NaN;
    if(!Number.isFinite(value)||value<=0||value>1000000){message('请输入大于 0、不超过 1,000,000 的 USD 预算；移除预算请使用移除按钮。',true);return Promise.resolve();}
    return act(()=>bridge.saveWorkbench({kind:'budget',...selection(),limitUsd:value}),'预算已保存，仅用于本机估算提醒。',true);
  }
  function acknowledge(id,acknowledged){
    const issue=attentionItems().find(i=>i.id===id);if(!issue||issue.scope==='collection')return Promise.resolve();
    const budget=issue.scope==='budget'||issue.kind==='budget';
    return act(async()=>{
      const updated=await bridge.saveWorkbench({kind:'acknowledge',...(budget?{project:issue.evidence.scope,period:issue.evidence.period}:{period:'total',project:'all'}),id:issue.id,fingerprint:issue.fingerprint,acknowledged});
      if(!budget&&updated&&updated.issues){state.general=updated;attention();controls();}
    },'已更新事项状态。');
  }
  function acknowledgeMany(ids,acknowledged=true){
    const list=attentionItems().filter(i=>ids.includes(i.id)&&i.scope!=='collection');
    if(!list.length)return Promise.resolve();
    const generalItems=list.filter(i=>!(i.scope==='budget'||i.kind==='budget'));
    const budgetItems=list.filter(i=>i.scope==='budget'||i.kind==='budget');
    return act(async()=>{
      if(generalItems.length){
        const updated=await bridge.saveWorkbench({kind:'acknowledge',period:'total',project:'all',items:generalItems.map(i=>({id:i.id,fingerprint:i.fingerprint})),acknowledged});
        if(updated&&updated.issues){state.general=updated;attention();controls();}
      }
      for(const issue of budgetItems){
        await bridge.saveWorkbench({kind:'acknowledge',project:issue.evidence.scope,period:issue.evidence.period,id:issue.id,fingerprint:issue.fingerprint,acknowledged});
      }
    },'已更新事项状态。');
  }
  function notices(page){
    const open=attentionItems().filter(i=>!i.acknowledged),n=page==='budget'?(state.view?.issues||[]).filter(i=>i.target==='workbench'&&!i.acknowledged).length:open.filter(i=>i.kind===page).length;
    return {count:n,text:!n?'':page==='budget'?n+' 项预算提醒':page==='sessions'?'部分用量缺少项目归属'+(n>1?'等 '+n+' 项':''):n+' 项费用核对事项（未定价或用量不完整）'};
  }
  window.insightsHost=Object.freeze({
    version:()=>revision,available:Boolean(bridge),get:()=>({...state}),
    attention:kind=>attentionItems().filter(i=>!kind||i.kind===kind),
    items:()=>state.general?attentionItems().map(item):null,capabilityView,act:runAction,omitted:()=>({general:state.general?.omittedIssues||0,budget:budgetOverview()?.omittedIssues||0}),
    capability:agent=>state.general?.sources.find(s=>s.agent===agent)||null,
    notices,acknowledge:id=>acknowledge(id,true),acknowledgeMany:ids=>acknowledgeMany(ids,true),restore:id=>acknowledge(id,false),openAttention,openBudget,
    select:changeSelection,draft:text=>{state.dirty=true;state.draft=text;publish();},
    toggle:(kind,key,open)=>{const values=kind==='budget'?state.budgetOpen:state.open;if(open)values.add(key);else values.delete(key);publish();},
    budget:{save:saveBudget,remove:()=>act(()=>bridge.saveWorkbench({kind:'budget',...selection(),limitUsd:null}),'当前项目与周期的预算已移除。',true)},
    projects:{load:loadProjects,export:()=>act(async()=>{const result=await bridge.exportProjects(selection());message(result.canceled?'已取消导出。':'项目汇总已导出，不含绝对路径和原始身份。');},'')},
    format:{count,money,budgetMoney,cost,agent,budgetKey,budgetName,budgetStates,budgetLabels,periods:PERIODS}
  });
  window.addEventListener('ui-view-change',event=>{if(event.detail==='sources'&&(!(state.general?.sources?.length)||sourcesDirty))void load('sources',true);if(event.detail==='projects'&&(!state.view||projectsDirty))void load('projects',true);});
  // The sidebar count stays current after each collection, whichever page is open.
  window.addEventListener('usage-collection',()=>{if(!window.usageData.collection().collecting){markBackgroundStale();void loadCurrent();}});
  void loadCurrent();
  window.addEventListener('usage-collection',attention);
  bridge?.onUpdate(()=>{markBackgroundStale();void loadCurrent();});
  controls();
})();
