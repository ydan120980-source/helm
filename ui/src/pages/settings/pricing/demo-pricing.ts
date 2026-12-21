import type { Billing, PriceCoverage, PriceEntry, PricePlan, PriceProbe, PriceRow, PriceTry, Pricing } from "@ui/data";
import { isInteractiveDemoMode } from "../../sources/demo-agent-bridge";

export interface DemoPricingBridge {
  pricing(): Promise<Pricing>;
  pricingCoverage(): Promise<PriceCoverage>;
  saveBilling(next: Billing): Promise<void>;
  autoPrices(value: boolean): Promise<void>;
  syncPrices(): Promise<void>;
  savePrice(entry: PriceEntry): Promise<void>;
  resetPrice(entry: PriceEntry): Promise<void>;
  probePrice(entry: PriceEntry): Promise<PriceProbe>;
  tryPrice(req: { key: string; targets: string[] }): Promise<PriceTry>;
  pricePlan(req: { auto?: boolean; fallback?: string | null; partial?: boolean }): Promise<PricePlan>;
  onUpdate?(fn: () => void): () => void;
}

let cachedDemoPricing: DemoPricingBridge | null = null;

export function getDemoPricingBridge(): DemoPricingBridge | null {
  if (!isInteractiveDemoMode()) return null;
  if (cachedDemoPricing) return cachedDemoPricing;

  let billing: Billing = { autoSync: true, defaults: {}, mappings: {} };
  const manualOverrides = new Map<string, PriceEntry>();
  let syncedAt = new Date().toISOString();

  const baseRates: Record<string, { inputUncached: number; output: number; cacheRead: number; cacheWrite: number }> = {
    "示例模型 · Codex": { inputUncached: 2.0, output: 12.0, cacheRead: 0.2, cacheWrite: 2.5 },
    "示例模型 · Claude Code": { inputUncached: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75 },
    "示例模型 · Antigravity": { inputUncached: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: 1.56 },
    "示例模型 · DeepSeek Harness": { inputUncached: 0.28, output: 0.42, cacheRead: 0.028, cacheWrite: 0.28 },
    "示例模型 · Cursor": { inputUncached: 2.5, output: 10.0, cacheRead: 0.25, cacheWrite: 2.5 },
    "示例模型 · Gemini CLI": { inputUncached: 1.25, output: 10.0, cacheRead: 0.31, cacheWrite: 1.56 },
    "示例模型 · OpenCode": { inputUncached: 2.0, output: 8.0, cacheRead: 0.2, cacheWrite: 2.0 },
    "示例模型 · MiMo Code": { inputUncached: 0.09, output: 0.28, cacheRead: 0.009, cacheWrite: 0.09 },
    "示例模型 · ZCode": { inputUncached: 0.6, output: 2.2, cacheRead: 0.06, cacheWrite: 0.6 },
    "示例模型 · GitHub Copilot": { inputUncached: 2.0, output: 8.0, cacheRead: 0.2, cacheWrite: 2.0 },
    "示例模型 · Cline": { inputUncached: 3.0, output: 15.0, cacheRead: 0.3, cacheWrite: 3.75 },
    "示例模型 · Continue": { inputUncached: 2.0, output: 8.0, cacheRead: 0.2, cacheWrite: 2.0 },
    "示例模型 · Kilo Code": { inputUncached: 2.0, output: 8.0, cacheRead: 0.2, cacheWrite: 2.0 },
    "示例模型 · Qwen Code": { inputUncached: 0.4, output: 1.2, cacheRead: 0.04, cacheWrite: 0.4 },
    "示例模型 · Kimi Code": { inputUncached: 0.6, output: 2.5, cacheRead: 0.06, cacheWrite: 0.6 },
    "示例模型 · Pi": { inputUncached: 1.5, output: 6.0, cacheRead: 0.15, cacheWrite: 1.5 },
    "示例模型 · Qoder": { inputUncached: 1.2, output: 4.8, cacheRead: 0.12, cacheWrite: 1.2 },
  };

  function modelRows(): { observed: Pricing["observed"]; models: PriceRow[] } {
    const usageModels = (window as unknown as { usageModels?: Record<string, { tokens: number; agents?: string[] }> }).usageModels ?? {};
    const keys = Object.keys(usageModels);
    const list = keys.length ? keys : [...Object.keys(baseRates), "示例模型 · WorkBuddy"];
    const observed: Pricing["observed"] = [];
    const models: PriceRow[] = [];

    for (const modelKey of list) {
      const modelName = modelKey.includes("/") ? modelKey.split("/").slice(1).join("/") : modelKey;
      const provider = modelKey.includes("/") ? modelKey.split("/")[0] : "synthetic";
      const override = manualOverrides.get(modelKey) ?? manualOverrides.get(modelName);
      const mappedTarget = billing.mappings[modelKey] ?? billing.mappings[modelName] ?? null;
      const base = baseRates[modelName] ?? baseRates[modelKey] ?? (mappedTarget ? baseRates[mappedTarget] : undefined);
      const priced = Boolean(override || base || billing.fallback);
      observed.push({ provider, model: modelName, target: mappedTarget, priced });
      models.push({
        provider,
        model: modelName,
        rates: override
          ? { inputUncached: override.inputUncached, output: override.output, cacheRead: override.cacheRead, cacheWrite: override.cacheWrite }
          : base ?? {},
        origin: override ? "manual" : mappedTarget ? "mapped" : base ? "models-dev" : "unpriced",
        source: override ? "手动设置" : base ? "示例价目库" : null,
        target: mappedTarget,
        observed: true,
        numbered: priced,
      });
    }
    return { observed, models };
  }

  function makeCoverage(): PriceCoverage {
    const { models } = modelRows();
    const unpriced = models.filter(m => m.origin === "unpriced").length;
    const total = Math.max(models.length, 1);
    const totalTokens = 14_800_000;
    const unpricedTokens = unpriced ? Math.round(totalTokens * (unpriced / total) * 0.25) : 0;
    return {
      records: 420,
      tokens: totalTokens,
      counted: totalTokens - unpricedTokens,
      lower: 184.2,
      upper: 192.6,
      fallbackTokens: billing.fallback ? unpricedTokens : 0,
      fallbackUsd: billing.fallback ? 4.8 : 0,
      floorTokens: billing.partialLowerBound ? 620_000 : 0,
      floorUsd: billing.partialLowerBound ? 1.4 : 0,
      left: unpricedTokens ? [{ reason: "model-unpriced", cause: null, tokens: unpricedTokens, records: 18 }] : [],
    };
  }

  cachedDemoPricing = {
    async pricing(): Promise<Pricing> {
      const { observed, models } = modelRows();
      const pricedCount = models.filter(m => m.origin !== "unpriced").length;
      return {
        version: "demo-2026.12",
        obtainedAt: syncedAt,
        sha256: "demo",
        overrideSha256: "demo",
        source: "示例价目库",
        basis: "美元 / 百万 Token（示例数据）",
        currencies: ["USD"],
        tiers: {},
        billing: { ...billing, defaults: { ...billing.defaults }, mappings: { ...billing.mappings } },
        suggestions: {
          "synthetic/示例模型 · WorkBuddy": {
            total: 1,
            ambiguous: false,
            candidates: [
              {
                target: "示例模型 · Codex",
                reason: "同档位通用编程模型参考价",
                provider: "synthetic",
                model: "示例模型 · Codex",
                origin: "models-dev",
                source: "示例价目库",
                rates: baseRates["示例模型 · Codex"],
              },
            ],
          },
        },
        observed,
        counts: {
          models: models.length,
          priced: pricedCount,
          unpriced: models.length - pricedCount,
          manual: manualOverrides.size,
        },
        models,
        sync: { enabled: billing.autoSync, syncing: false, lastSuccess: syncedAt },
      };
    },
    async pricingCoverage(): Promise<PriceCoverage> {
      return makeCoverage();
    },
    async saveBilling(next: Billing): Promise<void> {
      billing = { ...next, defaults: { ...(next.defaults || {}) }, mappings: { ...(next.mappings || {}) } };
    },
    async autoPrices(value: boolean): Promise<void> {
      billing = { ...billing, autoSync: value };
    },
    async syncPrices(): Promise<void> {
      syncedAt = new Date().toISOString();
    },
    async savePrice(entry: PriceEntry): Promise<void> {
      manualOverrides.set(entry.provider + "/" + entry.model, entry);
      manualOverrides.set(entry.model, entry);
    },
    async resetPrice(entry: PriceEntry): Promise<void> {
      manualOverrides.delete(entry.provider + "/" + entry.model);
      manualOverrides.delete(entry.model);
    },
    async probePrice(entry: PriceEntry): Promise<PriceProbe> {
      return {
        ...entry,
        key: entry.provider + "/" + entry.model,
        rates: { inputUncached: entry.inputUncached, output: entry.output, cacheRead: entry.cacheRead, cacheWrite: entry.cacheWrite },
        origin: "manual",
        previous: null,
        affectedRecords: 24,
        affectedTokens: 860_000,
        coverage: makeCoverage(),
        sample: { reason: "matched", lower: 2.4, upper: 2.6 },
      };
    },
    async tryPrice(req: { key: string; targets: string[] }): Promise<PriceTry> {
      const cov = makeCoverage();
      return {
        key: req.key,
        manual: false,
        current: cov,
        results: req.targets.map(target => ({ target, coverage: { ...cov, counted: cov.tokens, lower: (cov.lower ?? 0) + 3.2 } })),
      };
    },
    async pricePlan(req: { auto?: boolean; fallback?: string | null; partial?: boolean }): Promise<PricePlan> {
      const before = makeCoverage();
      const after: PriceCoverage = { ...before, counted: before.tokens, lower: (before.lower ?? 0) + 3.2, left: [] };
      const matched = req.auto === false
        ? []
        : [{ key: "synthetic/示例模型 · WorkBuddy", target: "示例模型 · Codex", tokens: 860_000, lower: 3.2, agents: ["workbuddy"] }];
      return {
        before,
        after,
        matched,
        undecided: [],
        fallback: req.fallback ? { target: req.fallback, models: [], tokens: 0, lower: 0 } : null,
        floor: { models: [], tokens: 0, lower: 0 },
        mappings: matched.length ? { "synthetic/示例模型 · WorkBuddy": "示例模型 · Codex" } : {},
      };
    },
  };

  return cachedDemoPricing;
}
