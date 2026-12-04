import { useEffect, useRef } from "react";
import type { CostHost } from "@ui/data/cost-host";
import type { UsageHost } from "@ui/data/usage-host";
import { appShell } from "../../app-store";
import { diffCostToUsage, diffUsageToCost } from "./sync-model";

export function useStatsSync(usageHost: UsageHost, costHost: CostHost) {
  const syncing = useRef(false);
  const syncedModelQuery = useRef("");
  const prevUsage = useRef(usageHost.get().state);
  const prevCost = useRef(costHost.get().state);

  useEffect(() => {
    const initialUsage = usageHost.get().state;
    const initialCost = costHost.get().state;
    if (
      initialUsage.selectedDay
      && (initialCost.custom?.from !== initialUsage.selectedDay || initialCost.custom?.to !== initialUsage.selectedDay)
    ) {
      syncing.current = true;
      try {
        costHost.selectRange(initialUsage.selectedDay, initialUsage.selectedDay);
      } finally {
        syncing.current = false;
      }
    }
    prevUsage.current = usageHost.get().state;
    prevCost.current = costHost.get().state;

    const onUsageChange = () => {
      const nextUsage = usageHost.get().state;
      if (syncing.current) {
        prevUsage.current = nextUsage;
        return;
      }
      const prev = prevUsage.current;
      prevUsage.current = nextUsage;
      const plan = diffUsageToCost(prev, nextUsage, costHost.get().state, syncedModelQuery.current);
      if (!plan) return;
      syncedModelQuery.current = plan.nextSyncedModelQuery;
      syncing.current = true;
      try {
        if (plan.period !== undefined) costHost.period(plan.period);
        if (plan.selectRange) costHost.selectRange(plan.selectRange.from, plan.selectRange.to);
        if (Object.keys(plan.patch).length > 0) costHost.set(plan.patch);
        prevCost.current = costHost.get().state;
      } finally {
        syncing.current = false;
      }
    };

    const onCostChange = () => {
      const snap = costHost.get();
      const nextCost = snap.state;
      if (syncing.current) {
        prevCost.current = nextCost;
        return;
      }
      const prev = prevCost.current;
      prevCost.current = nextCost;
      const patch = diffCostToUsage(prev, nextCost, usageHost.get().state, costHost.today());
      if (!patch) return;
      syncing.current = true;
      try {
        usageHost.set(patch);
        prevUsage.current = usageHost.get().state;
      } finally {
        syncing.current = false;
      }
    };

    window.addEventListener("usage-host-change", onUsageChange);
    window.addEventListener("cost-change", onCostChange);
    return () => {
      window.removeEventListener("usage-host-change", onUsageChange);
      window.removeEventListener("cost-change", onCostChange);
    };
  }, [usageHost, costHost]);
}

export function openDayInCost(day: string) {
  window.usageHost?.set({ selectedDay: day, trendRange: { start: day, end: day } });
  window.costHost?.selectRange(day, day);
  appShell.setStatsTab("cost");
  if (appShell.get().view !== "stats") appShell.navigate("stats");
}

export function openAgentInCost(agentId: string) {
  window.costHost?.set({ agents: agentId === "all" ? null : new Set([agentId]), open: null });
  appShell.setStatsTab("cost");
  if (appShell.get().view !== "stats") appShell.navigate("stats");
}

export function openModelInCost(modelKey: string, agentId?: string) {
  const cost = window.costHost;
  if (!cost) return;
  if (cost.state().by !== "model") cost.group("model");
  const snap = cost.get();
  const match = snap.view.models.find(item =>
    item.model === modelKey && (!agentId || agentId === "all" || item.users.some(user => user.agent === agentId))
  ) ?? snap.view.models.find(item => item.key === modelKey || item.model === modelKey);
  if (match) {
    cost.set({ open: match.key });
  } else {
    cost.set({ query: modelKey, all: true });
  }
  appShell.setStatsTab("cost");
  if (appShell.get().view !== "stats") appShell.navigate("stats");
}

export function openDayInUsage(day: string) {
  appShell.setStatsTab("usage");
  if (appShell.get().view !== "stats") appShell.navigate("stats");
  window.usageHost?.selectDay(day);
}
