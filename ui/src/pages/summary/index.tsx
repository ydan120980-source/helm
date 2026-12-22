import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { IconCloudUpload, IconDownload, IconFolder, IconRefresh, IconSearch, IconSettings, IconX } from "@tabler/icons-react";
import { AgentMark, BarChart, Button, Figure, Segmented, StackBar, playSurfaceReveal, widgetTone, type ChartTone } from "@ui/kit";
import { getGlobals, getUsageBridge, showView, useBridge, useProjectSelection, useSourcesHost, type RequestLogRow, type RequestLogsPage, type UsageRow } from "@ui/data";
import { useCostHost } from "@ui/data/cost-host";
import { githubActions, useGithub } from "@ui/data/github-host";
import { useInsightsHost } from "@ui/data/insights-host";
import { useUsageHost } from "@ui/data/usage-host";
import { useSessions, useUsage, useWidgetQuota } from "@ui/data/widget-data";
import { ago } from "../../app-shell";
import { appShell, useShell, type StatsTab } from "../../app-store";
import { agentName, money, short } from "../widgets/shared";
import { nextReset } from "../widgets/quota";
import { formatTps, speedTooltip } from "../perf-card";

// The right column: one calm, focused card per page drawn directly from saved facts.
// On Stats (用量 / 费用 / 请求日志), the summary prioritizes TODAY's live metrics first,
// keeps clear typographic hierarchy with zero text clipping, and links cleanly across all 3 tabs.

const tone = (agent: string, index: number): ChartTone => widgetTone("agent", index, agent);
const tokens = (rows: UsageRow[]) => rows.reduce((sum, row) => sum + row.totalTokens, 0);
const cost = (rows: UsageRow[]) => { const known = rows.filter(row => row.estimatedCostUsd !== null); return known.length ? known.reduce((sum, row) => sum + row.estimatedCostUsd!, 0) : null; };
const unpriced = (rows: UsageRow[]) => rows.filter(row => row.estimatedCostUsd === null).reduce((sum, row) => sum + row.totalTokens, 0);
const shift = (day: string, by: number) => { const at = new Date(day + "T12:00:00Z"); at.setUTCDate(at.getUTCDate() + by); return at.toISOString().slice(0, 10); };
const md = (day: string) => Number(day.slice(5, 7)) + " 月 " + Number(day.slice(8, 10)) + " 日";
const byAgent = (rows: UsageRow[]) => [...new Set(rows.map(row => row.agent))].map(agent => { const own = rows.filter(row => row.agent === agent); return { agent, tokens: tokens(own), cost: cost(own) }; });

function Frame({ title, sub, action, children }: { title: string; sub?: string; action?: ReactNode; children: ReactNode }) {
  return <section className="flex min-h-full w-full min-w-0 flex-1 flex-col gap-5 p-4 pb-8" data-summary-card>
    <header className="flex min-w-0 items-center justify-between gap-2">
      <div className="flex min-w-0 items-baseline gap-2">
        <h2 className="shrink-0 text-subtitle font-semibold text-foreground">{title}</h2>
        {sub ? <span className="truncate text-caption text-muted-foreground">{sub}</span> : null}
      </div>
      {action ? <div className="shrink-0">{action}</div> : null}
    </header>
    {children}
  </section>;
}
function Lead({ figure, unit, unknown, caption }: { figure: string | null; unit?: string; unknown?: "未定价"; caption?: ReactNode }) {
  return <div className="flex min-w-0 flex-col gap-1" data-summary-lead><Figure text={figure} size="md" unit={unit} unknown={unknown} />{caption ? <span className="text-caption text-muted-foreground">{caption}</span> : null}</div>;
}
function Part({ title, partKey, action, grow = false, children }: { title: ReactNode; partKey?: string; action?: ReactNode; grow?: boolean; children: ReactNode }) {
  return <div className={grow ? "flex min-h-32 w-full min-w-0 flex-1 flex-col gap-2.5" : "flex w-full min-w-0 flex-col gap-2.5"} data-summary-part={partKey ?? (typeof title === "string" ? title : undefined)}>
    <div className="flex min-w-0 items-center justify-between gap-2"><span className="min-w-0 truncate text-caption font-semibold text-muted-foreground">{title}</span>{action ? <div className="shrink-0">{action}</div> : null}</div>
    {children}
  </div>;
}
/** One line: a mark, a name (with an optional second line), a value; optional share bar and click handler. */
function Line({ agent, name, detail, detailTail, value, valueTone = "default", share, shareTone, active, onClick }: {
  agent?: string; name: ReactNode; detail?: ReactNode; detailTail?: ReactNode; value: ReactNode; valueTone?: "default" | "warn" | "muted";
  share?: number | null; shareTone?: ChartTone; active?: boolean; onClick?: () => void;
}) {
  const valueColor = valueTone === "warn" ? "text-warn-text" : valueTone === "muted" ? "text-muted-foreground" : "text-foreground";
  const inner = <>
    <div className="flex min-w-0 items-center gap-2.5">
      {agent ? <AgentMark agent={agent} variant="icon" size={16} /> : null}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-body text-foreground">{name}</span>
        {detail || detailTail ? (
          <span className="flex min-w-0 items-center gap-1 text-micro text-muted-foreground">
            {detail ? <span className="min-w-0 truncate">{detail}</span> : null}
            {detail && detailTail ? <span aria-hidden="true" className="shrink-0">{"·"}</span> : null}
            {detailTail ? <span className="shrink-0 tabular-nums">{detailTail}</span> : null}
          </span>
        ) : null}
      </span>
      <span className={"shrink-0 text-body font-semibold tabular-nums " + valueColor}>{value}</span>
    </div>
    {share !== undefined ? <StackBar height={4} unknown={share === null} segments={share === null ? [] : [{ key: "share", value: share, tone: shareTone ?? "accent", label: String(Math.round(share * 100)) + "%" }]} aria-label="占比" /> : null}
  </>;
  if (onClick) {
    return (
      <button
        type="button"
        onClick={onClick}
        data-summary-line
        data-active={active || undefined}
        className="summary-line-btn flex w-full min-w-0 flex-col gap-1.5 rounded-lg px-2 py-1.5 text-left outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        {inner}
      </button>
    );
  }
  return <div className="flex w-full min-w-0 flex-col gap-1.5" data-summary-line>{inner}</div>;
}
function WindowGroup({ agent, name, meta, action, children }: { agent: string; name: string; meta?: string; action?: ReactNode; children: ReactNode }) {
  return <div className="flex flex-col gap-2" data-summary-group={name}>
    <div className="flex min-w-0 items-center gap-2">
      <AgentMark agent={agent} variant="icon" size={16} />
      <span className="min-w-0 flex-1 truncate text-body font-semibold text-foreground">{name}</span>
      {meta ? <span className="shrink-0 text-micro tabular-nums text-muted-foreground">{meta}</span> : null}
      {action ? <div className="shrink-0">{action}</div> : null}
    </div>
    {children}
  </div>;
}
function WindowRow({ label, when, value, share, shareTone }: { label: string; when?: string; value: string; share?: number | null; shareTone: ChartTone }) {
  return <div className="flex flex-col gap-1" data-summary-window>
    <div className="flex min-w-0 items-baseline gap-2 text-body"><span className="min-w-0 flex-1 truncate text-foreground">{label}</span>{when ? <span className="shrink-0 text-caption text-muted-foreground">{when}</span> : null}<span className="w-12 shrink-0 text-right font-semibold tabular-nums text-foreground">{value}</span></div>
    {share !== undefined ? <StackBar height={6} unknown={share === null} segments={share === null ? [] : [{ key: "share", value: share, tone: shareTone, label: value }]} aria-label={label + " " + value} /> : null}
  </div>;
}
function Days({ rows, today, count, pick, label, selectedDay, active, onActiveChange, onSelectDay }: {
  rows: UsageRow[]; today: string; count: number;
  pick: (rows: UsageRow[]) => number | null;
  label: (value: number | null) => string;
  selectedDay?: string | null;
  active?: string | null;
  onActiveChange?: (day: string | null) => void;
  onSelectDay?: (day: string) => void;
}) {
  const [localActive, setLocalActive] = useState<string | null>(null);
  const currentActive = active !== undefined ? active : localActive;
  const setActive = onActiveChange ?? setLocalActive;
  const bars = useMemo(() => {
    const days = Array.from({ length: count }, (_, index) => shift(today, index - count + 1));
    const daySet = new Set(days);
    const byDay = new Map<string, UsageRow[]>();
    for (const row of rows) {
      if (!daySet.has(row.date)) continue;
      const bucket = byDay.get(row.date);
      if (bucket) bucket.push(row);
      else byDay.set(row.date, [row]);
    }
    const raw = days.map(day => {
      const own = byDay.get(day);
      return { day, count: own?.length ?? 0, value: own?.length ? pick(own) : null };
    });
    let peakVal = 0;
    for (const item of raw) {
      if (item.value !== null && Number.isFinite(item.value) && item.value > peakVal) peakVal = item.value;
    }
    return raw.map(({ day, count: n, value }) => ({
      key: day,
      value,
      state: !n ? "unobserved" as const : value === null ? "unpriced" as const : value === 0 ? "zero" as const : "value" as const,
      tone: (selectedDay === day ? "accent" : "ink:1") as ChartTone,
      mark: day === today ? "today" as const : (value !== null && value > 0 && value === peakVal ? "peak" as const : undefined),
      label: md(day) + " " + label(value),
    }));
  }, [rows, today, count, pick, label, selectedDay]);
  return <BarChart
    variant="columns"
    height="days"
    bars={bars}
    active={currentActive}
    onActiveChange={setActive}
    selected={selectedDay ?? null}
    onSelect={onSelectDay}
    dataKey={today + ":" + count}
    aria-label={"最近 " + count + " 天"}
  />;
}
function Note({ children }: { children: ReactNode }) { return <p className="text-caption text-muted-foreground">{children}</p>; }

