'use strict';
// 额度监控的账号卡片（所有者 2026-10-27：卡片保持原样）。The quota page moved to the React layer, but
// its approved account cards retain their leaf DOM: this module owns card rendering and card-moving
// code, unchanged apart from where the state comes from (window.quotaHost, the same host the React
// page reads) and where the details and connection sheets open (window.quotaUi, the React page).
// Cards render into #quotaCards between the page's two React islands. Shapes, ownership rules and
// owner decisions: UI-QUOTA-V4-CARDS-20261022.md, UI-QUOTA-GROUPS-20261023.md, UI-QUOTA-PAGE-20261027.md.
(() => {
  const host = window.quotaHost; if (!host) return;
  const model = host.model, prefs = () => host.get().prefs;
  const $ = id => document.getElementById(id);
  const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const icon = name => '<img src="assets/ui/' + name + '.svg" alt="">';
  const logo = model.logo;
  const at = model.at;
  const LIFECYCLE = model.LIFECYCLE;
  const BLOCKING = model.BLOCKING;
  const DAY = model.DAY;
  // Which connected cards the page shows; hidden cards stay hidden whatever the filter.

  // A reported decimal string for reading: digit groups and at most two decimals (currency always
  // two), rounded on the digits themselves so large values are never passed through a float.
  function decimal(value, currency) {return model.decimal(value,currency);}
  const unitOf = model.unitOf;
  const known = model.known;
  // "1,200 / 1,300 积分", "未知", "无限"; exact: the reported strings.
  function amount(item, exact) {return model.amount(item,exact);}
  const exactAmount = model.exactAmount;
  // Only the remaining part, for places too narrow for "remaining / total".
  const remainingText = model.remainingText;

  // Percentage windows, and every amount (amount windows and balances) in reading order. Several
  // pools of one Agent are named by their own label (WorkBuddy package names), never by pool id.
  function parts(quota) {return model.parts(quota);}
  // The figure the remaining/used switch asks for; unknown stays unknown.
  function percentOf(item) {return model.percentOf(item);}
  // Past its reset the observed value is stale, whatever it said: it needs a refresh, not a verdict.
  const isStale = model.isStale;
  // Under the window name: when it resets, or why it cannot be used.
  function windowNote(item) {return model.windowNote(item);}
  function moneyNote(entry) {return model.moneyNote(entry);}
  // How much of the window's time is left (0–1), when the service reports both its length and reset.
  function timeLeft(item) {return model.timeLeft(item);}
  // An estimate, labelled as one: the share of quota left against the share of time left, once a
  // tenth of the window has passed. It never colours usage as good or bad.
  function pace(item) {return model.pace(item);}
  // Card short names and dark-mode mark tones come from the canonical agent catalogue.
  const CARD_NAMES = window.agentCatalog?.cardNames || {};
  const CASH = { USD: '$', CNY: '¥' };
  const MARK_TONE = window.agentCatalog?.markTone || {};
  const cash = item => item.unit === 'currency' && CASH[item.currency] && known(item.remaining) && item.state !== 'unlimited' ? CASH[item.currency] + decimal(item.remaining, true) : remainingText(item);
  const long = value => value.length > 16 ? ' data-long="more"' : value.length > 9 ? ' data-long' : '';
  const segments = (count, percent) => '<span class="quota-track" aria-hidden="true">' + '<i></i>'.repeat(count) + '</span><span class="quota-fill" aria-hidden="true" style="clip-path:inset(0 ' + (100 - (percent ?? 0)) + '% 0 0)">' + '<i></i>'.repeat(count) + '</span>';
  function bar(entry, count = 30, mini = false, marker = false) {
    const item = entry.item, p = percentOf(item), stale = isStale(item), solid = count === 1, left = marker ? timeLeft(item) : null;
    // The marker (on the solid bars that have one, as in the GLM reference) shows how much time is left (remaining) or has passed (used), on the same scale.
    const tick = left === null ? '' : '<span class="quota-tick" style="left:' + (prefs().measure === 'used' ? 100 - left * 100 : left * 100).toFixed(1) + '%" title="时间' + (prefs().measure === 'used' ? '已过 ' + Math.round(100 - left * 100) : '还剩 ' + Math.round(left * 100)) + '%"></span>';
    return '<div class="quota-segments' + (solid ? ' is-solid' : '') + (mini ? ' is-mini' : '') + (p.unknown ? ' unknown' : stale ? ' is-stale' : p.low && item.state !== 'unlimited' ? ' low' : '') + '" role="progressbar" aria-label="' + esc(entry.label) + ' ' + p.word + '"' + (p.unknown ? ' aria-valuetext="未知"' : ' aria-valuenow="' + p.value + '" aria-valuemin="0" aria-valuemax="100"') + ' data-percent="' + (p.value ?? '') + '">' + segments(count, p.value) + tick + '</div>';
  }
  function meter(entry, thick = false) {
    const item = entry.item, p = percentOf(item), rhythm = pace(item), note = windowNote(item), stale = note === '待刷新', blocked = BLOCKING.has(item.state), word = p.unknown || item.state === 'unlimited';
    const noteHtml = note ? '<span class="quota-reset' + (blocked || stale ? ' is-blocked' : '') + '" title="' + esc(item.resetsAt ? '重置 ' + at(item.resetsAt) : note) + '">' + (item.resetsAt && !blocked && !stale ? icon('history') : '') + '<span>' + esc(note) + '</span></span>' : '';
    // The figure reads as remaining, as in the references; the other reading says so. Pace is in the tooltip.
    const measure = prefs().measure === 'used' ? '<small>' + p.word + ' </small>' : '';
    const inside = (entry.inside || []).map(part => { const v = percentOf(part.item); return part.label + ' ' + v.word + ' ' + (v.unknown ? v.text : v.text + '%'); }).join(' · ');
    const insideHtml = inside ? '<span class="quota-inside">' + esc(inside) + '</span>' : '';
    if (thick) return '<div class="quota-meter is-thick" data-key="' + esc(entry.pool.id + '/' + item.id) + '"' + (rhythm ? ' title="' + esc(rhythm.word + ' · ' + rhythm.title) + '"' : '') + '><div class="quota-meter-head"><b>' + esc(entry.label) + '</b><strong class="quota-figure is-compact' + (stale ? ' is-muted' : '') + '">' + measure + esc(p.text) + (word ? '' : '%') + '</strong></div>' + bar(entry, 1, false, true) + noteHtml + insideHtml + '</div>';
    return '<div class="quota-meter" data-key="' + esc(entry.pool.id + '/' + item.id) + '"' + (rhythm ? ' title="' + esc(rhythm.word + ' · ' + rhythm.title) + '"' : '') + '><div class="quota-meter-head"><div class="quota-meter-name"><span class="quota-meter-title"><b>' + esc(entry.label) + '</b></span>' + noteHtml + insideHtml + '</div><strong class="quota-figure' + (word ? ' is-word' : '') + (stale ? ' is-muted' : '') + '">' + measure + esc(p.text) + (word ? '' : '<small>%</small>') + '</strong></div>' + bar(entry) + '</div>';
  }
  // A connection that reports one window: what is used and left, when it resets, and the resets it has in hand.
  function single(view) {
    const entry = view.entry, item = entry.item, p = percentOf(item), note = windowNote(item), word = p.unknown || item.state === 'unlimited', stale = note === '待刷新', blocked = BLOCKING.has(item.state);
    const remaining = Number.isFinite(item.remainingPercent) ? item.remainingPercent : null, used = Number.isFinite(item.usedPercent) ? item.usedPercent : remaining === null ? null : 100 - remaining, figure = value => value === null ? '未知' : value.toLocaleString('zh-CN', { maximumFractionDigits: 1 }) + '%';
    const fact = (name, value, warn) => '<div><dt>' + icon('history') + '<span>' + name + '</span></dt><dd' + (warn ? ' class="is-blocked"' : '') + '>' + esc(value) + '</dd></div>';
    return '<div class="quota-single" data-key="' + esc(entry.pool.id + '/' + item.id) + '"><div class="quota-meter-head"><b>' + esc(entry.label) + '</b><strong class="quota-figure is-strong' + (word ? ' is-word' : '') + (stale ? ' is-muted' : '') + '">' + (prefs().measure === 'used' ? '<small>' + p.word + ' </small>' : '') + esc(p.text) + (word ? '' : '%') + '</strong></div>' + bar(entry, 1) + (item.state === 'unlimited' ? '' : '<div class="quota-split"><span>已用<b>' + esc(figure(used)) + '</b></span><span>剩余<b>' + esc(figure(remaining)) + '</b></span></div>') + '<dl class="quota-facts">' + (note ? fact(item.resetsAt && !blocked && !stale ? '重置时间' : '状态', note, blocked || stale) : '') + (Number.isSafeInteger(view.resetCredits) ? fact('重置次数', view.resetCredits + 'x') : '') + '</dl></div>';
  }
  function cleanPoolName(raw) {
    return String(raw || '')
      .replace(/Claude and GPT models?/i, 'Claude / GPT')
      .replace(/Gemini Models?/i, 'Gemini')
      .trim();
  }
  // Further windows as restrained two-column Apple telemetry tiles under the hero window,
  // keeping one clear visual focal point (the hero bar) without stacking 3 heavy neon stripes.
  function subrow(entry) {
    const p = percentOf(entry.item);
    const label = String(entry.label || '');
    const sep = label.lastIndexOf(' · ');
    const headRaw = sep > 0 ? label.slice(0, sep) : label;
    const tail = sep > 0 ? label.slice(sep + 3) : '';
    const headClean = cleanPoolName(headRaw);
    const pctText = p.unknown || entry.item.state === 'unlimited' ? p.text : p.text + '%';
    const isLow = !p.unknown && p.low;
    return '<div class="quota-subrow' + (isLow ? ' is-low' : '') + '" data-key="' + esc(entry.pool.id + '/' + entry.item.id) + '" title="' + esc(label + ' · ' + pctText) + '"><div class="quota-subrow-top"><span class="quota-subrow-name">' + esc(headClean) + '</span><b>' + esc(pctText) + '</b></div>' + (tail ? '<span class="quota-subrow-cadence">' + esc(tail) + '</span>' : '') + bar(entry, 16, true) + '</div>';
  }
  function row(entry) {
    const note = moneyNote(entry), detail = [entry.detail, note].filter(Boolean).join(' · ');
    return '<div class="quota-wallet-row" data-key="' + esc(entry.pool.id + '/' + entry.item.id) + '"><span><em title="' + esc(entry.item.label || entry.label) + '">' + esc(entry.label) + '</em>' + (detail ? '<small>' + esc(detail) + '</small>' : '') + '</span><b title="' + esc(exactAmount(entry.item)) + '"' + (BLOCKING.has(entry.item.state) || entry.item.availability === 'unavailable' ? ' class="is-muted"' : '') + '>' + esc(amount(entry.item)) + '</b></div>';
  }
  const expiryOf = model.expiryOf;
  // How the summed credits run out: within 7 days, within 30, later, and without an end date. The
  // widths are proportions for the eye; the figures beside them are exact decimal sums.
  function ladder(sum) {
    const {values,width,all,title,soon}=model.ladderView(sum);if(!all)return'';sum.soon=soon;
    const totalNum = known(sum.item?.total) ? Number(sum.item.total) : 0;
    const spent = totalNum > all ? totalNum - all : 0;
    const bars = values.map((value, i) => width(value) ? '<i class="is-' + i + '" style="flex:' + width(value) + '"></i>' : '').join('');
    return '<span class="quota-ladder" role="img" aria-label="' + esc(title) + '" title="' + esc(title) + '">' + bars + (spent > 0 ? '<i class="is-spent" style="flex:' + spent + '"></i>' : '') + '</span>';
  }
  function figure(entry, extra = '') {
    const item = entry.item, unit = CASH[item.currency] ? '' : unitOf(item), value = item.state === 'unlimited' ? '无限' : known(item.remaining) ? (CASH[item.currency] || '') + decimal(item.remaining, item.unit === 'currency') : '未知';
    const label = (entry.detail || entry.label) + (BLOCKING.has(item.state) ? ' · ' + LIFECYCLE[item.state] : '');
    return '<div class="quota-wallet-total"><small title="' + esc(item.label || entry.label) + '">' + esc(label) + '</small><strong title="' + esc(exactAmount(item)) + '"' + long(value) + '>' + esc(value) + (known(item.remaining) && unit && item.state !== 'unlimited' ? ' <small>' + esc(unit) + '</small>' : '') + '</strong>' + extra + (known(item.total) ? '<span>共 ' + esc(decimal(item.total, item.unit === 'currency')) + (unit ? ' ' + esc(unit) : '') + '</span>' : '') + '</div>';
  }
  // The pocket the slips stand in (UI-QUOTA-GROUPS-20261023.md). Its mouth dips at the centre like a
  // card holder's thumb cut, and no words sit on the curve: the first line names the total and, on
  // the right, what it covers or, when the total cannot be used, its state as a badge. Under the
  // figure a bar shows how it is made up: summed credits by when they run out, or the reported parts
  // in the slips' own colours.
  function pocketFigure(entry, account, sum, parts) {
    const item = entry.item, unit = CASH[item.currency] ? '' : unitOf(item), value = item.state === 'unlimited' ? '无限' : known(item.remaining) ? (CASH[item.currency] || '') + decimal(item.remaining, item.unit === 'currency') : '未知';
    const state = BLOCKING.has(item.state) ? LIFECYCLE[item.state] : item.availability === 'unavailable' ? '不可用' : '';
    const complete = account.row?.adapter === 'workbuddy-desktop' && account.quota?.incomplete === false;
    // 2026-10-27 (owner): no explanatory small print on cards. A partial list still says so; the
    // details sheet lists what expires.
    const meta = state ? '<span class="quota-badge is-warn">' + esc(state) + '</span>' : sum?.item?.id === 'addon-sum' ? '<span class="quota-pocket-meta">' + esc(sum.detail) + '</span>' : sum && !complete ? '<span class="quota-pocket-meta">部分 · ' + sum.reported.length + ' 个积分包</span>' : '';
    let bar = '';
    if (sum) { const steps = ladder(sum); if (steps) bar = steps; }
    else {
      const filled = parts.filter(part => Number(part.item.remaining) > 0), title = '组成：' + parts.map(part => part.label + ' ' + remainingText(part.item)).join('，');
      if (filled.length > 1) bar = '<span class="quota-ladder is-parts" role="img" aria-label="' + esc(title) + '" title="' + esc(title) + '">' + filled.map(part => '<i class="is-part-' + parts.indexOf(part) + '" style="flex:' + Number(part.item.remaining) + '"></i>').join('') + '</span>';
    }
    return '<div class="quota-wallet-total quota-pocket"><div class="quota-pocket-head"><small title="' + esc(item.label || entry.label) + '">' + esc(entry.label) + '</small>' + meta + '</div><strong title="' + esc(exactAmount(item)) + '"' + long(value) + '>' + esc(value) + (known(item.remaining) && unit && item.state !== 'unlimited' ? ' <small>' + esc(unit) + '</small>' : '') + '</strong>' + (known(item.total) ? '<span>共 ' + esc(decimal(item.total, item.unit === 'currency')) + (unit ? ' ' + esc(unit) : '') + '</span>' : '') + (bar ? '<div class="quota-pocket-bar">' + bar + '</div>' : '') + '</div>';
  }
  // A part of the balance shown above the pocket (the DeepSeek reference's tickets).
  // A slip carries only its name and amount, as in the reference; when it runs out is in its tooltip.
  function ticket(entry, index) {
    const soon = expiryOf(entry) - Date.now() <= 7 * DAY, note = moneyNote(entry);
    const title = entry.detail || entry.label;
    return '<div class="quota-ticket' + (index ? ' is-second' : ' is-first' + (soon ? ' is-soon' : '')) + '" data-key="' + esc(entry.pool.id + '/' + entry.item.id) + '" title="' + esc([entry.item.label || title, note].filter(Boolean).join(' · ')) + '"><span><em>' + esc(title) + '</em></span><b title="' + esc(exactAmount(entry.item)) + '">' + esc(cash(entry.item)) + '</b></div>';
  }
  function wallet(account, money, compact) {const v=model.bodyView(account,compact);if(v.kind==='money-rows')return{html:'<div class="quota-wallet is-rows"><div class="quota-wallet-rows">'+v.rows.map(row).join('')+'</div></div>',more:v.more};const{sum,total,tickets}=v;const front=tickets.length?pocketFigure(total,account,sum,tickets):figure(sum&&sum.soon?{...total,label:total.label+' · 7 天内到期 '+sum.soon+' 积分'}:total,sum&&!compact?ladder(sum):'');return{html:'<div class="quota-wallet'+(tickets.length?' is-pocket':'')+'">'+(tickets.length?'<div class="quota-tickets">'+tickets.map(ticket).join('')+'</div>':'')+front+'</div>',more:v.more};}
  // A window as one line and a thin bar (OpenCode Go's monthly window in the owner's reference).
  function thin(entry) {
    const p = percentOf(entry.item), note = windowNote(entry.item);
    return '<div class="quota-thin" data-key="' + esc(entry.pool.id + '/' + entry.item.id) + '"><span><b>' + esc(entry.label) + '</b> ' + esc(p.unknown || entry.item.state === 'unlimited' ? p.text : p.text + '%') + '</span>' + (note ? '<small>' + esc(note) + '</small>' : '') + bar(entry, 30, true) + '</div>';
  }
  // OpenCode Go reports its windows as rings in the owner's reference: two rings and a monthly bar.
  function ring(entry) {
    const item = entry.item, p = percentOf(item), r = 31, c = 2 * Math.PI * r, note = windowNote(item);
    return '<div class="quota-ring' + (isStale(item) ? ' is-stale' : p.low ? ' low' : '') + '" role="progressbar" aria-label="' + esc(entry.label) + ' ' + p.word + '"' + (p.unknown ? ' aria-valuetext="未知"' : ' aria-valuenow="' + p.value + '" aria-valuemin="0" aria-valuemax="100"') + '><span class="quota-ring-dial"><svg viewBox="0 0 72 72" aria-hidden="true"><circle cx="36" cy="36" r="' + r + '"/>' + (p.unknown ? '' : '<circle class="quota-ring-fill" cx="36" cy="36" r="' + r + '" stroke-dasharray="' + (p.value / 100 * c).toFixed(1) + ' ' + c.toFixed(1) + '"/>') + '</svg><b>' + esc(p.unknown ? '未知' : p.text + '%') + '</b></span><span class="quota-ring-name">' + esc(entry.label) + '</span>' + (note ? '<small>' + esc(note) + '</small>' : '') + '</div>';
  }
  // The card body and how many items only the sheet shows. A connection that needs action shows the
  // problem first and keeps only its leading figure, dimmed, so the last reading is still visible.
  function body(account, compact) {const v=model.bodyView(account,compact);if(v.kind==='unknown')return{html:compact?'':empty('还没有读到额度',account,false),more:0};if(v.kind==='empty')return{html:compact?'':empty('已连接，没有额度项',account,true),more:0};if(v.kind==='rings')return{html:'<div class="quota-rings">'+v.rings.map(ring).join('')+'</div>'+(v.third?thin(v.third):''),more:v.more};if(v.kind==='single')return{html:single(v),more:0};if(v.kind==='windows')return{html:'<div class="quota-meters'+(v.thick?' is-thick':'')+'">'+v.meters.map(entry=>meter(entry,v.thick)).join('')+'</div>'+(v.rows.length?'<div class="quota-subrows">'+v.rows.map(subrow).join('')+'</div>':'')+(v.extra?'<div class="quota-extra" data-key="'+esc(v.extra.pool.id+'/'+v.extra.item.id)+'"><span title="'+esc(v.extra.item.label||v.extra.label)+'">'+esc(v.extra.label)+'</span><b title="'+esc(exactAmount(v.extra.item))+'">'+esc(amount(v.extra.item))+'</b></div>':''),more:v.more};return wallet(account,parts(account.quota).money,compact);}
  function empty(title, account, hideable) {
    return '<div class="quota-empty"><span class="quota-ghost" aria-hidden="true">' + '<i></i>'.repeat(24) + '</span><b>' + esc(title) + '</b><div class="quota-empty-actions">' + retry(account, '重新读取') + (hideable ? '<button class="quota-soft-button" data-card-hide="' + esc(account.key) + '">隐藏此卡</button>' : '') + '</div></div>';
  }
  function age(quota) {return model.age(quota);}
  const outdated = model.outdated;
  // The first clause of a service message ("登录已过期，请重新连接。" → "登录已过期"); the full text stays in the title.
  const brief = model.brief;
  const displayName = model.displayName;
  // A shared card names every connection it stands for.
  function sharedNote(item) {return model.sharedNote(item);}
  // A second way to read a connection again, inside the card body; the head's age button stays the
  // card's own refresh control.
  const retry = (account, label) => '<button class="quota-soft-button" data-retry="' + (account.agent === 'codex' ? 'codex' : 'provider') + '" data-id="' + esc(account.id) + '"' + (account.refresh.disabled ? ' disabled' : '') + '>' + label + '</button>';
  // The one action that fixes a connection: sign in again, set up the passive export, retry, or
  // (Codex) its sheet.
  function fix(account, capability) {const v=model.fixView(account,capability);if(v.action==='details')return'<button class="quota-soft-button" data-quota-sheet="codex" data-account="'+esc(account.id)+'">'+v.label+'</button>';if(v.action==='refresh')return retry(account,v.label);return'<button class="quota-soft-button'+(v.action==='credential'?' is-primary':'')+'" data-provider-action="'+v.action+'" data-id="'+esc(account.id)+'">'+v.label+'</button>';}
  function problem(card, capability) {
    const failing = card.members.find(member => member.status.warn) || card, reason = failing.status.title || failing.status.text;
    return '<div class="quota-problem"><div><b title="' + esc(reason) + '">' + esc(brief(reason)) + '</b>' + (card.quota ? '' : '<span>还没有读到额度</span>') + '</div>' + fix(failing, capability) + '</div>';
  }
  function card(capability, item, many, indexInProvider) {
    const key = item.key, name = esc(displayName(key, CARD_NAMES[capability.provider] || capability.name)), hidden = prefs().hidden.includes(key), merged = item.members.length > 1;
    const plan = '<span class="quota-plan-slot">' + (item.plan ? '<span class="quota-plan" title="' + esc(item.plan) + '">' + esc(String(item.plan).toUpperCase()) + '</span>' : '') + '</span>';
    const logoHtml = typeof window.__helmAgentMarkHtml === 'function'
      ? window.__helmAgentMarkHtml(capability.provider, 'quota-card-logo')
      : '<img class="quota-card-logo' + (MARK_TONE[capability.provider] || '') + '" src="' + logo(capability.provider) + '" alt="">';
    const head = '<header class="quota-card-head">' + logoHtml + '<h3>' + name + '</h3>' + plan + '<button class="quota-age' + (outdated(item.quota) ? ' is-old' : '') + '" ' + (item.agent === 'codex' ? 'data-quota-refresh="' + esc(item.lead.id) + '"' : 'data-provider-action="refresh" data-id="' + esc(item.lead.id) + '"') + ' aria-label="刷新 ' + name + ' 额度" title="最近成功 ' + esc(at(item.quota?.fetchedAt)) + '"' + (item.refresh.disabled ? ' disabled' : '') + '>' + icon('refresh') + '<span>' + esc(age(item.quota)) + '</span></button></header>';
    // Only where it tells cards apart: connections sharing one card, or one of several accounts.
    // When several accounts share one provider, ensure each card has a clear unique alias/account tag.
    const customAlias = item.alias && item.alias.toLowerCase() !== String(CARD_NAMES[capability.provider] || capability.name).toLowerCase() ? item.alias : '';
    const fallbackAlias = many ? (customAlias || '账号 ' + (indexInProvider || 1)) : customAlias;
    const subtitle = merged ? item.members.length + ' 个连接 · 同一账号' : fallbackAlias;
    const alias = subtitle ? '<p class="quota-alias" title="' + esc(merged ? sharedNote(item) : subtitle) + '">' + esc(subtitle) + '</p>' : '';
    const mark = '<img class="quota-card-mark" src="' + logo(capability.provider) + '" alt="" aria-hidden="true">';
    // A shared card keeps its full reading while one of its connections still reads; the footer and
    // the attention line name the one that needs action.
    const warn = item.status.warn, compact = Boolean(item.lead.status.warn), content = body(item, compact), status = item.status, statusTitle = [status.title || status.text, sharedNote(item)].filter(Boolean).join(' · ');
    return '<article class="card quota-card' + (warn ? ' needs-action' : '') + '" tabindex="0" data-key="' + esc(key) + '" data-provider-row="' + esc(capability.provider) + '" data-connection="' + esc(item.id) + '" data-connections="' + esc(item.members.map(member => member.id).join(' ')) + '" data-card-key="' + esc(key) + '"' + (hidden ? ' data-hidden-card' : '') + (item.busy ? ' aria-busy="true"' : '') + '>' + head + alias + '<div class="quota-card-body">' + (compact ? problem(item, capability) : '') + (content.html ? '<div class="quota-card-content' + (compact ? ' is-dim' : '') + '">' + content.html + '</div>' : '') + '</div><footer class="quota-card-foot' + (!warn && !compact && !(content.more > 0) && status.text === '已更新' ? ' is-quiet' : '') + '"><span class="quota-status' + (warn ? ' is-warn' : '') + '" title="' + esc(statusTitle) + '">' + esc(compact ? '需要处理' : status.text) + '</span><button class="quota-sheet-open" data-quota-sheet="' + esc(capability.provider) + '" data-account="' + esc(item.id) + '" data-quota-details="' + esc(item.id) + '" aria-label="账号详情">' + (content.more > 0 ? '另 ' + content.more + ' 项 · ' : '') + '详情</button></footer>' + mark + '</article>';
  }

  // ── Rendering ────────────────────────────────────────────────────────────────────────────────
  let renderedKey = null, renderFrame = 0, drag = null, landing = false, abortLanding = null;
  function inputKey() {
    const snapshot = host.get(), display = { ...snapshot.prefs }; delete display.slide; delete display.range;
    return JSON.stringify([host.gridVersion(), display, snapshot.showHidden, Math.floor(Date.now() / 30000)]);
  }
  function render() {
    cancelAnimationFrame(renderFrame); renderFrame = 0;
    // A card being dragged keeps the grid as the pointer arranges it; the page catches up on drop.
    // The same holds while a dropped card settles: the flying card and its placeholder are still in
    // the grid, and rebuilding the list underneath them would strand both.
    if (drag || landing) return;
    if ($('quota').hidden || document.hidden) return;
    const key = inputKey(); if (key === renderedKey) return;
    const grid = model.gridView();
    const decorate = entry => {
      const ord = entry.item.providerOrdinal || grid.providerOrdinals?.get(entry.item.id) || 1;
      return { ...entry, html: card(entry.capability, entry.item, entry.many, ord) };
    };
    const shown = grid.shown.map(decorate);
    const filtered = grid.filtered.map(decorate);
    stopNeighborSprings();
    $('quotaCardsBar').hidden = shown.length + grid.visibleIdle.length < 2;
    window.quotaCardDom.update($('quotaCards'), filtered.length ? filtered.map(item => item.html).join('') : shown.length && prefs().filter !== 'idle' ? '<p class="quota-filter-empty" data-key="empty">' + (prefs().filter === 'action' ? '没有需要处理的卡片。' : '没有状态正常的卡片。') + '</p>' : '', window.quotaProgress.release);
    $('quotaCards').hidden = !shown.length;
    $('quotaHiddenLine').hidden = !grid.hiddenCount;
    $('quotaHiddenLine').innerHTML = grid.hiddenCount ? '已隐藏 ' + grid.hiddenCount + ' 张卡片<button class="text-button" data-hidden-toggle>' + (host.get().showHidden ? '收起' : '显示') + '</button>' : '';
    for (const segments of document.querySelectorAll('#quotaCards .quota-segments')) window.quotaProgress.set(segments, segments.dataset.percent === '' ? null : Number(segments.dataset.percent));
    for (const account of grid.list) window.uiMotion.busy($('quotaCards').querySelector('[data-connection="' + CSS.escape(account.id) + '"] .quota-age'), account.busy);
    renderedKey = key;
  }
  const schedule = () => { if (!renderFrame) renderFrame = requestAnimationFrame(render); };

  // ── Moving cards (Video 1:1 Motion, Synced with Sortable) ────────────────────
  let press = null, suppressClick = false, placeholder = null;
  // Pointer travel that still counts as a click, not a drag (same value as the widget Sortable).
  const DRAG_SLOP = 8;

  function createTracker() {
    let samples = [];
    return {
      reset(val, time = performance.now()) { samples = [{ val, time }]; },
      add(val, time = performance.now()) {
        samples.push({ val, time });
        while (samples.length > 2 && time - samples[0].time > 100) samples.shift();
      },
      velocity() {
        if (samples.length < 2) return 0;
        const first = samples[0], last = samples[samples.length - 1];
        const span = last.time - first.time;
        return span > 0 ? ((last.val - first.val) / span) * 1000 : 0;
      }
    };
  }
  const trackerX = createTracker(), trackerY = createTracker();
  const shownKeys = () => [...$('quotaCards').querySelectorAll('.quota-card:not([data-sort-placeholder])')].map(item => item.dataset.cardKey);

  // One motion decision for the whole drag: only "full" moves. "reduced" (the app setting or the
  // system's preference) and "off" both keep every decorative move out - no glide, no tilt, no
  // landing spring. The card still follows the pointer, because that is the person's own hand.
  const still = () => { const mode = window.uiMotion?.mode; return mode === 'off' || mode === 'reduced'; };

  // Match ui/src/design/motion.ts exact physics (`dragSpring` 320/29 and `dragSettle` 360/32) across every phase.
  const SPRING_DROP = {
    omega0: Math.sqrt(320),
    zeta: 29 / (2 * Math.sqrt(320)),
  };
  SPRING_DROP.omegad = SPRING_DROP.omega0 * Math.sqrt(1 - SPRING_DROP.zeta * SPRING_DROP.zeta);

  const SPRING_SETTLE = {
    stiffness: 360,
    damping: 32,
    mass: 1,
    omega0: Math.sqrt(360),
    zeta: 32 / (2 * Math.sqrt(360)),
  };
  SPRING_SETTLE.omegad = SPRING_SETTLE.omega0 * Math.sqrt(1 - SPRING_SETTLE.zeta * SPRING_SETTLE.zeta);

  function evalSpring(x0, v0, spec, t) {
    const decay = Math.exp(-spec.zeta * spec.omega0 * t);
    const c1 = x0;
    const c2 = (v0 + spec.zeta * spec.omega0 * x0) / spec.omegad;
    const cos = Math.cos(spec.omegad * t);
    const sin = Math.sin(spec.omegad * t);
    const value = decay * (c1 * cos + c2 * sin);
    const vel = decay * ((c2 * spec.omegad - c1 * spec.zeta * spec.omega0) * cos - (c1 * spec.omegad + c2 * spec.zeta * spec.omega0) * sin);
    return [value, vel];
  }

  // Per-card damped-spring FLIP state (`dragSettle`) so mid-flight layout swaps carry velocity continuously.
  const neighborSprings = new Map();
  let neighborFrame = 0;
  let neighborLast = 0;

  function stopNeighborSprings() {
    cancelAnimationFrame(neighborFrame);
    neighborFrame = 0;
    for (const el of neighborSprings.keys()) {
      el.style.transform = '';
      el.style.willChange = '';
      el.style.zIndex = '';
      el.classList.remove('is-reordering');
    }
    neighborSprings.clear();
  }

  function stepNeighbors(now) {
    neighborFrame = 0;
    if (still()) {
      stopNeighborSprings();
      return;
    }
    const dt = Math.min(0.032, Math.max(0.001, (now - neighborLast) / 1000));
    neighborLast = now;
    const { stiffness, damping } = SPRING_SETTLE;
    for (const [el, s] of neighborSprings) {
      if (!el.isConnected) {
        neighborSprings.delete(el);
        continue;
      }
      // Semi-implicit Euler sub-stepped twice per frame for exact stability at 175 N/m across refresh rates.
      const subDt = dt * 0.5;
      for (let i = 0; i < 2; i++) {
        const ax = -stiffness * s.x - damping * s.vx;
        const ay = -stiffness * s.y - damping * s.vy;
        s.vx += ax * subDt;
        s.vy += ay * subDt;
        s.x += s.vx * subDt;
        s.y += s.vy * subDt;
      }
      if (Math.hypot(s.x, s.y) < 0.4 && Math.hypot(s.vx, s.vy) < 1.5) {
        el.style.transform = '';
        el.style.willChange = '';
        el.style.zIndex = '';
        el.classList.remove('is-reordering');
        neighborSprings.delete(el);
      } else {
        el.style.transform = 'translate3d(' + s.x.toFixed(2) + 'px,' + s.y.toFixed(2) + 'px,0)';
      }
    }
    if (neighborSprings.size > 0) {
      neighborFrame = requestAnimationFrame(stepNeighbors);
    }
  }

  function kickNeighborSprings(beforeVisualRects, cards) {
    if (still()) {
      stopNeighborSprings();
      return;
    }
    let added = false;
    for (const el of cards) {
      if (el.dataset.sortPlaceholder) continue;
      const oldR = beforeVisualRects.get(el);
      if (!oldR) continue;
      const newR = el.getBoundingClientRect();
      const dX = oldR.left - newR.left;
      const dY = oldR.top - newR.top;
      if (Math.abs(dX) < 0.5 && Math.abs(dY) < 0.5) continue;
      const prev = neighborSprings.get(el);
      const state = {
        x: dX,
        y: dY,
        vx: prev ? prev.vx : 0,
        vy: prev ? prev.vy : 0,
      };
      neighborSprings.set(el, state);
      el.style.willChange = 'transform';
      // Elevate cross-row traveling cards above stationary cards so they never clip beneath later DOM siblings.
      el.style.zIndex = Math.abs(dY) > 30 ? '3' : '2';
      el.classList.add('is-reordering');
      el.style.transform = 'translate3d(' + state.x.toFixed(2) + 'px,' + state.y.toFixed(2) + 'px,0)';
      added = true;
    }
    if (added && !neighborFrame) {
      neighborLast = performance.now();
      neighborFrame = requestAnimationFrame(stepNeighbors);
    }
  }

  let dragPortal = null;
  function ensureDragPortal() {
    if (dragPortal && dragPortal.isConnected) return dragPortal;
    dragPortal = document.createElement('div');
    dragPortal.className = 'quota-drag-portal';
    dragPortal.setAttribute('aria-hidden', 'true');
    document.body.appendChild(dragPortal);
    return dragPortal;
  }

  function clearDragPortal() {
    if (dragPortal && !dragPortal.childElementCount && dragPortal.parentNode) {
      dragPortal.parentNode.removeChild(dragPortal);
      dragPortal = null;
    }
  }

  function shift(moving, over, after) {
    const grid = $('quotaCards');
    const others = [...grid.querySelectorAll('.quota-card')].filter(value => value !== moving);
    const before = new Map(others.map(value => [value, value.getBoundingClientRect()]));
    for (const el of others) el.style.transform = '';
    grid.insertBefore(moving, after ? over.nextSibling : over);
    kickNeighborSprings(before, others);
  }

  function pickUp(curX, curY) {
    if (!press) return;
    const { card: moving, id, x, y } = press; press = null;
    const grid = $('quotaCards');
    if (!grid) return;

    const pointerX = typeof curX === 'number' ? curX : x;
    const pointerY = typeof curY === 'number' ? curY : y;
    const initDx = pointerX - x;
    const initDy = pointerY - y;

    // 1. 测量记录网格中所有卡片当前的固定文档几何槽位 (Document-space Slot Geometry)
    // Neutralize any :active / :hover CSS transform before measuring so flying card & placeholder keep exact 1:1 grid dimensions.
    const sx = window.scrollX;
    const sy = window.scrollY;
    const cards = [...grid.querySelectorAll('.quota-card:not(.is-flying):not([data-sort-placeholder])')];
    const initialKeys = cards.map(el => el.dataset.cardKey);
    const movingKey = moving.dataset.cardKey;
    const originalIndex = initialKeys.indexOf(movingKey);
    if (originalIndex === -1) return;

    moving.style.transition = 'none';
    moving.style.transform = 'none';
    const slots = cards.map(el => {
      const b = el.getBoundingClientRect();
      return {
        left: b.left,
        top: b.top,
        docLeft: b.left + sx,
        docTop: b.top + sy,
        width: b.width,
        height: b.height,
        cx: b.left + sx + b.width / 2,
        cy: b.top + sy + b.height / 2,
      };
    });
    moving.style.transition = '';

    const rect = slots[originalIndex];

    // 2. 创建 45° 对角微斜纹占位槽（带纯 GPU 柔入动画）
    placeholder = document.createElement('div');
    placeholder.className = 'ff-drag-placeholder quota-card';
    placeholder.dataset.sortPlaceholder = 'true';
    placeholder.dataset.cardKey = movingKey;
    placeholder.style.width = rect.width + 'px';
    placeholder.style.height = rect.height + 'px';
    moving.parentNode.insertBefore(placeholder, moving);

    // 3. 将原卡片移入顶层 body Portal 升格为 fixed 飞卡 (脱离 <main> isolation，100% 不被右侧栏裁切)
    ensureDragPortal().appendChild(moving);
    moving.classList.add('is-flying');
    moving.style.position = 'fixed';
    moving.style.left = rect.left + 'px';
    moving.style.top = rect.top + 'px';
    moving.style.width = rect.width + 'px';
    moving.style.height = rect.height + 'px';
    moving.style.zIndex = '9999';
    moving.style.pointerEvents = 'none';
    moving.style.margin = '0';
    const startScale = still() ? 1 : 0.992;
    moving.style.transform = 'translate3d(' + initDx.toFixed(2) + 'px, ' + initDy.toFixed(2) + 'px, 0) scale(' + startScale.toFixed(4) + ')';

    trackerX.reset(pointerX);
    trackerY.reset(pointerY);

    drag = {
      card: moving,
      movingKey,
      id,
      startX: x,
      startY: y,
      originLeft: rect.left,
      originTop: rect.top,
      width: rect.width,
      height: rect.height,
      slots,
      initialKeys: [...initialKeys],
      currentOrder: [...initialKeys],
      lastSwapAt: 0,
      tilt: 0,
      scale: startScale,
      scaleV: 0,
      dx: initDx,
      dy: initDy,
      lastFrameAt: performance.now(),
      raf: 0,
    };

    document.body.classList.add('quota-dragging');
    // Trigger smooth shadow bloom on the next frame after portal append so box-shadow transitions instead of snapping.
    requestAnimationFrame(() => {
      if (drag && drag.card === moving) moving.classList.add('is-lifted');
    });
    startDragLoop();
  }

  function startDragLoop() {
    if (!drag || drag.raf) return;
    const tick = now => {
      if (!drag) return;
      drag.raf = 0;
      const d = drag;
      const dt = Math.min(0.032, Math.max(0.001, (now - d.lastFrameAt) / 1000));
      d.lastFrameAt = now;

      // Frame-rate-independent pickup scale spring (0.992 -> 1.028) & smooth velocity tilt decay to 0 when hand pauses.
      const targetScale = still() ? 1 : 1.028;
      if (still()) {
        d.scale = 1;
        d.scaleV = 0;
        d.tilt = 0;
      } else {
        const subDt = dt * 0.5;
        for (let i = 0; i < 2; i++) {
          const a = -420 * (d.scale - targetScale) - 32 * d.scaleV;
          d.scaleV += a * subDt;
          d.scale += d.scaleV * subDt;
        }
        const vx = trackerX.velocity();
        const targetTilt = Math.max(-4.5, Math.min(4.5, (vx / 1000) * 11));
        const alpha = 1 - Math.exp(-dt * 14);
        d.tilt += (targetTilt - d.tilt) * alpha;
      }

      d.card.style.transform =
        'translate3d(' + d.dx.toFixed(2) + 'px, ' + d.dy.toFixed(2) + 'px, 0) rotate(' + d.tilt.toFixed(2) + 'deg) scale(' + d.scale.toFixed(4) + ')';
      d.raf = requestAnimationFrame(tick);
    };
    drag.raf = requestAnimationFrame(tick);
  }

  function follow(x, y) {
    if (!drag) return;
    const { movingKey, startX, startY, originLeft, originTop, width, height, slots } = drag;
    const now = performance.now();
    trackerX.add(x, now);
    trackerY.add(y, now);

    const dx = x - startX;
    const dy = y - startY;
    drag.dx = dx;
    drag.dy = dy;

    // Keep pointer translation immediately crisp; RAF loop keeps scale/tilt silky across 60–300Hz.
    drag.card.style.transform =
      'translate3d(' + dx.toFixed(2) + 'px, ' + dy.toFixed(2) + 'px, 0) rotate(' + (still() ? '0' : drag.tilt.toFixed(2)) + 'deg) scale(' + (still() ? '1' : drag.scale.toFixed(4)) + ')';

    // 靠近磁吸平滑让位 + 空间滞回（防止边缘轻微晃动时跨行卡片反复乱冲）
    const grid = $('quotaCards');
    if (!grid || slots.length <= 1) return;

    const flyingCx = originLeft + width / 2 + dx + window.scrollX;
    const flyingCy = originTop + height / 2 + dy + window.scrollY;

    const distances = slots.map(slot => (flyingCx - slot.cx) ** 2 + (flyingCy - slot.cy) ** 2);
    const toIndex = distances.indexOf(Math.min(...distances));

    if (toIndex !== -1) {
      const currentPos = drag.currentOrder.indexOf(movingKey);
      if (toIndex !== currentPos) {
        const curDist = currentPos >= 0 ? distances[currentPos] : Infinity;
        const targetSlot = slots[toIndex];
        const padX = targetSlot.width * 0.14;
        const padY = targetSlot.height * 0.14;
        const insideCore =
          flyingCx >= targetSlot.docLeft + padX &&
          flyingCx <= targetSlot.docLeft + targetSlot.width - padX &&
          flyingCy >= targetSlot.docTop + padY &&
          flyingCy <= targetSlot.docTop + targetSlot.height - padY;
        if (!(insideCore || distances[toIndex] < curDist * 0.68) || now - drag.lastSwapAt < 36) {
          return;
        }
        drag.lastSwapAt = now;

        const nextOrder = drag.currentOrder.filter(k => k !== movingKey);
        nextOrder.splice(toIndex, 0, movingKey);
        drag.currentOrder = nextOrder;

        // 执行 FLIP 平滑让位（严格排除 placeholder，防止底槽和实体卡片打架）
        const neighborCards = [...grid.querySelectorAll('.quota-card:not(.is-flying):not([data-sort-placeholder])')];
        const cardMap = new Map(neighborCards.map(el => [el.dataset.cardKey, el]));
        const before = new Map(neighborCards.map(el => [el, el.getBoundingClientRect()]));

        for (const el of neighborCards) {
          el.style.transform = '';
        }

        // 按新顺序排布 DOM 元素，并使用纯合成 WAAPI 柔和显入斜纹槽（零同步回流）
        for (const k of nextOrder) {
          const el = (k === movingKey) ? placeholder : cardMap.get(k);
          if (el) grid.appendChild(el);
        }
        if (placeholder && !still() && typeof placeholder.animate === 'function') {
          placeholder.animate(
            [{ opacity: 0.45, transform: 'scale(0.984)' }, { opacity: 1, transform: 'scale(1)' }],
            { duration: 150, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
          );
        }

        // 连续携带既有速度按 dragSettle 阻尼弹簧滑入新槽位
        kickNeighborSprings(before, neighborCards);
      }
    }
  }

  function drop(save, immediate = false) {
    if (!drag) return;
    if (drag.raf) cancelAnimationFrame(drag.raf);
    const { card: moving, movingKey, id, originLeft, originTop, dx, dy, tilt, scale: curScale, currentOrder, initialKeys } = drag;
    drag = null;
    landing = true;
    suppressClick = !immediate;
    if (!immediate) setTimeout(() => { suppressClick = false; }, 50);

    const grid = $('quotaCards');
    try { if (grid?.hasPointerCapture(id)) grid.releasePointerCapture(id); } catch { /* ignore */ }
    document.body.classList.remove('quota-dragging');

    if (!placeholder) {
      landing = false;
      abortLanding = null;
      if (grid && moving.parentNode !== grid) grid.appendChild(moving);
      clearDragPortal();
      moving.classList.remove('is-flying', 'is-lifted');
      moving.style.position = '';
      moving.style.left = '';
      moving.style.top = '';
      moving.style.width = '';
      moving.style.height = '';
      moving.style.transform = '';
      moving.style.zIndex = '';
      moving.style.pointerEvents = '';
      moving.style.margin = '';
      return;
    }

    // 取消拖拽（Escape / pointercancel / 离页失焦）时先把邻卡与占位槽还原到初始槽位再测量目标，
    // 确保飞卡平滑回弹至原槽且不留错位顺序。
    if (!save && grid && initialKeys?.length) {
      const neighborCards = [...grid.querySelectorAll('.quota-card:not(.is-flying):not([data-sort-placeholder])')];
      const cardMap = new Map(neighborCards.map(el => [el.dataset.cardKey, el]));
      const before = immediate ? null : new Map(neighborCards.map(el => [el, el.getBoundingClientRect()]));
      if (immediate) {
        stopNeighborSprings();
      } else {
        for (const el of neighborCards) el.style.transform = '';
      }
      for (const k of initialKeys) {
        const el = (k === movingKey) ? placeholder : cardMap.get(k);
        if (el) grid.appendChild(el);
      }
      if (!immediate && before) {
        kickNeighborSprings(before, neighborCards);
      }
    }

    // 4. 落位期间把飞卡交给文档搬运（body Portal 内 position: absolute 对齐文档原点）。
    const sx = window.scrollX;
    const sy = window.scrollY;
    const targetRect = placeholder.getBoundingClientRect();
    const docOriginLeft = originLeft + sx;
    const docOriginTop = originTop + sy;
    const targetDx = targetRect.left + sx - docOriginLeft;
    const targetDy = targetRect.top + sy - docOriginTop;

    moving.style.position = 'absolute';
    moving.style.left = docOriginLeft + 'px';
    moving.style.top = docOriginTop + 'px';

    // 释放瞬时的初速度（限制极值，与 Sortable 的 dragSpring 速度交接一致）
    const clampVel = v => Math.max(-1600, Math.min(1600, v));
    const vx = save ? clampVel(trackerX.velocity()) : 0;
    const vy = save ? clampVel(trackerY.velocity()) : 0;

    // 标记 settling，柔和收拢阴影并同步淡出斜纹底槽
    moving.dataset.settling = 'true';
    placeholder.dataset.settling = 'true';

    // 与 Sortable 完全一致的双弹簧解析求解器：x/y 使用 dragSpring (320/29/1)，rotate/scale 使用 dragSettle (360/32/1)
    const x0 = dx - targetDx;
    const y0 = dy - targetDy;
    const r0 = Number(tilt) || 0;
    const s0 = still() ? 0 : Math.max(0, (Number(curScale) || 1.028) - 1);

    const startTime = performance.now();
    const maxDurationSec = 0.65; // 自然收敛上限，避免长时间锁死
    let settleRaf = 0;
    let finished = false;

    function settleFrame(now) {
      if (finished) return;
      const t = (now - startTime) / 1000;
      if (still() || t >= maxDurationSec) {
        finishDrop();
        return;
      }
      const [offX, velX] = evalSpring(x0, vx, SPRING_DROP, t);
      const [offY, velY] = evalSpring(y0, vy, SPRING_DROP, t);
      const [curR, velR] = evalSpring(r0, 0, SPRING_SETTLE, t);
      const [offS, velS] = evalSpring(s0, 0, SPRING_SETTLE, t);

      if (
        Math.hypot(offX, offY) < 0.35 &&
        Math.hypot(velX, velY) < 2.0 &&
        Math.abs(curR) < 0.05 &&
        Math.abs(velR) < 0.5 &&
        Math.abs(offS) < 0.001 &&
        Math.abs(velS) < 0.01
      ) {
        finishDrop();
        return;
      }

      const curX = targetDx + offX;
      const curY = targetDy + offY;
      const curS = 1 + offS;

      moving.style.transform = 'translate3d(' + curX.toFixed(2) + 'px, ' + curY.toFixed(2) + 'px, 0) rotate(' + curR.toFixed(2) + 'deg) scale(' + curS.toFixed(4) + ')';
      settleRaf = requestAnimationFrame(settleFrame);
    }

    function finishDrop() {
      if (finished) return;
      finished = true;
      if (settleRaf) {
        cancelAnimationFrame(settleRaf);
        settleRaf = 0;
      }
      abortLanding = null;
      // 提取最新顺序：保存用 currentOrder，取消已还原为 initialKeys
      const finalKeys = save ? currentOrder : (initialKeys || shownKeys());

      // 将真实卡片从 Portal 归还到 placeholder 位置，然后清理 placeholder 与 Portal
      if (placeholder && placeholder.parentNode) {
        placeholder.parentNode.insertBefore(moving, placeholder);
        placeholder.parentNode.removeChild(placeholder);
      } else if (grid && moving.parentNode !== grid) {
        grid.appendChild(moving);
      }
      placeholder = null;
      clearDragPortal();

      moving.classList.remove('is-flying', 'is-lifted');
      delete moving.dataset.settling;
      moving.style.position = '';
      moving.style.left = '';
      moving.style.top = '';
      moving.style.width = '';
      moving.style.height = '';
      moving.style.transform = '';
      moving.style.zIndex = '';
      moving.style.pointerEvents = '';
      moving.style.margin = '';

      if (save) {
        host.reorder(finalKeys);
        host.setMessage('卡片顺序已保存。');
      }

      landing = false;
      renderedKey = null;
      render();
    }

    if (immediate || still()) {
      if (immediate) stopNeighborSprings();
      finishDrop();
      return;
    }

    abortLanding = () => {
      stopNeighborSprings();
      finishDrop();
    };
    settleRaf = requestAnimationFrame(settleFrame);
  }

  function cancelActiveDrag() {
    if (press) {
      clearTimeout(press.timer);
      press = null;
    }
    if (drag) {
      drop(false, true);
      return;
    }
    if (abortLanding) {
      abortLanding();
    }
  }

  $('quotaCards').addEventListener('pointerdown', event => {
    // Interruptible landing: finalize any active landing synchronously, then re-hit-test live DOM so the card under the pointer grabs immediately.
    let hitTarget = event.target;
    if (landing && abortLanding && event.button === 0) {
      abortLanding();
      const liveHit = document.elementFromPoint(event.clientX, event.clientY);
      if (liveHit) hitTarget = liveHit;
    }
    const target = hitTarget?.closest?.('.quota-card');
    if (!target || event.button !== 0 || drag || landing || hitTarget?.closest?.('button, input, a, textarea, select, summary, [role="button"], [role="switch"], [role="slider"], [contenteditable]')) return;
    press = { card: target, id: event.pointerId, x: event.clientX, y: event.clientY, timer: setTimeout(() => pickUp(), 260) };
  });
  window.addEventListener('pointermove', event => {
    if (press && event.pointerId === press.id) {
      const dist = Math.hypot(event.clientX - press.x, event.clientY - press.y);
      // DRAG_SLOP: a card is also a click target (its details open on click), so a couple of pixels
      // of hand shake must not turn a tap into a drag.
      if (dist >= DRAG_SLOP) {
        clearTimeout(press.timer);
        pickUp(event.clientX, event.clientY);
      }
    }
    if (drag && event.pointerId === drag.id) {
      event.preventDefault();
      follow(event.clientX, event.clientY);
    }
  });
  for (const type of ['pointerup', 'pointercancel']) window.addEventListener(type, event => {
    if (press && event.pointerId === press.id) {
      clearTimeout(press.timer);
      press = null;
    }
    if (drag && event.pointerId === drag.id) drop(type === 'pointerup');
  });
  window.addEventListener('keydown', event => { if (drag && event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); drop(false); } }, true);
  $('quotaCards').addEventListener('keydown', event => {
    const keys = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }, target = event.target.closest('.quota-card');
    if (!event.altKey || !target || !Object.hasOwn(keys, event.key)) return;
    event.preventDefault(); event.stopPropagation();
    const cards = [...$('quotaCards').querySelectorAll('.quota-card')], index = cards.indexOf(target), next = cards[index + keys[event.key]]; if (!next) return;
    shift(target, next, keys[event.key] > 0);
    const key = target.dataset.cardKey, order = shownKeys(), place = order.indexOf(key) + 1;
    host.reorder(order, key); renderedKey = null; render();
    $('quotaCards').querySelector('[data-card-key="' + CSS.escape(key) + '"] .quota-sheet-open')?.focus();
    host.setMessage('已移到第 ' + place + ' 位。');
  });

  // ── Actions: the card's own controls; sheets and connections open on the React page ───────────
  function act(event) {
    const target = event.target.closest('button');
    // Anywhere else on a card opens its details, unless the press picked the card up or selected text.
    if (!target) { const item = event.target.closest('#quotaCards .quota-card'); if (item && !suppressClick && !event.target.closest('input, a, summary') && !String(window.getSelection?.() || '')) window.quotaUi?.openDetails(item.dataset.providerRow, item.dataset.connection); return; }
    if (target.disabled) return;
    if (target.matches('[data-quota-sheet]')) { window.quotaUi?.openDetails(target.dataset.quotaSheet, target.dataset.account); return; }
    if (target.matches('[data-card-hide]')) { host.toggleHidden(target.dataset.cardHide); return; }
    if (target.matches('[data-hidden-toggle]')) { host.showHidden(); return; }
    if (target.matches('[data-retry]')) { if (target.dataset.retry === 'codex') host.refresh(target.dataset.id); else void host.providerAction('refresh', target.dataset.id); return; }
    if (target.matches('[data-quota-refresh]')) { host.refresh(target.dataset.quotaRefresh); return; }
    if (target.matches('[data-provider-action]')) {
      const kind = target.dataset.providerAction, row = model.accounts().find(account => account.id === target.dataset.id);
      if (kind === 'credential' && row) window.quotaUi?.connect(row.agent, row.id); else void host.providerAction(kind, target.dataset.id);
    }
  }
  $('quotaCards').addEventListener('click', act);
  $('quotaHiddenLine').addEventListener('click', act);
  window.addEventListener('quota-change', schedule);
  window.addEventListener('ui-view-leave', cancelActiveDrag);
  window.addEventListener('ui-view-change', event => { if (event.detail === 'quota') schedule(); else cancelActiveDrag(); });
  window.addEventListener('blur', cancelActiveDrag);
  let timer = null;
  function startQuotaTimer() {
    if (timer || document.hidden) return;
    timer = setInterval(schedule, 30000);
  }
  function stopQuotaTimer() {
    if (!timer) return;
    clearInterval(timer);
    timer = null;
  }
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      cancelActiveDrag();
      stopQuotaTimer();
    } else {
      schedule();
      startQuotaTimer();
    }
  });
  startQuotaTimer();
  window.addEventListener('pagehide', () => { cancelActiveDrag(); cancelAnimationFrame(renderFrame); stopNeighborSprings(); stopQuotaTimer(); });
  schedule();
})();
