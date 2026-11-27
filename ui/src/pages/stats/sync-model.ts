import type { CostState } from "@ui/data/cost-host";
import type { UsageState } from "@ui/data/usage-host";

export interface CostSyncPatch {
  period?: string;
  selectRange?: { from: string; to: string };
  patch: Partial<CostState>;
  nextSyncedModelQuery: string;
}

export function monthRange(month: string, today: string): { start: string; end: string } {
  const [y, m] = month.split("-").map(Number);
  const lastDay = new Date(Date.UTC(y, m, 0)).toISOString().slice(0, 10);
  const start = month + "-01";
  const end = today && today.slice(0, 7) === month && today < lastDay ? today : lastDay;
  return { start, end };
}

function sameTrendRange(a: { start: string; end: string } | null | undefined, b: { start: string; end: string } | null | undefined): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return a.start === b.start && a.end === b.end;
}

function sameCustomRange(a: { from: string; to: string } | null | undefined, b: { from: string; to: string } | null | undefined): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return a.from === b.from && a.to === b.to;
}

function sameAgentSet(a: Set<string> | null | undefined, b: Set<string> | null | undefined): boolean {
  const sizeA = a?.size ?? 0;
  const sizeB = b?.size ?? 0;
  if (sizeA !== sizeB) return false;
  if (!a || !b) return true;
  for (const k of a) if (!b.has(k)) return false;
  return true;
}

function singleAgentOf(set: Set<string> | null | undefined): string {
  if (!set || set.size !== 1) return "all";
  return [...set][0];
}

export function diffUsageToCost(
  prevUsage: UsageState,
  nextUsage: UsageState,
  costState: CostState,
  syncedModelQuery: string
): CostSyncPatch | null {
  const patch: Partial<CostState> = {};
  let period: string | undefined;
  let selectRange: { from: string; to: string } | undefined;
  let nextModelQuery = syncedModelQuery;
  let changed = false;

  if (nextUsage.period !== prevUsage.period && ["all", "30", "7", "today"].includes(nextUsage.period)) {
    if (costState.period !== nextUsage.period || costState.custom !== null || costState.month !== null) {
      period = nextUsage.period;
      changed = true;
    }
  }

  if (!sameTrendRange(prevUsage.trendRange, nextUsage.trendRange)) {
    if (nextUsage.trendRange) {
      if (costState.custom?.from !== nextUsage.trendRange.start || costState.custom?.to !== nextUsage.trendRange.end || costState.month !== null) {
        selectRange = { from: nextUsage.trendRange.start, to: nextUsage.trendRange.end };
        changed = true;
      }
    } else if (costState.custom !== null || costState.month !== null) {
      period = nextUsage.period;
      changed = true;
    }
  }

  if (nextUsage.agent !== prevUsage.agent) {
    const desired = nextUsage.agent === "all" ? null : new Set([nextUsage.agent]);
    if (!sameAgentSet(costState.agents, desired)) {
      patch.agents = desired;
      patch.open = null;
      changed = true;
    }
  }

  if (nextUsage.model !== prevUsage.model) {
    if (nextUsage.model !== "all") {
      nextModelQuery = nextUsage.model;
      if (costState.query !== nextUsage.model) {
        patch.query = nextUsage.model;
        changed = true;
      }
    } else {
      if (syncedModelQuery && costState.query === syncedModelQuery) {
        patch.query = "";
        changed = true;
      }
      nextModelQuery = "";
    }
  }

  if (nextUsage.grain !== prevUsage.grain && costState.grain !== nextUsage.grain) {
    patch.grain = nextUsage.grain;
    changed = true;
  }

  if (nextUsage.display !== prevUsage.display) {
    if (nextUsage.display === "total" && costState.trend !== "cumulative") {
      patch.trend = "cumulative";
      changed = true;
    } else if (nextUsage.display === "daily" && costState.trend !== "daily") {
      patch.trend = "daily";
      changed = true;
    }
  }

  return changed ? { period, selectRange, patch, nextSyncedModelQuery: nextModelQuery } : null;
}

export function diffCostToUsage(
  prevCost: CostState,
  nextCost: CostState,
  usageState: UsageState,
  today: string
): Partial<UsageState> | null {
  const patch: Partial<UsageState> = {};
  let changed = false;

  if (!sameAgentSet(prevCost.agents, nextCost.agents)) {
    const target = singleAgentOf(nextCost.agents);
    if (usageState.agent !== target) {
      patch.agent = target;
      changed = true;
    }
  }

  const customChanged = !sameCustomRange(prevCost.custom, nextCost.custom);
  const monthChanged = prevCost.month !== nextCost.month;
  const periodChanged = prevCost.period !== nextCost.period;

  if (customChanged && nextCost.custom) {
    const desired = { start: nextCost.custom.from, end: nextCost.custom.to };
    if (!sameTrendRange(usageState.trendRange, desired)) {
      patch.trendRange = desired;
      changed = true;
    }
  } else if (monthChanged && nextCost.month) {
    const desired = monthRange(nextCost.month, today);
    if (!sameTrendRange(usageState.trendRange, desired)) {
      patch.trendRange = desired;
      changed = true;
    }
  } else if (periodChanged && ["all", "30", "7", "today"].includes(nextCost.period)) {
    if (usageState.period !== nextCost.period) {
      patch.period = nextCost.period;
      changed = true;
    }
    if (!nextCost.custom && !nextCost.month && usageState.trendRange !== null) {
      patch.trendRange = null;
      changed = true;
    }
  } else if ((customChanged || monthChanged) && !nextCost.custom && !nextCost.month && usageState.trendRange !== null) {
    patch.trendRange = null;
    changed = true;
  }

  if (prevCost.grain !== nextCost.grain && usageState.grain !== nextCost.grain) {
    patch.grain = nextCost.grain;
    changed = true;
  }

  if (prevCost.trend !== nextCost.trend) {
    if (nextCost.trend === "cumulative" && usageState.display !== "total") {
      patch.display = "total";
      changed = true;
    } else if (nextCost.trend === "daily" && usageState.display !== "daily") {
      patch.display = "daily";
      changed = true;
    }
  }

  return changed ? patch : null;
}