const SCOPE_MODE_ITEMS: { value: "today" | "all"; label: string }[] = [
  { value: "today", label: "今日" },
  { value: "all", label: "累计" },
];
const STATS_TAB_ITEMS: { value: StatsTab; label: string }[] = [
  { value: "usage", label: "用量" },
  { value: "cost", label: "费用" },
  { value: "logs", label: "请求日志" },
];
const TREND_METRIC_ITEMS: { value: "tokens" | "cost"; label: string }[] = [
  { value: "tokens", label: "量" },
  { value: "cost", label: "费" },
];

function formatLogCost(row: RequestLogRow): string {
  if (row.costLower === null || !Number.isFinite(row.costLower)) return "未定价";
  if (row.costLower === 0) return "$0.00";
  return row.costLower < 0.01 ? "<$0.01" : "$" + row.costLower.toFixed(2);
}

/** Unified, Today-first Stats summary rail shared across 用量 / 费用 / 请求日志 with full bidirectional linkage. */
function StatsSummary({ active = true }: { active?: boolean }) {
  const shell = useShell();
  const activeTab = shell.statsTab;
  const usage = useUsage();
  const usageHost = useUsageHost();
  const costHost = useCostHost();
  const uState = usageHost.get().state;
  const bridge = window.usageBridge;
  const { data: coverage } = useBridge(() => getUsageBridge().pricingCoverage(), { enabled: active && Boolean(bridge), subscribe: bridge?.onUpdate });

  const [scopeMode, setScopeMode] = useState<"today" | "all">("today");
  const [trendMetric, setTrendMetric] = useState<"tokens" | "cost">("tokens");
  const [trendActiveDay, setTrendActiveDay] = useState<string | null>(null);
  const [logPulse, setLogPulse] = useState<RequestLogsPage | null>(null);
  const [tick, setTick] = useState(0);
  const activeRef = useRef(active);
  activeRef.current = active;
  const dirtyRef = useRef(false);
  const lastLogQueryRef = useRef<string | null>(null);

  useEffect(() => {
    const onUpdate = () => {
      if (activeRef.current) {
        lastLogQueryRef.current = null;
        setTick(t => t + 1);
      } else {
        dirtyRef.current = true;
      }
    };
    window.addEventListener("usage-data-change", onUpdate);
    return () => window.removeEventListener("usage-data-change", onUpdate);
  }, []);

  useEffect(() => {
    if (active && dirtyRef.current) {
      dirtyRef.current = false;
      lastLogQueryRef.current = null;
      setTick(t => t + 1);
    }
  }, [active]);

  const effectiveLogPeriod = uState.selectedDay ? undefined : scopeMode === "today" ? "today" : "all";

  useEffect(() => {
    if (!active) return;
    const fn = window.usageBridge?.requestLogs;
    if (!fn) {
      setLogPulse(null);
      return;
    }
    const queryKey = JSON.stringify([uState.agent, uState.model, uState.selectedDay ?? null, effectiveLogPeriod ?? null, tick]);
    if (lastLogQueryRef.current === queryKey) return;
    let cancelled = false;
    void fn({
      agent: uState.agent,
      model: uState.model !== "all" ? uState.model : undefined,
      period: effectiveLogPeriod,
      day: uState.selectedDay ?? undefined,
      page: 1,
      pageSize: 4,
    })
      .then(result => {
        if (!cancelled) {
          lastLogQueryRef.current = queryKey;
          setLogPulse(result);
        }
      })
      .catch(() => { if (!cancelled) setLogPulse(null); });
    return () => { cancelled = true; };
  }, [active, uState.agent, uState.model, uState.selectedDay, effectiveLogPeriod, tick]);

  const view = useMemo(() => {
    if (!usage?.today) return null;
    const todayKey = usage.today;
    const yesterdayKey = shift(todayKey, -1);
    const weekStart = shift(todayKey, -7);
    const monthPrefix = todayKey.slice(0, 7);

    const baseRows = usage.rows.filter(row => {
      if (uState.agent !== "all" && row.agent !== uState.agent) return false;
      if (uState.model !== "all" && row.model !== uState.model) return false;
      return true;
    });

    // Prioritize TODAY's live data by default (or the explicitly clicked day); allow switching to 累计 cleanly.
    const focusDay = uState.selectedDay ?? todayKey;
    const focusRows = uState.selectedDay
      ? baseRows.filter(row => row.date === uState.selectedDay)
      : scopeMode === "today"
        ? baseRows.filter(row => row.date === todayKey)
        : baseRows;

    const allAgentsInFocus = usage.rows.filter(row => {
      if (uState.model !== "all" && row.model !== uState.model) return false;
      if (uState.selectedDay) return row.date === uState.selectedDay;
      return scopeMode === "today" ? row.date === todayKey : true;
    });

    const yesterdayRows = baseRows.filter(row => row.date === yesterdayKey);
    const monthRows = baseRows.filter(row => row.date.slice(0, 7) === monthPrefix && row.date <= todayKey);
    const weekRows = baseRows.filter(row => row.date > weekStart && row.date <= todayKey);

    const focusTokens = tokens(focusRows);
    const focusCost = focusRows.length ? cost(focusRows) : null;
    const yesterdayTokens = yesterdayRows.length ? tokens(yesterdayRows) : null;
    const monthCost = cost(monthRows);
    const dayOfMonth = Math.max(1, Number(todayKey.slice(8, 10)));
    const dailyAvgCost = monthCost === null ? null : monthCost / dayOfMonth;

    const agents = byAgent(allAgentsInFocus).sort((a, b) =>
      activeTab === "cost"
        ? (b.cost ?? -1) - (a.cost ?? -1) || b.tokens - a.tokens
        : b.tokens - a.tokens,
    );
    const allAgentsTokens = tokens(allAgentsInFocus);
    const allAgentsPriced = agents.reduce((sum, item) => sum + (item.cost ?? 0), 0);

    const both = focusRows.filter(row => row.cacheRead !== null && row.inputUncached !== null);
    const read = both.reduce((sum, row) => sum + row.cacheRead!, 0);
    const input = both.reduce((sum, row) => sum + row.inputUncached!, 0);
    const write = both.reduce((sum, row) => sum + (row.cacheWrite ?? 0), 0);
    const hitDenom = read + input + write;

    const dv = getGlobals().displayValues;
    const focusPerf = dv.formatPerf(dv.mergePerf(focusRows));

    return {
      todayKey,
      focusDay,
      titleLabel: uState.selectedDay ? md(uState.selectedDay) : scopeMode === "today" ? "今日统计" : "累计统计",
      subLabel: uState.selectedDay ? "单日" : scopeMode === "today" ? md(todayKey) : undefined,
      focusTokens,
      focusCost,
      focusPerf,
      yesterdayTokens,
      monthCost,
      dailyAvgCost,
      agents,
      allAgentsTokens,
      allAgentsPriced,
      hit: hitDenom > 0 ? read / hitDenom : null,
      weekTokens: tokens(weekRows),
      weekCost: cost(weekRows),
      baseRows,
      missing: unpriced(focusRows),
      any: focusRows.length > 0,
    };
  }, [usage, uState.agent, uState.model, uState.selectedDay, scopeMode, activeTab]);

  if (!view) return <Frame title="今日统计"><Note>还没有记录</Note></Frame>;

  const hasFilter = uState.agent !== "all" || uState.model !== "all" || Boolean(uState.selectedDay);
  const hitText = view.hit === null
    ? null
    : view.hit >= 0.995 && view.hit < 1
      ? (Math.floor(view.hit * 1000) / 10).toFixed(1) + "%"
      : view.hit > 0 && view.hit < 0.005
        ? "<1%"
        : Math.round(view.hit * 100) + "%";

  const switchTab = (next: StatsTab) => {
    if (next !== activeTab) appShell.setStatsTab(next);
  };

  const toggleAgentFilter = (agentId: string) => {
    const next = uState.agent === agentId ? "all" : agentId;
    usageHost.set({ agent: next });
    costHost.set({ agents: next === "all" ? null : new Set([next]), open: null });
  };

  const toggleDayFilter = (day: string) => {
    if (uState.selectedDay === day) {
      usageHost.closeDay();
    } else {
      usageHost.selectDay(day);
    }
  };

  const clearFilters = () => {
    usageHost.set({ agent: "all", model: "all", selectedDay: null, trendRange: null });
    costHost.set({ agents: null, query: "", custom: null, month: null, open: null });
  };

  const heroCaptionParts: string[] = [];
  heroCaptionParts.push("估算 " + (view.any ? money(view.focusCost) : "—"));
  if (!uState.selectedDay && scopeMode === "today" && view.yesterdayTokens !== null) {
    heroCaptionParts.push("昨日 " + short(view.yesterdayTokens));
  } else if (hitText !== null) {
    heroCaptionParts.push("缓存命中 " + hitText);
  }

  return (
    <Frame
      title={view.titleLabel}
      sub={view.subLabel}
      action={
        uState.selectedDay ? (
          <Button variant="ghost" size="compact" leadingIcon={IconX} onClick={clearFilters}>
            {"回今日"}
          </Button>
        ) : (
          <Segmented
            size="compact"
            value={scopeMode}
            onChange={setScopeMode}
            aria-label="概要时间范围"
            items={SCOPE_MODE_ITEMS}
          />
        )
      }
    >
      {/* Clear Hero Focal Point: Today's (or selected day's) headline usage & cost — updates in place so Segmented spring pills, Figure odometer, and charts never remount or twitch. */}
      <Lead
        figure={short(view.focusTokens)}
        unit="Token"
        caption={heroCaptionParts.join(" · ")}
      />

      {/* Standard Kit Segmented Tab Switcher (spring sliding thumb) + 2 Roomy Metric Cards */}
      <div className="flex flex-col gap-2.5" data-stats-summary-tabs>
        <div className="summary-seg-full">
          <Segmented
            size="compact"
            value={activeTab}
            onChange={switchTab}
            aria-label="切换统计视图"
            items={STATS_TAB_ITEMS}
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <button
            type="button"
            onClick={() => switchTab("cost")}
            className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
          >
            <span className="text-micro text-muted-foreground">{"本月累计"}</span>
            <span className="text-body font-semibold tabular-nums">{view.monthCost === null ? "未定价" : money(view.monthCost)}</span>
            <span className="text-micro text-muted-foreground tabular-nums">
              {view.dailyAvgCost !== null ? "日均 " + money(view.dailyAvgCost) : "估算"}
            </span>
          </button>
          <button
            type="button"
            onClick={() => switchTab("logs")}
            className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
          >
            <span className="text-micro text-muted-foreground">{uState.selectedDay ? "当日请求" : scopeMode === "today" ? "今日请求" : "累计请求"}</span>
            <span className="text-body font-semibold tabular-nums">
              {logPulse ? (logPulse.total >= 1e4 ? short(logPulse.total) : logPulse.total.toLocaleString()) + " 条" : "—"}
            </span>
            <span
              className="text-micro text-muted-foreground tabular-nums"
              title={view.focusPerf?.e2eSpeed ? speedTooltip(view.focusPerf) : undefined}
            >
              {view.focusPerf?.e2eSpeed ? `${view.focusPerf.e2eSpeed} 生成` : hitText ? `缓存 ${hitText}` : "查看明细"}
            </span>
          </button>
        </div>
      </div>

      {/* Interactive Agent Distribution (Today-first; clicking filters all 3 tabs) */}
      <Part
        title={uState.selectedDay ? "当日各 Agent" : scopeMode === "today" ? "今日各 Agent" : "累计各 Agent"}
        action={hasFilter ? (
          <Button variant="ghost" size="compact" onClick={clearFilters}>
            {"重置筛选"}
          </Button>
        ) : undefined}
      >
        {view.agents.length ? (
          <div className="flex flex-col gap-0.5">
            {view.agents.slice(0, 5).map((item, index) => {
              const isSelected = uState.agent === item.agent;
              const share = activeTab === "cost"
                ? (item.cost === null || !view.allAgentsPriced ? null : item.cost / view.allAgentsPriced)
                : (view.allAgentsTokens ? item.tokens / view.allAgentsTokens : null);
              return (
                <Line
                  key={item.agent}
                  agent={item.agent}
                  name={agentName(item.agent)}
                  detailTail={activeTab === "cost" ? short(item.tokens) + " Token" : money(item.cost)}
                  value={activeTab === "cost" ? money(item.cost) : short(item.tokens)}
                  share={share}
                  shareTone={tone(item.agent, index)}
                  active={isSelected}
                  onClick={() => toggleAgentFilter(item.agent)}
                />
              );
            })}
          </div>
        ) : (
          <Note>{scopeMode === "today" && !uState.selectedDay ? "今天还没有用量，可点右上角「累计」查看全部" : "当前范围还没有用量"}</Note>
        )}
      </Part>

      {/* Interactive 7-Day Trend (Clicking any day syncs all 3 tabs; hovering updates title inline without popup occlusion) */}
      {(() => {
        const defaultTitle = trendMetric === "cost" ? `近 7 天 · ${money(view.weekCost)}` : `近 7 天 · ${short(view.weekTokens)}`;
        let pointedTitle: string | null = null;
        if (trendActiveDay) {
          const own = view.baseRows.filter(row => row.date === trendActiveDay);
          const val = own.length ? (trendMetric === "cost" ? cost(own) : tokens(own)) : null;
          const text = val === null
            ? (own.length && trendMetric === "cost" ? "未定价" : "无记录")
            : trendMetric === "cost" ? money(val) : short(val);
          pointedTitle = `${md(trendActiveDay)} · ${text}`;
        }
        return <Part
          partKey={defaultTitle}
          title={pointedTitle ? <span data-summary-days-readout className="font-medium tabular-nums text-foreground">{pointedTitle}</span> : <span className="tabular-nums">{defaultTitle}</span>}
          action={
            <Segmented
              size="compact"
              value={trendMetric}
              onChange={setTrendMetric}
              aria-label="近 7 天趋势指标"
              items={TREND_METRIC_ITEMS}
            />
          }
        >
          <Days
            rows={view.baseRows}
            today={view.todayKey}
            count={7}
            selectedDay={uState.selectedDay}
            active={trendActiveDay}
            onActiveChange={setTrendActiveDay}
            onSelectDay={toggleDayFilter}
            pick={trendMetric === "cost" ? cost : tokens}
            label={value => value === null ? (trendMetric === "cost" ? "未定价" : "无记录") : trendMetric === "cost" ? money(value) : short(value) + " Token"}
          />
        </Part>;
      })()}

      {/* Recent Requests Pulse (Cross-linked directly to Request Logs) */}
      <Part
        title="最近请求"
        action={
          <Button variant="ghost" size="compact" onClick={() => switchTab("logs")}>
            {"全部 ›"}
          </Button>
        }
      >
        {logPulse && logPulse.rows.length > 0 ? (
          <div className="flex flex-col gap-0.5" data-summary-recent-logs>
            {logPulse.rows.slice(0, 3).map(row => {
              const speedText = formatTps(row.e2eTps);
              return (
                <Line
                  key={row.id}
                  agent={row.agent}
                  name={row.model}
                  detail={agentName(row.agent)}
                  detailTail={speedText ? `${speedText} 生成` : short(row.totalTokens) + " tok"}
                  value={formatLogCost(row)}
                  onClick={() => {
                    usageHost.set({ agent: row.agent, model: row.model });
                    costHost.set({ agents: new Set([row.agent]), query: row.model, open: null });
                    switchTab("logs");
                  }}
                />
              );
            })}
          </div>
        ) : (
          <Note>当前范围暂无请求记录</Note>
        )}
      </Part>

      {/* Concise Pricing Notices */}
      {view.missing ? <Note>{short(view.missing) + " Token 未定价，未计入金额"}</Note> : null}
      {coverage?.fallbackTokens ? <Note>{"全部历史中有 " + money(coverage.fallbackUsd) + " 为保底估算"}</Note> : null}
      {coverage?.floorTokens ? <p className="text-caption text-destructive" data-summary-floor>{"全部历史中有 " + money(coverage.floorUsd) + " 仅按已报告字段估算"}</p> : null}

      <div className="mt-auto flex flex-wrap items-center gap-2 border-t border-border pt-3.5 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={() => window.usageHost?.refresh?.()}>
          {"刷新统计"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconDownload} onClick={() => window.settingsUi?.openExport()}>
          {"导出数据"}
        </Button>
      </div>
    </Frame>
  );
}

