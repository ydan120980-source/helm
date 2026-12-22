'use strict';
const catalog = require('./prices.json');
const FIELDS = ['inputUncached', 'output', 'cacheRead', 'cacheWrite'];
function identifier(value) { if (!isIdentifier(value)) throw new Error('PRICE_IDENTIFIER_INVALID'); return value; }
/** Non-throwing form: used to describe stored identifiers without rejecting them. */
function isIdentifier(value) { return typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.:/-]{0,179}$/.test(value); }
function validate(entry) {
  const provider = identifier(entry?.provider), model = identifier(entry?.model), rates = {};
  if (!/^[a-zA-Z0-9._-]{1,99}$/.test(provider)) throw new Error('PRICE_IDENTIFIER_INVALID');
  for (const field of FIELDS) {
    const value = entry[field];
    if (value === null || value === '') { rates[field] = null; continue; }
    if (typeof value !== 'number' || !Number.isFinite(value) || value < 0 || value > 100000) throw new Error('PRICE_RATE_INVALID');
    rates[field] = value / 1e6;
  }
  if (rates.inputUncached === null || rates.output === null) throw new Error('PRICE_RATE_INVALID');
  return { provider, model, rates };
}
// Why a record's usage cannot be priced: the record's own quality, a conflict between
// sources, or the first field the price needs that the source did not report.
function incomplete(cause) { return { reason: 'usage-incomplete', cause, lower: null, upper: null }; }
function qualityCause(record) {
  if (record.usageConflict) return 'conflict';
  if (record.quality !== 'partial') return record.quality || 'partial';
  const missing = ['inputUncached', 'output', 'reasoning'].find(field => record[field] === null || record[field] === undefined);
  return missing ? 'missing-' + missing : 'partial';
}
function cacheWrite1hRate(record, rates, isManual = false) {
  if (isManual) return rates.cacheWrite;
  if (Number.isFinite(rates.cacheWrite1h)) return rates.cacheWrite1h;
  if (rates.cacheWrite === 0) return 0;
  const vendor = rates.billingProvider || record.provider;
  if ((vendor === 'anthropic' || /^claude-/i.test(record.model || '')) && Number.isFinite(rates.inputUncached)) {
    return rates.inputUncached * 2;
  }
  return rates.cacheWrite;
}
const modelRules = require('./model-rules.json');
const TIER_RULES = modelRules.serviceTierMultipliers;
const FAST_MULTIPLIERS = new Map(Object.entries(TIER_RULES.fast.exact));
const FAST_PREFIXES = TIER_RULES.fast.prefixes;
const FLEX_MODELS = new Set(TIER_RULES.flex.models);
const FLEX_MULTIPLIER = TIER_RULES.flex.multiplier;
const ULTRAFAST_MODELS = new Set(TIER_RULES.ultrafast.models);
const ULTRAFAST_MULTIPLIER = TIER_RULES.ultrafast.multiplier;
function serviceTierBaseModel(model) {
  if (typeof model !== 'string' || !model) return '';
  let name = model.trim().toLowerCase();
  const cut = name.indexOf('/');
  if (cut >= 0) name = name.slice(cut + 1);
  return name.replace(/-\d{4}-\d{2}-\d{2}$/, '');
}
function serviceTierMultiplier(record, rates, isManual = false) {
  if (isManual || !record?.serviceTier || record.serviceTier === 'standard') return 1;
  const tier = record.serviceTier, base = serviceTierBaseModel(record.model);
  if (tier === 'fast') {
    if (Number.isFinite(rates?.fastMultiplier)) return rates.fastMultiplier;
    if (FAST_MULTIPLIERS.has(base)) return FAST_MULTIPLIERS.get(base);
    for (const rule of FAST_PREFIXES) if (base.startsWith(rule.prefix)) return rule.multiplier;
    return 1;
  }
  if (tier === 'flex') {
    if (Number.isFinite(rates?.flexMultiplier)) return rates.flexMultiplier;
    return FLEX_MODELS.has(base) ? FLEX_MULTIPLIER : 1;
  }
  if (tier === 'ultrafast') {
    if (Number.isFinite(rates?.ultrafastMultiplier)) return rates.ultrafastMultiplier;
    return ULTRAFAST_MODELS.has(base) ? ULTRAFAST_MULTIPLIER : 1;
  }
  return 1;
}
function effectiveRates(record, rates, isManual = false) {
  if (isManual) return rates;
  const reqInput = record.requestInputTokens;
  if (rates.contextTiers?.length) {
    if (Number.isFinite(reqInput)) {
      const tier = [...rates.contextTiers].reverse().find(t => reqInput > t.threshold);
      if (tier) return { ...rates, ...tier.rates, contextTiers: null, longContext: null };
    }
    return rates;
  }
  if (rates.longContext && Number.isFinite(reqInput) && reqInput > (rates.longContextThreshold || 272000)) {
    return { ...rates, ...rates.longContext, longContext: null };
  }
  return rates;
}
function evaluateBase(record, overrides = {}, resolved = null) {
  const key = record.provider + '/' + record.model, manual = overrides[key], rates = resolved || manual || catalog.models[key];
  if (!rates) return { reason: 'model-unpriced', lower: null, upper: null };
  const isManual = Boolean(manual) || rates.provenance === 'manual';
  if (!manual && ['reference-unverified','official-thirdparty-unverified'].includes(rates.provenance)) return { reason: 'price-unverified', lower: null, upper: null };
  if (record.quality !== 'measured' || record.usageConflict) return incomplete(qualityCause(record));
  const tiers = !isManual && rates.contextTiers;
  if(tiers?.length && Number.isFinite(record.requestInputTokens)){
    const tier=[...tiers].reverse().find(t=>record.requestInputTokens>t.threshold);
    if(tier){const value=evaluateBase(record,overrides,{...rates,...tier.rates,contextTiers:null,longContext:null});return {...value,reason:value.reason==='exact'?'long-context':value.reason};}
  }
  let lower = 0, upper = 0, bounded = false, reasoningBounded = false;
  const freeModel = rates.inputUncached === 0 && rates.output === 0 && (rates.cacheRead == null || rates.cacheRead === 0) && (rates.cacheWrite == null || rates.cacheWrite === 0);
  for (const field of FIELDS) {
    let count = record[field], rate = rates[field];
    if (freeModel && (field === 'cacheRead' || field === 'cacheWrite') && !Number.isFinite(rate)) rate = 0;
    if (count == null) {
      const vendor = [rates.billingProvider, record.provider], model = typeof record.model === 'string' ? record.model : '';
      const writeFree = vendor.includes('openai') || vendor.includes('deepseek') || model.includes('deepseek') || vendor.includes('google') || model.includes('gemini');
      // Codex and Antigravity report every input token in the uncached, cache-read
      // or output buckets, so an unreported write lies inside the uncached input.
      const writeInInput = (record.agent === 'codex' && writeFree) || (record.agent === 'antigravity' && (writeFree || vendor.includes('anthropic')));
      // A write the billing vendor prices at exactly zero costs nothing whatever
      // its unreported count, including routes such as workbuddy-xdpool -> deepseek.
      if (field === 'cacheWrite' && rates.cacheWrite === 0) { count = 0; }
      else if (field === 'cacheWrite' && writeInInput) {
        // OpenAI, DeepSeek and Google do not charge writes separately; Anthropic
        // does, so a missing Anthropic write rate stays unknown.
        if (rate == null && !isManual && writeFree) { count = 0; rate = 0; }
        else if (Number.isFinite(rate) && rate > 0 && Number.isFinite(rates.inputUncached)) {
          if (rate > rates.inputUncached) { bounded = true; continue; }
          count = 0;
        } else return incomplete('missing-cacheWrite');
      }
      else return incomplete('missing-' + field);
    }
    if (count > 0 && !Number.isFinite(rate)) return { reason: 'rate-missing', lower: null, upper: null };
    if(field==='output' && Number.isFinite(rates.reasoning) && rates.reasoning!==rate){
      if(record.reasoning==null){lower+=count*Math.min(rate,rates.reasoning);upper+=count*Math.max(rate,rates.reasoning);reasoningBounded=true;}
      else{if(record.reasoning>count)return incomplete('invalid-reasoning');lower+=(count-record.reasoning)*rate+record.reasoning*rates.reasoning;upper=lower;}
      continue;
    }
    if (field === 'cacheWrite' && count > 0 && Number.isSafeInteger(record.cacheWrite1h) && record.cacheWrite1h > 0) {
      const write1h = Math.min(count, record.cacheWrite1h), write5m = count - write1h;
      const rate1h = cacheWrite1hRate(record, rates, isManual);
      if (!Number.isFinite(rate1h)) return { reason: 'rate-missing', lower: null, upper: null };
      const cost = write5m * (rate || 0) + write1h * rate1h;
      lower += cost; upper += cost;
      continue;
    }
    lower += count * (rate || 0); upper += count * (rate || 0);
  }
  if (bounded) {
    const difference = record.inputUncached * (rates.cacheWrite - rates.inputUncached);
    if (difference > 0) upper += difference;
  }
  if(tiers?.length && !Number.isFinite(record.requestInputTokens)){
    const estimates=tiers.map(t=>evaluateBase(record,overrides,{...rates,...t.rates,contextTiers:null,longContext:null}));
    if(estimates.some(v=>v.lower===null))return {reason:'rate-missing',lower:null,upper:null};
    return {lower:Math.min(lower,...estimates.map(v=>v.lower)),upper:Math.max(upper,...estimates.map(v=>v.upper)),reason:'context-unreported'};
  }
  const long = !isManual && !tiers?.length && rates.longContext;
  // Cumulative deltas can combine several requests; only a projected last
  // request lets us apply the per-request long-context threshold.
  if (long && record.requestInputTokens > (rates.longContextThreshold || 272000)) {
    const old = evaluateBase(record, overrides, { ...rates, ...long, longContext:null });
    return { ...old, reason: old.reason === 'exact' ? 'long-context' : old.reason };
  }
  if (long && !Number.isFinite(record.requestInputTokens)) {
    const high = evaluateBase(record, overrides, { ...rates, ...long, longContext:null });
    if (high.lower === null) return high;
    return { lower:Math.min(lower,high.lower), upper:Math.max(upper,high.upper), reason: 'context-unreported' };
  }
  if (!isManual && rates.offPeakMultiplier) return { lower: lower * rates.offPeakMultiplier, upper, reason: 'time-tariff-unreported' };
  return { lower, upper, reason: reasoningBounded ? 'reasoning-unreported' : bounded ? 'cache-write-unreported' : 'exact' };
}
function evaluate(record, overrides = {}, resolved = null) {
  const result = evaluateBase(record, overrides, resolved);
  if (result.lower === null) return result;
  const key = record.provider + '/' + record.model, manual = overrides[key], rates = resolved || manual || catalog.models[key];
  const isManual = Boolean(manual) || rates?.provenance === 'manual';
  const mult = serviceTierMultiplier(record, rates, isManual);
  if (mult === 1) return result;
  return { ...result, lower: result.lower * mult, upper: result.upper * mult };
}
// What the fields a record did report would cost at these rates: a floor, not the price. Only used when the person
// has turned on lower-bound estimates; a field the source never wrote adds nothing and stays unknown in the ledger.
function lowerBound(record, rates) {
  let total = 0, any = false;
  for (const field of FIELDS) {
    const count = record[field], rate = rates[field];
    if (field === 'cacheWrite' && Number.isFinite(count) && count > 0 && Number.isSafeInteger(record.cacheWrite1h) && record.cacheWrite1h > 0 && Number.isFinite(rate)) {
      const write1h = Math.min(count, record.cacheWrite1h), write5m = count - write1h;
      const rate1h = cacheWrite1hRate(record, rates, rates.provenance === 'manual');
      total += write5m * rate + write1h * (Number.isFinite(rate1h) ? rate1h : rate);
      any = true;
      continue;
    }
    if (Number.isFinite(count) && count > 0 && Number.isFinite(rate)) { total += count * rate; any = true; }
  }
  if (!any) {
    const allBucketsAbsent = record.quality === 'partial'
      && !Number.isFinite(record.inputUncached) && !Number.isFinite(record.output)
      && !Number.isFinite(record.cacheRead) && !Number.isFinite(record.cacheWrite)
      && !Number.isFinite(record.reasoning);
    const tok = record.totalTokens;
    const rIn = rates.inputUncached, rOut = rates.output, rCr = rates.cacheRead;
    if (allBucketsAbsent && Number.isFinite(tok) && tok > 0 && Number.isFinite(rIn) && Number.isFinite(rOut) && Number.isFinite(rCr)) {
      let minRate = Math.min(rIn, rOut, rCr);
      if (Number.isFinite(rates.cacheWrite) && rates.cacheWrite > 0) minRate = Math.min(minRate, rates.cacheWrite);
      total = tok * minRate;
      any = true;
    }
  }
  if (!any) return null;
  return total * serviceTierMultiplier(record, rates, rates?.provenance === 'manual');
}
function price(record, overrides) { const value = evaluate(record, overrides); return value.lower === value.upper ? value.lower : null; }
module.exports = { FIELDS, validate, evaluate, effectiveRates, cacheWrite1hRate, serviceTierMultiplier, lowerBound, price, identifier, isIdentifier, catalog };
