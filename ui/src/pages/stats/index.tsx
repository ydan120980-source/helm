import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { IconDownload, IconRefresh, IconX } from "@tabler/icons-react";
import { AgentMark, Button, IconButton, PageHeader, Segmented, SubTabs } from "@ui/kit";
import { useViewActive } from "@ui/data";
import { useCostHost } from "@ui/data/cost-host";
import { useUsageHost } from "@ui/data/usage-host";
import { appShell, useShellSelector, type StatsTab } from "../../app-store";
import { CostPage } from "../cost";
import { UsagePage } from "../usage";
import { RequestLogsPane } from "./request-logs";
import { monthRange } from "./sync-model";
import { openDayInCost, openDayInUsage, useStatsSync } from "./sync";

const PERIODS = [
  { value: "all", label: "累计" },
  { value: "30", label: "30 天" },
  { value: "7", label: "7 天" },
  { value: "today", label: "今日" },
];

type Pill = { key: string; label: string; agent?: string; clear: () => void };

export function StatsPage() {
  const active = useViewActive("stats");
  const statsTab = useShellSelector(state => state.statsTab);
  const usageHost = useUsageHost(active);
  const costHost = useCostHost(active);
  useStatsSync(usageHost, costHost);

  const [mountedTabs, setMountedTabs] = useState<Record<StatsTab, boolean>>(() => ({
    usage: statsTab === "usage",
    cost: statsTab === "cost",
    logs: statsTab === "logs",
  }));
  if (!mountedTabs[statsTab]) {
    setMountedTabs(prev => (prev[statsTab] ? prev : { ...prev, [statsTab]: true }));
  }
  const prevStatsStateRef = useRef<{ active: boolean; tab: StatsTab }>({ active, tab: statsTab });
  const [paneSwitchTab, setPaneSwitchTab] = useState<StatsTab | null>(null);
  useLayoutEffect(() => {
    const prev = prevStatsStateRef.current;
    prevStatsStateRef.current = { active, tab: statsTab };
    if (!active) {
      setPaneSwitchTab(null);
      return;
    }
    if (prev.active && prev.tab !== statsTab) {
      setPaneSwitchTab(statsTab);
    }
  }, [active, statsTab]);
  const pendingCostCalls = useRef<(() => void)[]>([]);
  const pendingUsageCalls = useRef<(() => void)[]>([]);

  // Lazy forwarding proxies keep cross-page window.costUi / window.usageUi calls working
  // before the user has visited the corresponding sub-tab.
  useEffect(() => {
    if (mountedTabs.cost) {
      if (pendingCostCalls.current.length) {
        const queued = pendingCostCalls.current.splice(0);
        const frame = requestAnimationFrame(() => { for (const run of queued) run(); });
        return () => cancelAnimationFrame(frame);
      }
      return;
    }
    if (window.costUi) return;
    const queue = (fn: () => void) => {
      pendingCostCalls.current.push(fn);
      setMountedTabs(prev => (prev.cost ? prev : { ...prev, cost: true }));
    };
    const proxy = Object.freeze({
      render: () => window.costHost?.invalidate(),
      state: () => window.costHost?.state(),
      projects: () => appShell.navigate("projects"),
      analysis: () => appShell.navigate("cost"),
      locate: (target: "month" | "composition" | "coverage" | "analysis") => queue(() => window.costUi?.locate(target)),
      agent: (id: string) => queue(() => window.costUi?.agent(id)),
    });
    const pageProxy = Object.freeze({ render: proxy.render, state: proxy.state });
    window.costUi = proxy;
    window.costPage = pageProxy;
    return () => {
      if (window.costUi === proxy) delete window.costUi;
      if (window.costPage === pageProxy) delete window.costPage;
    };
  }, [mountedTabs.cost]);

  useEffect(() => {
    if (mountedTabs.usage) {
      if (pendingUsageCalls.current.length) {
        const queued = pendingUsageCalls.current.splice(0);
        const frame = requestAnimationFrame(() => { for (const run of queued) run(); });
        return () => cancelAnimationFrame(frame);
      }
      return;
    }
    if (window.usageUi) return;
    const proxy = Object.freeze({
      filters: () => window.usageHost?.filters() ?? { period: "all", agent: "all", source: "all", model: "all" },
      render: () => window.usageHost?.invalidate(),
      locate: (target: "day" | "calendar" | "trend") => {
        pendingUsageCalls.current.push(() => window.usageUi?.locate(target));
        setMountedTabs(prev => (prev.usage ? prev : { ...prev, usage: true }));
      },
    });
    window.usageUi = proxy;
    return () => {
      if (window.usageUi === proxy) delete window.usageUi;
    };
  }, [mountedTabs.usage]);

  const usageSnap = usageHost.get();
  const costSnap = costHost.get();
  const uState = usageSnap.state;
  const cState = costSnap.state;
  const uView = usageSnap.view;

  const hasCustomSpan = Boolean(cState.custom || cState.month || uState.trendRange);

  const pills = useMemo<Pill[]>(() => {
    const out: Pill[] = [];
    if (uState.agent !== "all") {
      out.push({
        key: "agent:" + uState.agent,
        agent: uState.agent,
        label: costHost.model.agentName(uState.agent),
        clear: () => {
          usageHost.set({ agent: "all" });
          costHost.set({ agents: null, open: null });
        },
      });
    } else if (cState.agents && cState.agents.size > 0) {
      const names = [...cState.agents].map(id => costHost.model.agentName(id)).join("、");
      out.push({
        key: "agents",
        label: names,
        clear: () => {
          costHost.set({ agents: null, open: null });
          usageHost.set({ agent: "all" });
        },
      });
    }
    if (uState.source !== "all") {
      const label = uView.sources.find(s => s.value === uState.source)?.label ?? uState.source;
      out.push({
        key: "source",
        label: "来源 " + label,
        clear: () => usageHost.set({ source: "all" }),
      });
    }
    const modelText = uState.model !== "all" ? uState.model : cState.query;
    if (modelText) {
      out.push({
        key: "model",
        label: (uState.model !== "all" ? "模型 " : "筛选 ") + modelText,
        clear: () => {
          if (uState.model !== "all") usageHost.set({ model: "all" });
          if (cState.query) costHost.set({ query: "" });
        },
      });
    }
    const span = cState.custom
      ? { start: cState.custom.from, end: cState.custom.to }
      : cState.month
        ? monthRange(cState.month, costHost.today())
        : uState.trendRange;
    const dayMatchesSingleSpan = Boolean(uState.selectedDay && span && span.start === span.end && span.start === uState.selectedDay);
    if (span && !dayMatchesSingleSpan) {
      out.push({
        key: "range",
        label: span.start === span.end ? span.start : span.start + " – " + span.end,
        clear: () => {
          usageHost.set({ trendRange: null });
          costHost.period(uState.period);
        },
      });
    }
    if (uState.selectedDay) {
      out.push({
        key: "day",
        label: "日期 " + uState.selectedDay,
        clear: () => {
          if (dayMatchesSingleSpan) {
            usageHost.set({ selectedDay: null, trendRange: null });
            costHost.period(uState.period);
          } else {
            usageHost.closeDay();
          }
        },
      });
    }
    return out;
  }, [uState, cState, uView.sources, usageHost, costHost]);

  const resetAll = () => {
    usageHost.set({ period: "all", agent: "all", source: "all", model: "all", trendRange: null, selectedDay: null, slot: null });
    costHost.set({ period: "all", custom: null, month: null, cal: null, agents: null, query: "", open: null });
  };

  return (
    <div className="flex w-full min-w-0 flex-col gap-6" data-stats-page data-stats-tab={statsTab}>
      <PageHeader
        title="统计"
        inlineActions={
          <SubTabs
            value={statsTab === "cost" ? 1 : statsTab === "logs" ? 2 : 0}
            onChange={index => {
              const next = index === 1 ? "cost" : index === 2 ? "logs" : "usage";
              if (next === statsTab) return;
              appShell.setStatsTab(next);
              if (window.scrollY > 0) (window as unknown as { uiDetail?: { scrollTo(top: number): void } }).uiDetail?.scrollTo(0);
            }}
            items={["用量", "费用", "请求日志"]}
            idPrefix="stats-sections"
          />
        }
        actions={
          <div className="flex flex-wrap items-center justify-end gap-3" data-stats-actions>
            <div data-usage-periods>
              <Segmented
                value={hasCustomSpan ? "" : uState.period}
                onChange={period => {
                  usageHost.set({ period, trendRange: null });
                  costHost.period(period);
                }}
                items={PERIODS}
                aria-label="统计时间范围"
              />
            </div>
            <div data-usage-refresh title={usageSnap.busy ? "正在采集…" : "刷新统计"}>
              <IconButton
                icon={IconRefresh}
                label="刷新统计"
                loading={usageSnap.busy}
                disabled={usageSnap.busy}
                onClick={() => void usageHost.refresh()}
              />
            </div>
            <div data-usage-export title={statsTab === "cost" ? "导出费用 CSV" : "导出统计"}>
              <IconButton
                icon={IconDownload}
                label={statsTab === "cost" ? "导出费用 CSV" : "导出统计"}
                loading={statsTab === "cost" && costSnap.exporting}
                disabled={statsTab === "cost" && costSnap.exporting}
                onClick={() => (statsTab === "cost" ? void costHost.export() : usageHost.export())}
              />
            </div>
          </div>
        }
      />
      {pills.length ? (
        <div
          className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-hover px-3 py-2 text-caption"
          data-stats-filters
          role="region"
          aria-label="当前联动筛选"
        >
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-muted-foreground">当前筛选</span>
            {pills.map(pill => (
              <Button
                key={pill.key}
                variant="secondary"
                size="compact"
                onClick={pill.clear}
                aria-label={"清除筛选 " + pill.label}
              >
                <span className="inline-flex items-center gap-1.5">
                  {pill.agent ? <AgentMark agent={pill.agent} variant="icon" size={16} /> : null}
                  <span>{pill.label}</span>
                  <IconX size={12} aria-hidden="true" />
                </span>
              </Button>
            ))}
            {uState.selectedDay ? (
              statsTab === "usage" ? (
                <>
                  <Button variant="ghost" size="compact" onClick={() => openDayInCost(uState.selectedDay!)}>
                    {"查看当日费用 ›"}
                  </Button>
                  <Button variant="ghost" size="compact" onClick={() => appShell.setStatsTab("logs")}>
                    {"查看当日请求 ›"}
                  </Button>
                </>
              ) : statsTab === "cost" ? (
                <>
                  <Button variant="ghost" size="compact" onClick={() => openDayInUsage(uState.selectedDay!)}>
                    {"在用量页查看当日明细 ›"}
                  </Button>
                  <Button variant="ghost" size="compact" onClick={() => appShell.setStatsTab("logs")}>
                    {"查看当日请求 ›"}
                  </Button>
                </>
              ) : (
                <Button variant="ghost" size="compact" onClick={() => openDayInUsage(uState.selectedDay!)}>
                  {"在用量页查看当日明细 ›"}
                </Button>
              )
            ) : null}
          </div>
          <Button variant="ghost" size="compact" onClick={resetAll}>{"重置筛选"}</Button>
        </div>
      ) : null}
      <div
        className="w-full min-w-0"
        hidden={statsTab !== "usage"}
        data-stats-pane="usage"
        data-pane-switch={paneSwitchTab === "usage" ? "true" : undefined}
        onAnimationEnd={() => setPaneSwitchTab(prev => (prev === "usage" ? null : prev))}
      >
        {mountedTabs.usage ? <UsagePage embedded /> : null}
      </div>
      <div
        className="w-full min-w-0"
        hidden={statsTab !== "cost"}
        data-stats-pane="cost"
        data-pane-switch={paneSwitchTab === "cost" ? "true" : undefined}
        onAnimationEnd={() => setPaneSwitchTab(prev => (prev === "cost" ? null : prev))}
      >
        {mountedTabs.cost ? <CostPage embedded /> : null}
      </div>
      <div
        className="w-full min-w-0"
        hidden={statsTab !== "logs"}
        data-stats-pane="logs"
        data-pane-switch={paneSwitchTab === "logs" ? "true" : undefined}
        onAnimationEnd={() => setPaneSwitchTab(prev => (prev === "logs" ? null : prev))}
      >
        {mountedTabs.logs ? <RequestLogsPane active={active && statsTab === "logs"} /> : null}
      </div>
    </div>
  );
}