function openSummarySession(session: { key: string; agent: string; title?: string | null; project?: string | null }) {
  const host = window.sessionsHost;
  showView("sessions");
  if (!host) return;
  if (!host.readable(session.agent)) {
    host.read(null);
    host.drillDown(session.agent, "all", session.title || session.project || "");
    return;
  }
  host.read(session as Parameters<typeof host.read>[0]);
}

/** Bottom-anchored Today Pulse + quick actions that eliminate empty vertical voids in docked summaries. */
function SummaryTodayPulse() {
  const usage = useUsage();
  const pulse = useMemo(() => {
    if (!usage?.today) return null;
    const todayRows = usage.rows.filter(row => row.date === usage.today);
    const yesterdayRows = usage.rows.filter(row => row.date === shift(usage.today!, -1));
    const todayTokens = tokens(todayRows);
    const todayCost = todayRows.length ? cost(todayRows) : null;
    const yesterdayTokens = yesterdayRows.length ? tokens(yesterdayRows) : null;
    const agents = byAgent(todayRows).sort((a, b) => b.tokens - a.tokens);
    return {
      todayTokens,
      todayCost,
      yesterdayTokens,
      activeAgents: agents.length,
      segments: agents.slice(0, 4).map((item, index) => ({
        key: item.agent,
        value: todayTokens > 0 ? item.tokens / todayTokens : 0,
        tone: tone(item.agent, index),
        label: agentName(item.agent) + " " + short(item.tokens),
      })),
    };
  }, [usage]);

  if (!pulse) return null;

  return (
    <div className="flex flex-col gap-2.5" data-summary-today-pulse>
      <div className="flex items-center justify-between gap-2">
        <span className="text-caption font-semibold text-muted-foreground">{"今日快照"}</span>
        <Button variant="ghost" size="compact" onClick={() => showView("stats")}>{"统计 ›"}</Button>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <button
          type="button"
          onClick={() => { appShell.setStatsTab("usage"); showView("stats"); }}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="text-micro text-muted-foreground">{"今日 Token"}</span>
          <span className="text-body font-semibold tabular-nums">{short(pulse.todayTokens)}</span>
          <span className="text-micro text-muted-foreground tabular-nums">
            {pulse.yesterdayTokens !== null ? "昨日 " + short(pulse.yesterdayTokens) : "本地统计"}
          </span>
        </button>
        <button
          type="button"
          onClick={() => { appShell.setStatsTab("cost"); showView("stats"); }}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="text-micro text-muted-foreground">{"今日估算"}</span>
          <span className="text-body font-semibold tabular-nums">{money(pulse.todayCost)}</span>
          <span className="text-micro text-muted-foreground tabular-nums">
            {pulse.activeAgents > 0 ? pulse.activeAgents + " 个活跃 Agent" : "暂无记录"}
          </span>
        </button>
      </div>
      {pulse.segments.length > 0 ? (
        <StackBar height={6} segments={pulse.segments} aria-label="今日各 Agent 占比" />
      ) : null}
    </div>
  );
}

