'use strict';
const data = require('./provider-catalog.json');
const { geminiWebQuerySignature } = require('./system-tools');
const GEMINI_WEB_VARS = encodeURIComponent(JSON.stringify({ g1Request: { entrypoints: ['GEMINI_USAGE_SETTINGS_UPGRADE_BANNER'] }, workspaceRequest: { recommendationsForSurfaceRequests: [] } }));
const routes = Object.freeze(Object.fromEntries(Object.entries(data.routes).map(([id, route]) => [
  id,
  id === 'gemini-web'
    ? Object.freeze({ ...route, url: 'https://gemini.google.com/_/BardChatUi/graphql/schemas/GEMINI_WEB_GRAPHQL/executeQuery?query_signature=' + encodeURIComponent(geminiWebQuerySignature()) + '&variables=' + GEMINI_WEB_VARS })
    : Object.freeze(route)
])));
const loginContracts = Object.freeze(data.loginContracts);
const gaps = Object.freeze(data.gaps);
// Not something the provider publicly promises: a website session, an internal endpoint, a client's own login.
const experimental = route => route.provenance === 'undocumented-api' || route.websiteLogin === true || route.kind === 'google-internal' || /试验/.test(route.name);
const labelled = route => !experimental(route) || /试验/.test(route.name) ? route.name : /（推荐）$/.test(route.name) ? route.name.replace(/（推荐）$/, '（试验）') : route.name + '（试验）';
// Usage-only Agents whose account quota has a card and awaits its reader (docs/m2/UI-QUOTA-CARDS-BATCH-20261104.md). Adding a route is all a reader needs.
const planned = Object.freeze([...data.planned]);
const hasRoute = provider => Object.values(routes).some(route => route.provider === provider);
function capabilities() {
  const catalog = require('../m1/agent-catalog').agents;
  return Object.entries(catalog).filter(([provider, meta]) => !meta.custom && (!meta.usageOnly || hasRoute(provider) || planned.includes(provider))).map(([provider, meta]) => ({ provider, name: meta.name, mode: provider === 'codex' ? 'official-cli' : planned.includes(provider) && !hasRoute(provider) ? 'planned' : Object.values(routes).some(route=>route.provider===provider&&route.kind==='passive') ? 'passive' : hasRoute(provider) ? 'explicit-token' : 'not-connected',
    adapters: Object.entries(routes).filter(([, route]) => route.provider === provider).map(([id, route]) => ({ id, name: labelled(route), experimental: experimental(route), websiteLogin: route.websiteLogin === true, clientLogin: route.clientLogin === true, clientOnly: route.clientOnly === true, clientMode: ['opencode-go', 'deepseek-api', 'zai-cn', 'zai-global', 'cline-api', 'kimi-cli', 'kilo-api'].includes(id) ? 'key' : null, kind: route.kind || 'http', provenance: route.provenance, note: route.note })).sort((a, b) => Number(b.clientLogin) - Number(a.clientLogin)),
    login: loginContracts[provider] || { mode: 'api-key', label: '复用配置／API key 连接', note: '优先复用已配置的 key。没有 key 时可打开官方页面获取，输入一次后以 Windows 系统加密保存。服务商需要自行创建 key 时会明确提示。' },
    reason: gaps[provider] || (provider === 'codex' ? '通过官方 CLI 独立授权连接。' : '验证额度后加密保持连接；服务商未支持的授权方式不伪装为 OAuth。') }));
}
module.exports = { routes, capabilities, experimental };
