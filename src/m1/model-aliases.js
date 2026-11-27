'use strict';
// Suggestions only. No edit, network, or implicit price resolution occurs here.
const {isIdentifier}=require('./pricing');
const ALIAS_RULES=require('./model-rules.json').aliasRules;
const VENDORS=new Set(ALIAS_RULES.vendors);
const EXTRA_VENDORS=new Set(ALIAS_RULES.extraVendors);
const ANTIGRAVITY_FAMILIES=ALIAS_RULES.antigravityFamilies;
const EFFORT_SUFFIXES=ALIAS_RULES.effortSuffixes;
const CHANNEL_TIERS=ALIAS_RULES.channelTiers;
const EXACT_GROUPS=ALIAS_RULES.exactGroups;
const GEMINI_TOKEN_MAP=ALIAS_RULES.geminiTokenMap;
const GEMINI_ROLE_TOKENS=new Set(ALIAS_RULES.geminiRoleTokens);
const GEMINI_ROLE_FALLBACKS=ALIAS_RULES.geminiRoleFallbacks;
function signature(model){
  if(!isIdentifier(model))return null;
  let name=model.toLowerCase();const cut=name.indexOf('/');
  if(cut>=0){if(!VENDORS.has(name.slice(0,cut)))return null;name=name.slice(cut+1);}
  if(name.startsWith('antigravity-')){const rest=name.slice('antigravity-'.length);if(ANTIGRAVITY_FAMILIES.some(p=>rest.startsWith(p)))name=rest;}
  // Keep every version digit, release date and suffix. In particular latest,
  // thinking, pro, preview and dated releases are never stripped or conflated.
  return name.replace(/[._-]/g,'');
}
function keywordKey(model){
  if(!isIdentifier(model))return null;
  let name=model.trim().toLowerCase();
  for(let pass=0;pass<2;pass++){
    const cut=name.indexOf('/');
    if(cut>=0 && EXTRA_VENDORS.has(name.slice(0,cut)))name=name.slice(cut+1);
    else break;
  }
  for(const prefix of ['antigravity-','agy-']){
    if(name.startsWith(prefix)){const rest=name.slice(prefix.length);if(ANTIGRAVITY_FAMILIES.some(p=>rest.startsWith(p))){name=rest;break;}}
  }
  return name;
}
function keywordSignatures(model){
  const base=keywordKey(model);
  if(!base || base==='unknown')return [];
  const out=[],seen=new Set();
  const push=candidate=>{
    const key=candidate.replace(/[._:-]/g,'');
    if(!key || seen.has(key))return;
    seen.add(key);out.push(key);
  };
  let trimmed=base;
  for(let pass=0;pass<2;pass++){
    const matched=EFFORT_SUFFIXES.find(s=>trimmed.endsWith(s));
    if(!matched)break;
    trimmed=trimmed.slice(0,-matched.length);
    push(trimmed);
  }
  const lastDash=trimmed.lastIndexOf('-');
  const ch=(lastDash>0 && trimmed.length-lastDash===2 && /^[a-z]$/.test(trimmed.slice(lastDash+1)) && CHANNEL_TIERS.some(t=>trimmed.slice(0,lastDash).endsWith(t)))?trimmed.slice(0,lastDash):trimmed;
  if(ch!==trimmed)push(ch);
  const exactGroup=EXACT_GROUPS.find(g=>g.match.includes(ch));
  if(exactGroup){
    for(const candidate of exactGroup.candidates)push(candidate);
  }else if(/(?:-|:)free$/.test(ch)){
    const stripped=ch.replace(/(?:-|:)free$/,'');
    push(stripped+'-free');
    push(stripped+':free');
    push(stripped);
  }
  if(ch.startsWith('gemini-')){
    const tokens=new Set(ch.split('-'));
    let matchedToken=false;
    for(const [tok,targets] of Object.entries(GEMINI_TOKEN_MAP)){
      if(tokens.has(tok)){for(const t of targets)push(t);matchedToken=true;break;}
    }
    if(!matchedToken && [...tokens].some(t=>GEMINI_ROLE_TOKENS.has(t))){
      for(const [tier,targets] of Object.entries(GEMINI_ROLE_FALLBACKS)){
        if(tokens.has(tier)){for(const t of targets)push(t);break;}
      }
    }
  }
  push(ch);
  return out;
}
function suggest(observed,catalog,overrides={}){
  const index=new Map(),kwIndex=new Map();
  for(const [target,rates] of Object.entries({...catalog,...overrides})){
    const cut=target.indexOf('/'),provider=target.slice(0,cut),model=target.slice(cut+1),id=signature(model);
    if(!Number.isFinite(rates.inputUncached)||!Number.isFinite(rates.output)||['reference-unverified','official-thirdparty-unverified'].includes(rates.provenance))continue;
    const manual=Object.hasOwn(overrides,target),candidate={target,provider,model,origin:manual?'manual':rates.provenance,source:manual?null:rates.source||null,
      rates:Object.fromEntries(['inputUncached','output','cacheRead','cacheWrite'].map(f=>[f,Number.isFinite(rates[f])?rates[f]*1e6:null]))};
    if(id){if(!index.has(id))index.set(id,[]);index.get(id).push(candidate);}
    const kwBase=keywordKey(model);
    if(kwBase){const kwId=kwBase.replace(/[._:-]/g,'');if(kwId){if(!kwIndex.has(kwId))kwIndex.set(kwId,[]);kwIndex.get(kwId).push(candidate);}}
  }
  return Object.fromEntries(observed.map(row=>{
    const key=row.provider+'/'+row.model,id=signature(row.model);
    let all=(index.get(id)||[]).filter(c=>c.target!==key),matchedByKeyword=false;
    if(!all.length){
      for(const kw of keywordSignatures(row.model)){
        const found=(kwIndex.get(kw)||[]).filter(c=>c.target!==key);
        if(found.length){all=found;matchedByKeyword=true;break;}
      }
    }
    all.sort((a,b)=>Number(b.provider===row.provider)-Number(a.provider===row.provider)||a.target.localeCompare(b.target));
    return [key,{total:all.length,ambiguous:all.length>1,candidates:all.slice(0,8).map(c=>({...c,reason:matchedByKeyword?'按关键词与模型族匹配；请核对费率':c.model.toLowerCase()===row.model.toLowerCase()?'模型标识相同；请核对服务商与路由费率':'仅大小写、分隔符或明确厂商前缀不同；版本、日期与后缀保持一致'}))}];
  }));
}
module.exports={signature,keywordKey,keywordSignatures,suggest};