function QuotaSummary() {
  const { host, grid } = useWidgetQuota(), m = host.model, next = nextReset(host, grid, "all");
  const list = useSessions();
  const githubState = useGithub().state;
  const canSync = (githubState.connection.status === "connected" || githubState.connection.status === "expired")
    && githubState.sync.enabled
    && Boolean(githubState.sync.repository);
  const dials = grid.hero?.now?.dials ?? [], warned = grid.live.filter(entry => entry.warn);
  const walletTiles = useMemo(() => {
    const tiles = grid.hero?.wallets?.tiles ?? [];
    return tiles.filter(tile => !tile.empty && tile.value);
  }, [grid.hero?.wallets?.tiles]);
  const [expandedAgents, setExpandedAgents] = useState<Record<string, boolean>>({});
  const agentWindowGroups = useMemo(() => {
    const accountById = new Map(grid.list.map(acc => [acc.id, acc]));
    // Use canonical backend storage order (`grid.providerOrdinals` / `grid.list`) so 账号 1 / 账号 2
    // never swap when cards are dragged or re-sorted by warning status.
    const canonicalOrd = new Map<string, number>();
    const perAgentSeq = new Map<string, number>();
    for (const acc of grid.list) {
      const n = (perAgentSeq.get(acc.agent) ?? 0) + 1;
      perAgentSeq.set(acc.agent, n);
      canonicalOrd.set(acc.id, n);
    }
    const accountsByAgent = new Map<string, string[]>();
    for (const dial of dials) {
      let arr = accountsByAgent.get(dial.agent);
      if (!arr) accountsByAgent.set(dial.agent, arr = []);
      if (!arr.includes(dial.account)) arr.push(dial.account);
    }
    const compactWinLabel = (raw: string) => raw.replace(/^5\s*小时$/, "5h").replace(/^24\s*小时$/, "24h");
    const grouped = new Map<string, {
      agent: string;
      name: string;
      accountCount: number;
      rows: { key: string; account: string; accountOrd: number; acctTag: string; shortLabel: string; label: string; when?: string; value: string; share?: number | null; rank: number }[];
    }>();
    for (const dial of dials) {
      const accIds = accountsByAgent.get(dial.agent) ?? [dial.account];
      const multiAcc = accIds.length > 1;
      const ord = canonicalOrd.get(dial.account) ?? (accIds.indexOf(dial.account) + 1);
      const rawAlias = accountById.get(dial.account)?.alias?.trim() ?? "";
      const acctTag = multiAcc
        ? (rawAlias && rawAlias.toLowerCase() !== dial.name.trim().toLowerCase() && rawAlias.toLowerCase() !== dial.agent.trim().toLowerCase() ? rawAlias : `账号 ${ord}`)
        : "";
      const poolShort = dial.sub ? dial.sub.replace(/\s*models$/i, "").replace(/Claude and GPT/i, "Claude/GPT") : "";
      let entry = grouped.get(dial.agent);
      if (!entry) {
        entry = { agent: dial.agent, name: dial.name, accountCount: accIds.length, rows: [] };
        grouped.set(dial.agent, entry);
      }
      for (const win of dial.windows) {
        const winText = compactWinLabel(win.label);
        const shortLabel = [poolShort, winText].filter(Boolean).join(" · ") || winText;
        const label = [acctTag, poolShort, winText].filter(Boolean).join(" · ");
        const rank = win.state === "out" ? -1 : win.state === "ok" && win.remaining !== null ? win.remaining : win.state === "stale" ? 102 : 101;
        entry.rows.push({
          key: `${dial.account}:${dial.sub}:${win.label}`,
          account: dial.account,
          accountOrd: ord,
          acctTag,
          shortLabel,
          label,
          when: win.at ? m.clock(win.at) : undefined,
          value: win.state === "stale" ? "待刷新" : win.text,
          share: win.state === "ok" || win.state === "out" ? (win.value ?? null) === null ? null : Math.max(0, Math.min(1, win.value! / 100)) : undefined,
          rank,
        });
      }
    }
    return [...grouped.values()].map(group => {
      // Keep accounts in stable canonical order (账号 1 -> 账号 2) when expanded.
      const orderedRows = [...group.rows].sort((a, b) => a.accountOrd - b.accountOrd);
      const byAccount = new Map<string, { account: string; acctTag: string; rows: typeof orderedRows }>();
      for (const row of orderedRows) {
        let bucket = byAccount.get(row.account);
        if (!bucket) {
          bucket = { account: row.account, acctTag: row.acctTag, rows: [] };
          byAccount.set(row.account, bucket);
        }
        bucket.rows.push(row);
      }
      if (orderedRows.length <= 2) {
        return { ...group, rows: orderedRows, accountBuckets: [...byAccount.values()], compactRows: orderedRows, extraCount: 0 };
      }
      const perAccountLead: typeof orderedRows = [];
      for (const bucket of byAccount.values()) {
        const tightest = [...bucket.rows].sort((a, b) => a.rank - b.rank)[0];
        if (tightest) perAccountLead.push(tightest);
      }
      const compactRows = perAccountLead.slice(0, Math.max(2, group.accountCount));
      return { ...group, rows: orderedRows, accountBuckets: [...byAccount.values()], compactRows, extraCount: Math.max(0, orderedRows.length - compactRows.length) };
    });
  }, [dials, grid.list, m]);
  const connected = host.get().state.accounts.length || host.get().providerState?.accounts.length;
  const recentSessions = useMemo(() => {
    if (!list?.sessions?.length) return [];
    const labels = window.sessionsHost?.labels() ?? {};
    return [...list.sessions]
      .sort((a, b) => b.end.localeCompare(a.end))
      .slice(0, 3)
      .map(session => {
        const priced = session.days.filter(day => day.estimatedCostUsd !== null);
        return {
          session,
          name: labels[session.key]?.alias || session.title || session.project || "未知项目",
          cost: priced.length ? priced.reduce((sum, day) => sum + day.estimatedCostUsd!, 0) : null,
          tokens: session.days.reduce((sum, day) => sum + day.totalTokens, 0),
        };
      });
  }, [list]);

  return <Frame title="额度" sub={grid.live.length + " 个连接"}>
    {next ? <Lead figure={m.clock(next.at).match(/\d{1,2}:\d{2}$/)?.[0] ?? m.clock(next.at)} caption={"下一次恢复 · " + next.who + " " + next.label + " · " + m.span(next.at - Date.now()) + "后"} />
      : <Note>{connected ? "没有额度窗口" : "还没有连接额度"}</Note>}
    {agentWindowGroups.length ? <Part title="额度窗口" action={<span className="text-caption text-muted-foreground" data-summary-measure>{host.get().prefs.measure === "used" ? "已用" : "剩余"}</span>}>
      <div className="flex flex-col gap-4">
        {agentWindowGroups.map(group => {
          const isExpanded = Boolean(expandedAgents[group.agent]);
          return <WindowGroup
            key={group.agent}
            agent={group.agent}
            name={group.name}
            meta={group.extraCount > 0 ? `${group.rows.length} 窗口` : undefined}
            action={group.extraCount > 0 ? (
              <Button
                variant="ghost"
                size="compact"
                onClick={event => {
                  if (event.detail > 0) event.currentTarget.blur();
                  setExpandedAgents(prev => ({ ...prev, [group.agent]: !prev[group.agent] }));
                }}
              >
                {isExpanded ? "收起" : `展开 +${group.extraCount}`}
              </Button>
            ) : undefined}
          >
            {isExpanded && group.accountCount > 1 ? (
              <div className="flex flex-col gap-3">
                {group.accountBuckets.map(bucket => (
                  <div key={bucket.account} className="flex flex-col gap-1.5 rounded-lg bg-fill/45 px-2.5 py-2">
                    <span className="text-micro font-medium text-muted-foreground">{bucket.acctTag}</span>
                    {bucket.rows.map(row => (
                      <WindowRow key={row.key} label={row.shortLabel} when={row.when} value={row.value} share={row.share} shareTone={tone(group.agent, 0)} />
                    ))}
                  </div>
                ))}
              </div>
            ) : (isExpanded ? group.rows : group.compactRows).map(row => (
              <WindowRow key={row.key} label={row.label} when={row.when} value={row.value} share={row.share} shareTone={tone(group.agent, 0)} />
            ))}
          </WindowGroup>;
        })}
      </div>
    </Part> : null}
    {walletTiles.length ? <Part title="积分与余额">
      <div className="flex flex-col gap-0.5">
        {walletTiles.slice(0, 5).map(tile => (
          <Line
            key={`${tile.agent}:${tile.account}`}
            agent={tile.agent}
            name={tile.name}
            detail={tile.note}
            value={tile.unit === "USD" ? "$" + tile.value : tile.unit === "CNY" ? "¥" + tile.value : tile.value + (tile.unit ? " " + tile.unit : "")}
            valueTone={tile.warn ? "warn" : "default"}
            onClick={() => window.quotaUi?.openDetails?.(tile.agent, tile.account)}
          />
        ))}
      </div>
    </Part> : null}
    <Part title="连接">
      {warned.length ? warned.slice(0, 4).map(entry => <Line key={entry.key} agent={entry.item.agent} name={m.displayName(entry.key, entry.capability.name)} detail={m.brief(entry.item.status.title || entry.item.status.text)} value="需要处理" />) : null}
      <Line name="正常" value={grid.live.length - warned.length} />
      <Line name="未连接" value={grid.idle.length} />
    </Part>

    <div className="flex flex-1 flex-col gap-4 border-t border-border pt-4" data-summary-fusion-dock>
      <SummaryTodayPulse />
      {recentSessions.length ? (
        <Part
          title="最近会话"
          action={<Button variant="ghost" size="compact" onClick={() => showView("sessions")}>{"全部 ›"}</Button>}
        >
          <div className="flex flex-col gap-0.5">
            {recentSessions.map(row => (
              <Line
                key={row.session.key}
                agent={row.session.agent}
                name={row.name}
                detail={row.session.models[0] ?? "模型未记录"}
                detailTail={short(row.tokens) + " Token"}
                value={money(row.cost)}
                onClick={() => openSummarySession(row.session)}
              />
            ))}
          </div>
        </Part>
      ) : null}
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-2 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={() => window.quotaUi?.refreshAll()}>
          {"刷新额度"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconDownload} onClick={() => window.settingsUi?.openExport()}>
          {"导出"}
        </Button>
        {canSync ? (
          <Button variant="secondary" size="compact" leadingIcon={IconCloudUpload} onClick={() => githubActions.syncNow()}>
            {githubState.sync.status === "syncing" ? "同步中…" : "同步"}
          </Button>
        ) : null}
      </div>
    </div>
  </Frame>;
}

function SessionsSummary() {
  const list = useSessions();
  const counts = window.sessionsHost?.summary() ?? null;
  const view = useMemo(() => {
    if (!list) return null;
    const all = [...list.sessions].sort((a, b) => b.end.localeCompare(a.end));
    let count = counts?.count ?? null;
    let agentMap = counts?.agents ?? null;
    if (count === null) {
      const now = new Date();
      const todayKey = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
      const todaySessions = all.filter(s => s.end.slice(0, 10) === todayKey || s.days.some(d => d.date === todayKey));
      const basis = todaySessions.length ? todaySessions : all;
      count = basis.length;
      const nextAgents: Record<string, number> = {};
      for (const s of basis) nextAgents[s.agent] = (nextAgents[s.agent] ?? 0) + 1;
      agentMap = nextAgents;
    }
    const agents = Object.entries(agentMap ?? {}).map(([agent, c]) => ({ agent, count: c })).sort((a, b) => b.count - a.count);
    return {
      count,
      agents,
      recent: all.slice(0, 4).map(session => {
        const priced = session.days.filter(day => day.estimatedCostUsd !== null);
        return { session, cost: priced.length ? priced.reduce((sum, day) => sum + day.estimatedCostUsd!, 0) : null, tokens: session.days.reduce((sum, day) => sum + day.totalTokens, 0) };
      }),
    };
  }, [list, counts]);
  if (!view) return <Frame title="会话"><Note>{window.sessionsHost?.recentFailed() ? "会话读取失败，下次更新时重试" : "正在读取会话"}</Note></Frame>;
  return <Frame title="会话" sub="今天">
    <Lead figure={view.count === null ? null : String(view.count)} unit="个会话" />
    {view.agents.length > 1 ? <Part title="今天各 Agent">{view.agents.map((item, index) => <Line key={item.agent} agent={item.agent} name={agentName(item.agent)} value={item.count} share={view.count ? item.count / view.count : null} shareTone={tone(item.agent, index)} />)}</Part> : null}
    <Part title="最近会话">{view.recent.length ? <div className="flex flex-col gap-0.5">{view.recent.map(row => <Line key={row.session.key} agent={row.session.agent} name={window.sessionsHost?.labels()[row.session.key]?.alias || row.session.title || row.session.project || "未知项目"} detail={row.session.models[0] ?? "模型未记录"} detailTail={short(row.tokens) + " Token"} value={money(row.cost)} onClick={() => openSummarySession(row.session)} />)}</div> : <Note>还没有会话</Note>}</Part>
    <div className="flex flex-1 flex-col gap-4 border-t border-border pt-4" data-summary-fusion-dock>
      <SummaryTodayPulse />
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-2 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconSearch} onClick={() => { window.dispatchEvent(new Event("quick-switch")); }}>
          {"快速切换"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={() => window.sessionsHost?.load()}>
          {"刷新会话"}
        </Button>
      </div>
    </div>
  </Frame>;
}

const SOURCE_STATE: Record<string, string> = { verified: "已读取", partial: "部分读取", unverified: "已读取", "not-detected": "未发现", error: "读取出错" };
function SourcesSummary({ active = true }: { active?: boolean }) {
  const usage = useUsage(), host = useSourcesHost(active), hostState = host.get();
  const collection = usage?.collection ?? hostState.collection;
  const sources = useMemo(() => {
    if (usage?.sources?.length) return usage.sources;
    if (hostState.statuses?.length) {
      return hostState.statuses.map(item => ({
        agent: item.agent,
        status: item.status ?? "verified",
        observedRecords: item.observedRecords ?? 0,
        lastSuccess: item.lastSuccess ?? null,
        errors: item.errors ?? [],
      }));
    }
    if (hostState.discovery?.sources?.length) {
      return hostState.discovery.sources.map(item => ({
        agent: item.agent,
        status: item.enabled ? "verified" : "not-detected",
        observedRecords: item.paths?.reduce((sum, p) => sum + (p.files ?? 0), 0) ?? 0,
        lastSuccess: null as string | null,
        errors: [] as string[],
      }));
    }
    return [];
  }, [usage?.sources, hostState.statuses, hostState.discovery]);
  const recorded = sources.filter(source => source.observedRecords > 0);
  const state = !collection ? (recorded.length ? "已读取" : "—") : !collection.enabled ? "已暂停" : collection.collecting ? "正在采集" : collection.error ? "上次没有完成" : collection.checkedAt ? ago(collection.checkedAt) : recorded.length ? "已读取" : "尚未采集";
  const isUnreportedOnly = (source: (typeof sources)[number]) =>
    source.status === "error" && !source.observedRecords && source.errors.length > 0 && source.errors.every(code => code === "USAGE_UNREPORTED");
  const order = (source: (typeof sources)[number]) =>
    isUnreportedOnly(source) ? 2 : ["error", "partial", "unverified", "verified", "not-detected"].indexOf(source.status);
  return <Frame title="用量来源" sub={"采集 · " + state}>
    <Lead figure={String(recorded.length)} unit={"/ " + sources.length + " 个来源有记录"} />
    <Part title="来源">{sources.length ? [...sources].sort((a, b) => order(a) - order(b)).slice(0, 8).map(source => {
      const unreportedOnly = isUnreportedOnly(source);
      const label = unreportedOnly
        ? "仅会话记录"
        : source.status === "unverified" && !source.observedRecords
          ? "尚未读取"
          : SOURCE_STATE[source.status] ?? source.status;
      const valueTone = unreportedOnly ? "muted" : source.status === "error" ? "warn" : "default";
      return <Line key={source.agent} agent={source.agent} name={agentName(source.agent)} detail={source.observedRecords.toLocaleString("zh-CN") + " 条记录" + (source.lastSuccess ? " · 最近成功 " + ago(source.lastSuccess) : "")} value={label} valueTone={valueTone} />;
    }) : <Note>还没有来源</Note>}</Part>
    <div className="flex flex-1 flex-col gap-4 border-t border-border pt-4" data-summary-fusion-dock>
      <SummaryTodayPulse />
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-2 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={() => Promise.all([window.usageHost?.refresh?.(), window.sourcesHost?.load(true)])}>
          {"刷新"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconSettings} onClick={() => showView("settings")}>
          {"设置"}
        </Button>
      </div>
    </div>
  </Frame>;
}

function ProjectsSummary() {
  const insights = useInsightsHost(), snap = insights.get(), view = snap.view, f = insights.format;
  const projectSel = useProjectSelection();
  const activeProject = projectSel.projects.find(p => p.id === projectSel.selectedId) ?? projectSel.projects[0] ?? null;
  const activeGit = projectSel.activeGit;
  const projectCount = Math.max(view?.projectOptions?.length ?? 0, projectSel.projects.length);
  const budgets = snap.general?.budgetOverview?.budgets ?? [];
  const alerted = budgets.filter(b => b.state === "exceeded" || b.state === "possibly-exceeded").length;
  return <Frame title="项目与工作树" sub={projectCount ? projectCount + " 个项目" : undefined}>
    <Lead figure={view ? f.cost(view.total) : null} unknown="未定价" caption={view ? f.count(view.total.totalTokens) + " Token · " + (f.periods[snap.period] ?? snap.period) : "打开项目页查看按项目统计"} />
    {activeProject ? <Part title={"当前 · " + activeProject.name}>
      <Line name="分支" value={activeProject.branch ?? (activeProject.isGit ? "Git" : "本地目录")} />
      <Line name="工作树" value={(activeGit?.worktrees.length ?? activeProject.worktreeCount) + " 个"} />
      <Line name="未提交变更" value={activeProject.dirtyCount + " 个文件"} />
      <Line name="工作树冲突" value={(activeGit?.conflicts.length ?? activeProject.conflictCount) > 0 ? (activeGit?.conflicts.length ?? activeProject.conflictCount) + " 项需处理" : "无冲突"} />
    </Part> : null}
    {budgets.length ? <Part title="预算">
      <Line name="已设预算" value={budgets.length + " 项"} />
      <Line name="状态" value={alerted > 0 ? alerted + " 项达到或可能超过" : "均未超预算"} />
    </Part> : <Note>可在项目页按自然周期设置预算提醒</Note>}
    <div className="flex flex-1 flex-col gap-4 border-t border-border pt-4" data-summary-fusion-dock>
      <SummaryTodayPulse />
      <div className="mt-auto flex flex-wrap items-center gap-2 pt-2 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconFolder} onClick={() => showView("projects")}>
          {"打开项目页"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconDownload} onClick={() => window.settingsUi?.openExport()}>
          {"导出"}
        </Button>
      </div>
    </div>
  </Frame>;
}

type SummaryBucket = "quota" | "stats" | "projects" | "sessions" | "sources";
const BUCKET_OF: Record<string, SummaryBucket> = {
  quota: "quota",
  stats: "stats",
  usage: "stats",
  cost: "stats",
  logs: "stats",
  projects: "projects",
  sessions: "sessions",
  sources: "sources",
};
const BUCKET_PAGES: Record<SummaryBucket, (props: { active: boolean }) => ReactNode> = {
  quota: QuotaSummary,
  stats: StatsSummary,
  projects: ProjectsSummary,
  sessions: SessionsSummary,
  sources: SourcesSummary,
};
export function PageSummary({ view, animateSwitch = true }: { view: string; animateSwitch?: boolean }) {
  const bucket = BUCKET_OF[view];
  const [visited, setVisited] = useState<Partial<Record<SummaryBucket, boolean>>>(() => (bucket ? { [bucket]: true } : {}));
  if (bucket && !visited[bucket]) {
    setVisited(prev => (prev[bucket] ? prev : { ...prev, [bucket]: true }));
  }
  const paneRefs = useRef<Partial<Record<SummaryBucket, HTMLDivElement | null>>>({});
  const prevBucketRef = useRef<SummaryBucket | undefined>(bucket);
  useLayoutEffect(() => {
    if (!bucket) return;
    const changed = prevBucketRef.current !== undefined && prevBucketRef.current !== bucket;
    prevBucketRef.current = bucket;
    if (changed && animateSwitch) {
      playSurfaceReveal(paneRefs.current[bucket] ?? null, "summary");
    }
  }, [bucket, animateSwitch]);

  if (!bucket) return null;
  const buckets = Object.keys(visited) as SummaryBucket[];
  return (
    <div className="flex min-h-full w-full min-w-0 flex-1 flex-col" data-page-summary={view} data-fill="">
      {buckets.map(key => {
        const Page = BUCKET_PAGES[key];
        const active = key === bucket;
        return (
          <div
            key={key}
            ref={node => { paneRefs.current[key] = node; }}
            hidden={!active}
            data-summary-pane={key}
            className="flex min-h-full w-full min-w-0 flex-1 flex-col"
          >
            <Page active={active} />
          </div>
        );
      })}
    </div>
  );
}
