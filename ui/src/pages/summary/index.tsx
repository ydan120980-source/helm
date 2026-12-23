import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  IconAlertTriangle,
  IconCloudUpload,
  IconDownload,
  IconFolder,
  IconFolderPlus,
  IconPin,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSettings,
  IconShieldCheck,
  IconX,
} from "@tabler/icons-react";
import {
  AgentMark,
  BarChart,
  Button,
  Figure,
  SearchField,
  Segmented,
  StackBar,
  playSurfaceReveal,
  widgetTone,
  type ChartTone,
} from "@ui/kit";
import {
  getGlobals,
  getUsageBridge,
  projectNavigation,
  showView,
  useBridge,
  useProjectSelection,
  useSessionsHost,
  useSourcesHost,
  type RequestLogRow,
  type RequestLogsPage,
  type SessionRange,
  type UsageRow,
} from "@ui/data";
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

// The right column: one deep, genuinely interactive companion card per page drawn directly from saved facts.
// On Stats (用量 / 费用 / 请求日志), each tab pivots the entire drawer lens cleanly; on Projects, Sessions,
// and Sources, every list row and metric tile filters, switches context, or drills directly into the live view.

const tone = (agent: string, index: number): ChartTone => widgetTone("agent", index, agent);
const tokens = (rows: UsageRow[]) => rows.reduce((sum, row) => sum + row.totalTokens, 0);
const cost = (rows: UsageRow[]) => {
  const known = rows.filter(row => row.estimatedCostUsd !== null);
  return known.length ? known.reduce((sum, row) => sum + row.estimatedCostUsd!, 0) : null;
};
const unpriced = (rows: UsageRow[]) =>
  rows.filter(row => row.estimatedCostUsd === null).reduce((sum, row) => sum + row.totalTokens, 0);
const shift = (day: string, by: number) => {
  const at = new Date(day + "T12:00:00Z");
  at.setUTCDate(at.getUTCDate() + by);
  return at.toISOString().slice(0, 10);
};
const md = (day: string) => Number(day.slice(5, 7)) + " 月 " + Number(day.slice(8, 10)) + " 日";
const byAgent = (rows: UsageRow[]) =>
  [...new Set(rows.map(row => row.agent))].map(agent => {
    const own = rows.filter(row => row.agent === agent);
    return { agent, tokens: tokens(own), cost: cost(own) };
  });

function formatLocalClock(ts: string): string {
  const d = new Date(ts);
  if (!Number.isFinite(d.getTime())) return ts.slice(11, 16) || "";
  return String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
}

function Frame({ title, sub, action, children }: { title: string; sub?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex min-h-full w-full min-w-0 flex-1 flex-col gap-5 p-4 pb-8" data-summary-card>
      <header className="flex min-w-0 items-center justify-between gap-2">
        <div className="flex min-w-0 items-baseline gap-2">
          <h2 className="shrink-0 text-subtitle font-semibold text-foreground">{title}</h2>
          {sub ? <span className="truncate text-caption text-muted-foreground">{sub}</span> : null}
        </div>
        {action ? <div className="shrink-0">{action}</div> : null}
      </header>
      {children}
    </section>
  );
}
function Lead({ figure, unit, unknown, caption }: { figure: string | null; unit?: string; unknown?: "未定价"; caption?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1" data-summary-lead>
      <Figure text={figure} size="md" unit={unit} unknown={unknown} />
      {caption ? <span className="text-caption text-muted-foreground">{caption}</span> : null}
    </div>
  );
}
function Part({ title, partKey, action, grow = false, children }: {
  title: ReactNode; partKey?: string; action?: ReactNode; grow?: boolean; children: ReactNode;
}) {
  return (
    <div
      className={grow ? "flex min-h-32 w-full min-w-0 flex-1 flex-col gap-2.5" : "flex w-full min-w-0 flex-col gap-2.5"}
      data-summary-part={partKey ?? (typeof title === "string" ? title : undefined)}
    >
      <div className="flex min-w-0 items-center justify-between gap-2">
        <span className="min-w-0 truncate text-caption font-semibold text-muted-foreground">{title}</span>
        {action ? <div className="shrink-0">{action}</div> : null}
      </div>
      {children}
    </div>
  );
}
/** One line: a mark, a name (with an optional second line), a value; optional share bar and click handler. */
function Line({ agent, name, detail, detailTail, value, valueTone = "default", share, shareTone, active, onClick }: {
  agent?: string; name: ReactNode; detail?: ReactNode; detailTail?: ReactNode; value: ReactNode;
  valueTone?: "default" | "warn" | "muted"; share?: number | null; shareTone?: ChartTone; active?: boolean; onClick?: () => void;
}) {
  const valueColor = valueTone === "warn" ? "text-warn-text" : valueTone === "muted" ? "text-muted-foreground" : "text-foreground";
  const inner = (
    <>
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
      {share !== undefined ? (
        <StackBar
          height={4}
          unknown={share === null}
          segments={share === null ? [] : [{ key: "share", value: share, tone: shareTone ?? "accent", label: String(Math.round(share * 100)) + "%" }]}
          aria-label="占比"
        />
      ) : null}
    </>
  );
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
  return (
    <div className="flex flex-col gap-2" data-summary-group={name}>
      <div className="flex min-w-0 items-center gap-2">
        <AgentMark agent={agent} variant="icon" size={16} />
        <span className="min-w-0 flex-1 truncate text-body font-semibold text-foreground">{name}</span>
        {meta ? <span className="shrink-0 text-micro tabular-nums text-muted-foreground">{meta}</span> : null}
        {action ? <div className="shrink-0">{action}</div> : null}
      </div>
      {children}
    </div>
  );
}
function WindowRow({ label, when, value, share, shareTone }: { label: string; when?: string; value: string; share?: number | null; shareTone: ChartTone }) {
  return (
    <div className="flex flex-col gap-1" data-summary-window>
      <div className="flex min-w-0 items-baseline gap-2 text-body">
        <span className="min-w-0 flex-1 truncate text-foreground">{label}</span>
        {when ? <span className="shrink-0 text-caption text-muted-foreground">{when}</span> : null}
        <span className="w-12 shrink-0 text-right font-semibold tabular-nums text-foreground">{value}</span>
      </div>
      {share !== undefined ? (
        <StackBar
          height={6}
          unknown={share === null}
          segments={share === null ? [] : [{ key: "share", value: share, tone: shareTone, label: value }]}
          aria-label={label + " " + value}
        />
      ) : null}
    </div>
  );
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
  return (
    <BarChart
      variant="columns"
      height="days"
      bars={bars}
      active={currentActive}
      onActiveChange={setActive}
      selected={selectedDay ?? null}
      onSelect={onSelectDay}
      dataKey={today + ":" + count}
      aria-label={"最近 " + count + " 天"}
    />
  );
}
function Note({ children }: { children: ReactNode }) {
  return <p className="text-caption text-muted-foreground">{children}</p>;
}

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
const SESSION_RANGE_ITEMS: { value: SessionRange; label: string }[] = [
  { value: "today", label: "今日" },
  { value: "7", label: "7 天" },
  { value: "all", label: "全部" },
];
const SOURCE_FILTER_ITEMS: { value: "all" | "recorded" | "attention"; label: string }[] = [
  { value: "all", label: "全部" },
  { value: "recorded", label: "有记录" },
  { value: "attention", label: "待处理" },
];

function formatLogCost(row: RequestLogRow): string {
  if (row.costLower === null || !Number.isFinite(row.costLower)) return "未定价";
  if (row.costLower === 0) return "$0.00";
  return row.costLower < 0.01 ? "<$0.01" : "$" + row.costLower.toFixed(2);
}

/** Tailored Stats summary rail that genuinely pivots its focal figure, breakdown, and controls across 用量 / 费用 / 请求日志. */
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
  const [trendMetric, setTrendMetric] = useState<"tokens" | "cost">(activeTab === "cost" ? "cost" : "tokens");
  const [trendActiveDay, setTrendActiveDay] = useState<string | null>(null);
  const [logPulse, setLogPulse] = useState<RequestLogsPage | null>(null);
  const [tick, setTick] = useState(0);
  const activeRef = useRef(active);
  activeRef.current = active;
  const dirtyRef = useRef(false);
  const lastLogQueryRef = useRef<string | null>(null);

  useEffect(() => {
    setTrendMetric(activeTab === "cost" ? "cost" : "tokens");
  }, [activeTab]);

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
  const logPageSize = activeTab === "logs" ? 8 : 3;

  useEffect(() => {
    if (!active) return;
    const fn = window.usageBridge?.requestLogs;
    if (!fn) {
      setLogPulse(null);
      return;
    }
    const queryKey = JSON.stringify([uState.agent, uState.model, uState.selectedDay ?? null, effectiveLogPeriod ?? null, logPageSize, tick]);
    if (lastLogQueryRef.current === queryKey) return;
    let cancelled = false;
    void fn({
      agent: uState.agent,
      model: uState.model !== "all" ? uState.model : undefined,
      period: effectiveLogPeriod,
      day: uState.selectedDay ?? undefined,
      page: 1,
      pageSize: logPageSize,
    })
      .then(result => {
        if (!cancelled) {
          lastLogQueryRef.current = queryKey;
          setLogPulse(result);
        }
      })
      .catch(() => { if (!cancelled) setLogPulse(null); });
    return () => { cancelled = true; };
  }, [active, uState.agent, uState.model, uState.selectedDay, effectiveLogPeriod, logPageSize, tick]);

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
    const focusRecords = focusRows.reduce((sum, row) => sum + (row.records ?? 0), 0);
    const focusCost = focusRows.length ? cost(focusRows) : null;
    const yesterdayTokens = yesterdayRows.length ? tokens(yesterdayRows) : null;
    const yesterdayCost = yesterdayRows.length ? cost(yesterdayRows) : null;
    const monthCost = cost(monthRows);
    const dayOfMonth = Math.max(1, Number(todayKey.slice(8, 10)));
    const daysInMonth = new Date(Number(todayKey.slice(0, 4)), Number(todayKey.slice(5, 7)), 0).getDate();
    const dailyAvgCost = monthCost === null ? null : monthCost / dayOfMonth;
    const monthProjectedCost = monthCost !== null && dayOfMonth >= 3 ? (monthCost / dayOfMonth) * daysInMonth : null;

    const agents = byAgent(allAgentsInFocus).sort((a, b) =>
      activeTab === "cost"
        ? (b.cost ?? -1) - (a.cost ?? -1) || b.tokens - a.tokens
        : b.tokens - a.tokens,
    );
    const allAgentsTokens = tokens(allAgentsInFocus);
    const allAgentsPriced = agents.reduce((sum, item) => sum + (item.cost ?? 0), 0);

    // Token breakdown for 用量 lens
    let inputSum = 0, outputSum = 0, cacheReadSum = 0, cacheWriteSum = 0;
    let hasInput = false, hasOutput = false, hasRead = false, hasWrite = false;
    for (const row of focusRows) {
      if (row.inputUncached !== null) { inputSum += row.inputUncached; hasInput = true; }
      if (row.output !== null) { outputSum += row.output; hasOutput = true; }
      if (row.cacheRead !== null) { cacheReadSum += row.cacheRead; hasRead = true; }
      if (row.cacheWrite !== null) { cacheWriteSum += row.cacheWrite; hasWrite = true; }
    }
    const bucketTotal = inputSum + outputSum + cacheReadSum + cacheWriteSum;

    const both = focusRows.filter(row => row.cacheRead !== null && row.inputUncached !== null);
    const read = both.reduce((sum, row) => sum + row.cacheRead!, 0);
    const input = both.reduce((sum, row) => sum + row.inputUncached!, 0);
    const write = both.reduce((sum, row) => sum + (row.cacheWrite ?? 0), 0);
    const hitDenom = read + input + write;

    // Top models by spend for 费用 lens
    const modelMap = new Map<string, { key: string; model: string; agent: string; tokens: number; cost: number; priced: boolean }>();
    for (const row of focusRows) {
      const mKey = `${row.provider || "unknown"}/${row.model}`;
      let entry = modelMap.get(mKey);
      if (!entry) {
        entry = { key: mKey, model: row.model, agent: row.agent, tokens: 0, cost: 0, priced: false };
        modelMap.set(mKey, entry);
      }
      entry.tokens += row.totalTokens;
      if (row.estimatedCostUsd !== null) {
        entry.cost += row.estimatedCostUsd;
        entry.priced = true;
      }
    }
    const topModels = [...modelMap.values()]
      .sort((a, b) => (b.priced ? b.cost : -1) - (a.priced ? a.cost : -1) || b.tokens - a.tokens)
      .slice(0, 4);
    const pricedTokens = focusRows.reduce((sum, row) => sum + (row.pricedTokens ?? (row.estimatedCostUsd !== null ? row.totalTokens : 0)), 0);
    const pricedRatio = focusTokens > 0 ? Math.min(1, pricedTokens / focusTokens) : null;
    const distinctModels = modelMap.size;

    const dv = getGlobals().displayValues;
    const focusPerf = dv.formatPerf(dv.mergePerf(focusRows));

    const tabTitle = activeTab === "cost"
      ? (uState.selectedDay ? md(uState.selectedDay) : scopeMode === "today" ? "今日费用" : "累计费用")
      : activeTab === "logs"
        ? (uState.selectedDay ? md(uState.selectedDay) : scopeMode === "today" ? "今日请求" : "累计请求")
        : (uState.selectedDay ? md(uState.selectedDay) : scopeMode === "today" ? "今日用量" : "累计用量");

    return {
      todayKey,
      focusDay,
      titleLabel: tabTitle,
      subLabel: uState.selectedDay ? "单日" : scopeMode === "today" ? md(todayKey) : undefined,
      focusTokens,
      focusRecords,
      focusRows,
      focusCost,
      focusPerf,
      yesterdayTokens,
      yesterdayCost,
      monthCost,
      monthProjectedCost,
      dailyAvgCost,
      agents,
      allAgentsTokens,
      allAgentsPriced,
      hit: hitDenom > 0 ? read / hitDenom : null,
      buckets: { inputSum, outputSum, cacheReadSum, cacheWriteSum, hasInput, hasOutput, hasRead, hasWrite, total: bucketTotal },
      topModels,
      distinctModels,
      pricedRatio,
      weekTokens: tokens(weekRows),
      weekCost: cost(weekRows),
      baseRows,
      missing: unpriced(focusRows),
      any: focusRows.length > 0,
    };
  }, [usage, uState.agent, uState.model, uState.selectedDay, scopeMode, activeTab]);

  const hasLogsBridge = Boolean(window.usageBridge?.requestLogs);
  const effectiveLogs = useMemo<{ page: RequestLogsPage | null; aggregated: boolean }>(() => {
    if (logPulse && (logPulse.rows.length > 0 || logPulse.total > 0)) {
      return { page: logPulse, aggregated: false };
    }
    if (hasLogsBridge && logPulse === null) {
      return { page: null, aggregated: false };
    }
    if (!view || !view.focusRows.length) {
      return { page: logPulse, aggregated: false };
    }
    const rows: RequestLogRow[] = view.focusRows
      .slice()
      .sort((a, b) => b.date.localeCompare(a.date) || b.totalTokens - a.totalTokens)
      .slice(0, 8)
      .map((row, idx) => {
        const recs = Math.max(1, row.records || 1);
        const out = row.output !== null ? Math.round(row.output / recs) : null;
        return {
          id: `summary-fallback-${row.date}-${row.agent}-${row.model}-${idx}`,
          timestamp: row.date,
          agent: row.agent,
          provider: row.provider || "本地记录",
          model: row.model,
          entry: row.entry ?? null,
          sessionKey: null,
          inputUncached: row.inputUncached !== null ? Math.round(row.inputUncached / recs) : null,
          output: out,
          reasoning: row.reasoning !== null ? Math.round(row.reasoning / recs) : null,
          cacheRead: row.cacheRead !== null ? Math.round(row.cacheRead / recs) : null,
          cacheWrite: row.cacheWrite !== null ? Math.round(row.cacheWrite / recs) : null,
          totalTokens: Math.max(1, Math.round(row.totalTokens / recs)),
          cacheHitPct: null,
          costLower: row.estimatedCostUsd !== null ? row.estimatedCostUsd / recs : null,
          costUpper: row.estimatedCostUpperUsd !== null ? row.estimatedCostUpperUsd / recs : null,
          firstTokenMs: null,
          durationMs: null,
          decodeTps: null,
          e2eTps: null,
        };
      });
    const total = Math.max(view.focusRecords, rows.length);
    return {
      aggregated: true,
      page: {
        total,
        page: 1,
        pageSize: 8,
        totalPages: 1,
        providers: new Set(view.focusRows.map(r => r.provider)).size,
        models: view.distinctModels,
        agents: view.agents.map(a => ({ id: a.agent, count: Math.max(1, a.tokens) })),
        rows,
      },
    };
  }, [hasLogsBridge, logPulse, view]);
  const logsPage = effectiveLogs.page;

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
      if (activeTab === "cost") costHost.set({ custom: null, month: null, open: null });
    } else {
      usageHost.selectDay(day);
      if (activeTab === "cost") costHost.selectRange(day, day);
    }
  };

  const clearFilters = () => {
    usageHost.set({ agent: "all", model: "all", selectedDay: null, trendRange: null });
    costHost.set({ agents: null, query: "", custom: null, month: null, open: null });
  };

  const renderTrendPart = () => {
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
    return (
      <Part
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
      </Part>
    );
  };

  const renderLead = () => {
    if (activeTab === "cost") {
      const parts: string[] = [];
      parts.push(short(view.focusTokens) + " Token");
      if (!uState.selectedDay && scopeMode === "today" && view.yesterdayCost !== null) {
        parts.push("昨日 " + money(view.yesterdayCost));
      } else if (view.pricedRatio !== null) {
        parts.push("已计价 " + (view.pricedRatio * 100).toFixed(1) + "%");
      }
      return <Lead figure={view.any ? money(view.focusCost) : null} unknown="未定价" caption={parts.join(" · ")} />;
    }
    if (activeTab === "logs") {
      const reqCount = logsPage?.total ?? (view.focusRecords > 0 ? view.focusRecords : null);
      const totalReqs = reqCount !== null ? (reqCount >= 1e4 ? short(reqCount) : reqCount.toLocaleString()) : null;
      const parts: string[] = [];
      if (view.focusPerf?.e2eSpeed) parts.push(`${view.focusPerf.e2eSpeed} 生成`);
      if (view.focusPerf?.ttft) parts.push(`首字 ${view.focusPerf.ttft}`);
      if (!parts.length) parts.push(short(view.focusTokens) + " Token");
      return <Lead figure={totalReqs} unit="条请求" caption={parts.join(" · ")} />;
    }
    const parts: string[] = [];
    parts.push("估算 " + (view.any ? money(view.focusCost) : "—"));
    if (!uState.selectedDay && scopeMode === "today" && view.yesterdayTokens !== null) {
      parts.push("昨日 " + short(view.yesterdayTokens));
    } else if (hitText !== null) {
      parts.push("缓存命中 " + hitText);
    }
    return <Lead figure={short(view.focusTokens)} unit="Token" caption={parts.join(" · ")} />;
  };

  const totalReqCount = logsPage?.total ?? view.focusRecords;
  const avgTokPerReq = totalReqCount > 0 ? Math.round(view.focusTokens / totalReqCount) : null;
  const avgCostPerReq = totalReqCount > 0 && view.focusCost !== null ? view.focusCost / totalReqCount : null;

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
      {renderLead()}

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

        {/* Lens-specific 2-card KPI grid */}
        {activeTab === "usage" ? (
          <div className="grid grid-cols-2 gap-2" data-stats-lens="usage">
            <button
              type="button"
              onClick={() => switchTab("cost")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"缓存命中率"}</span>
              <span className="text-body font-semibold tabular-nums">{hitText ?? "未报告"}</span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {view.buckets.hasRead ? "读 " + short(view.buckets.cacheReadSum) : "暂无缓存读"}
              </span>
            </button>
            <button
              type="button"
              onClick={() => switchTab("logs")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"生成输出"}</span>
              <span className="text-body font-semibold tabular-nums">
                {view.buckets.hasOutput ? short(view.buckets.outputSum) : "—"}
              </span>
              <span
                className="text-micro text-muted-foreground tabular-nums"
                title={view.focusPerf?.e2eSpeed ? speedTooltip(view.focusPerf) : undefined}
              >
                {view.focusPerf?.e2eSpeed ? `${view.focusPerf.e2eSpeed} 生成` : `${totalReqCount} 条请求`}
              </span>
            </button>
          </div>
        ) : activeTab === "cost" ? (
          <div className="grid grid-cols-2 gap-2" data-stats-lens="cost">
            <button
              type="button"
              onClick={() => { costHost.set({ heroSlide: "month" }); }}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"本月累计"}</span>
              <span className="text-body font-semibold tabular-nums">{view.monthCost === null ? "未定价" : money(view.monthCost)}</span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {view.monthProjectedCost !== null ? "推算 " + money(view.monthProjectedCost) : view.dailyAvgCost !== null ? "日均 " + money(view.dailyAvgCost) : "估算"}
              </span>
            </button>
            <button
              type="button"
              onClick={() => { showView("settings"); window.settingsUi?.openSection("pricing"); }}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"定价覆盖"}</span>
              <span className="text-body font-semibold tabular-nums">
                {view.pricedRatio !== null ? (view.pricedRatio * 100).toFixed(1) + "%" : "—"}
              </span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {view.missing > 0 ? short(view.missing) + " 未计入 ›" : "全部已计入"}
              </span>
            </button>
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-2" data-stats-lens="logs">
            <div className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground">
              <span className="text-micro text-muted-foreground">{"单次均值"}</span>
              <span className="text-body font-semibold tabular-nums">{avgTokPerReq !== null ? short(avgTokPerReq) : "—"}</span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {avgCostPerReq !== null ? "均价 " + money(avgCostPerReq) : "Token / 请求"}
              </span>
            </div>
            <div className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground">
              <span className="text-micro text-muted-foreground">{"覆盖模型"}</span>
              <span className="text-body font-semibold tabular-nums">{view.distinctModels + " 个"}</span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {view.agents.length + " 个活跃 Agent"}
              </span>
            </div>
          </div>
        )}
      </div>

      {/* Lens 1: 用量 — Token Composition + Agent Distribution + 7d Trend */}
      {activeTab === "usage" ? (
        <>
          {view.buckets.total > 0 ? (
            <Part title="Token 构成" partKey="Token 构成">
              <StackBar
                height={6}
                segments={[
                  ...(view.buckets.inputSum > 0 ? [{ key: "in", value: view.buckets.inputSum / view.buckets.total, tone: "accent" as ChartTone, label: "输入 " + short(view.buckets.inputSum) }] : []),
                  ...(view.buckets.outputSum > 0 ? [{ key: "out", value: view.buckets.outputSum / view.buckets.total, tone: "palette:green" as ChartTone, label: "输出 " + short(view.buckets.outputSum) }] : []),
                  ...(view.buckets.cacheReadSum > 0 ? [{ key: "read", value: view.buckets.cacheReadSum / view.buckets.total, tone: "ink:2" as ChartTone, label: "缓存读 " + short(view.buckets.cacheReadSum) }] : []),
                  ...(view.buckets.cacheWriteSum > 0 ? [{ key: "write", value: view.buckets.cacheWriteSum / view.buckets.total, tone: "warn" as ChartTone, label: "缓存写 " + short(view.buckets.cacheWriteSum) }] : []),
                ]}
                aria-label="Token 类型分布"
              />
              <div className="grid grid-cols-2 gap-x-3 gap-y-1.5 text-caption">
                <div className="flex items-baseline justify-between gap-2">
                  <span className="text-muted-foreground">{"输入"}</span>
                  <span className="font-semibold tabular-nums text-foreground">{view.buckets.hasInput ? short(view.buckets.inputSum) : "未报告"}</span>
                </div>
                <div className="flex items-baseline justify-between gap-2">
                  <span className="text-muted-foreground">{"输出"}</span>
                  <span className="font-semibold tabular-nums text-foreground">{view.buckets.hasOutput ? short(view.buckets.outputSum) : "未报告"}</span>
                </div>
                <div className="flex items-baseline justify-between gap-2">
                  <span className="text-muted-foreground">{"缓存读"}</span>
                  <span className="font-semibold tabular-nums text-foreground">{view.buckets.hasRead ? short(view.buckets.cacheReadSum) : "未报告"}</span>
                </div>
                <div className="flex items-baseline justify-between gap-2">
                  <span className="text-muted-foreground">{"缓存写"}</span>
                  <span className="font-semibold tabular-nums text-foreground">{view.buckets.hasWrite ? short(view.buckets.cacheWriteSum) : "未报告"}</span>
                </div>
              </div>
            </Part>
          ) : null}

          <Part
            title={uState.selectedDay ? "当日各 Agent" : scopeMode === "today" ? "今日各 Agent" : "累计各 Agent"}
            action={hasFilter ? <Button variant="ghost" size="compact" onClick={clearFilters}>{"重置筛选"}</Button> : undefined}
          >
            {view.agents.length ? (
              <div className="flex flex-col gap-0.5">
                {view.agents.slice(0, 5).map((item, index) => (
                  <Line
                    key={item.agent}
                    agent={item.agent}
                    name={agentName(item.agent)}
                    detailTail={money(item.cost)}
                    value={short(item.tokens)}
                    share={view.allAgentsTokens ? item.tokens / view.allAgentsTokens : null}
                    shareTone={tone(item.agent, index)}
                    active={uState.agent === item.agent}
                    onClick={() => toggleAgentFilter(item.agent)}
                  />
                ))}
              </div>
            ) : (
              <Note>{scopeMode === "today" && !uState.selectedDay ? "今天还没有用量，可点右上角「累计」查看全部" : "当前范围还没有用量"}</Note>
            )}
          </Part>

          {renderTrendPart()}
        </>
      ) : null}

      {/* Lens 2: 费用 — Top Spending Models + Agent Cost Breakdown + 7d Spend Trend */}
      {activeTab === "cost" ? (
        <>
          <Part
            title="花费最高模型"
            action={hasFilter ? <Button variant="ghost" size="compact" onClick={clearFilters}>{"重置筛选"}</Button> : undefined}
          >
            {view.topModels.length ? (
              <div className="flex flex-col gap-0.5" data-summary-cost-models>
                {view.topModels.map((item, index) => (
                  <Line
                    key={item.key}
                    agent={item.agent}
                    name={item.model}
                    detail={agentName(item.agent)}
                    detailTail={short(item.tokens) + " Token"}
                    value={item.priced ? money(item.cost) : "未定价"}
                    valueTone={item.priced ? "default" : "muted"}
                    share={item.priced && view.focusCost && view.focusCost > 0 ? item.cost / view.focusCost : null}
                    shareTone={tone(item.agent, index)}
                    active={uState.model === item.model}
                    onClick={() => {
                      const patch: { by: "model"; query: string; gapsOnly: boolean; open: string; period?: "all"; custom?: null; month?: null } = {
                        by: "model",
                        query: "",
                        gapsOnly: false,
                        open: item.key,
                      };
                      if (!uState.selectedDay && scopeMode === "all") {
                        patch.period = "all";
                        patch.custom = null;
                        patch.month = null;
                      }
                      costHost.set(patch);
                    }}
                  />
                ))}
              </div>
            ) : (
              <Note>{"当前范围暂无模型费用记录"}</Note>
            )}
          </Part>

          <Part title={uState.selectedDay ? "当日各 Agent 花费" : scopeMode === "today" ? "今日各 Agent 花费" : "累计各 Agent 花费"}>
            {view.agents.length ? (
              <div className="flex flex-col gap-0.5">
                {view.agents.slice(0, 5).map((item, index) => (
                  <Line
                    key={item.agent}
                    agent={item.agent}
                    name={agentName(item.agent)}
                    detailTail={short(item.tokens) + " Token"}
                    value={money(item.cost)}
                    share={item.cost === null || !view.allAgentsPriced ? null : item.cost / view.allAgentsPriced}
                    shareTone={tone(item.agent, index)}
                    active={uState.agent === item.agent}
                    onClick={() => toggleAgentFilter(item.agent)}
                  />
                ))}
              </div>
            ) : (
              <Note>{"当前范围还没有费用记录"}</Note>
            )}
          </Part>

          {renderTrendPart()}
        </>
      ) : null}

      {/* Lens 3: 请求日志 — Interactive Agent Filter Chips + Live Recent Requests Stream */}
      {activeTab === "logs" ? (
        <>
          {view.agents.length > 0 ? (
            <Part
              title="按 Agent 快速筛选"
              action={hasFilter ? <Button variant="ghost" size="compact" onClick={clearFilters}>{"清除"}</Button> : undefined}
            >
              <div className="flex flex-wrap gap-1.5" data-summary-log-filters>
                <button
                  type="button"
                  className="summary-chip-btn"
                  data-active={uState.agent === "all" ? "true" : undefined}
                  onClick={() => toggleAgentFilter("all")}
                >
                  {"全部"}
                </button>
                {view.agents.slice(0, 6).map(item => (
                  <button
                    key={item.agent}
                    type="button"
                    className="summary-chip-btn"
                    data-active={uState.agent === item.agent ? "true" : undefined}
                    onClick={() => toggleAgentFilter(item.agent)}
                  >
                    <AgentMark agent={item.agent} variant="icon" size={12} />
                    <span>{agentName(item.agent)}</span>
                  </button>
                ))}
              </div>
            </Part>
          ) : null}

          <Part
            title="最近请求流"
            action={(() => {
              if (!logsPage || !logsPage.rows.length) return undefined;
              const shown = Math.min(8, logsPage.rows.length);
              if (effectiveLogs.aggregated) {
                return <span className="text-micro tabular-nums text-muted-foreground">{`按模型汇总 · ${logsPage.total} 条`}</span>;
              }
              if (logsPage.total > shown) {
                return <span className="text-micro tabular-nums text-muted-foreground">{`显示前 ${shown} / ${logsPage.total}`}</span>;
              }
              return undefined;
            })()}
          >
            {logsPage && logsPage.rows.length > 0 ? (
              <div className="flex flex-col gap-0.5" data-summary-recent-logs>
                {logsPage.rows.slice(0, 8).map(row => {
                  const speedText = formatTps(row.e2eTps);
                  const stamp = effectiveLogs.aggregated ? md(row.timestamp) : formatLocalClock(row.timestamp);
                  return (
                    <Line
                      key={row.id}
                      agent={row.agent}
                      name={row.model}
                      detail={[stamp, agentName(row.agent)].filter(Boolean).join(" · ")}
                      detailTail={speedText ? `${speedText}` : short(row.totalTokens) + " Token"}
                      value={formatLogCost(row)}
                      valueTone={row.costLower === null ? "muted" : "default"}
                      active={uState.model === row.model && uState.agent === row.agent}
                      onClick={() => {
                        const same = uState.agent === row.agent && uState.model === row.model;
                        usageHost.set(same ? { agent: "all", model: "all" } : { agent: row.agent, model: row.model });
                        costHost.set(same ? { agents: null, query: "", open: null } : { agents: new Set([row.agent]), query: row.model, open: null });
                      }}
                    />
                  );
                })}
              </div>
            ) : (
              <Note>{"当前范围暂无请求记录"}</Note>
            )}
          </Part>
        </>
      ) : null}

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

function QuotaSummary({ active = true }: { active?: boolean }) {
  const { host, grid } = useWidgetQuota(), m = host.model, next = nextReset(host, grid, "all");
  const list = useSessions(active);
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
  const sessionsHost = useSessionsHost(active);
  const quotaSessionLabels = sessionsHost?.get()?.labels ?? sessionsHost?.labels?.() ?? {};
  const recentSessions = useMemo(() => {
    if (!list?.sessions?.length) return [];
    return [...list.sessions]
      .sort((a, b) => b.end.localeCompare(a.end))
      .slice(0, 3)
      .map(session => {
        const priced = session.days.filter(day => day.estimatedCostUsd !== null);
        return {
          session,
          name: quotaSessionLabels[session.key]?.alias || session.title || session.project || "未知项目",
          cost: priced.length ? priced.reduce((sum, day) => sum + day.estimatedCostUsd!, 0) : null,
          tokens: session.days.reduce((sum, day) => sum + day.totalTokens, 0),
        };
      });
  }, [list, quotaSessionLabels]);

  return (
    <Frame title="额度" sub={grid.live.length + " 个连接"}>
      {next ? (
        <Lead
          figure={m.clock(next.at).match(/\d{1,2}:\d{2}$/)?.[0] ?? m.clock(next.at)}
          caption={
            <>
              {"下一次恢复 · " + next.who + " " + next.label + " · "}
              <span className="whitespace-nowrap">{m.span(next.at - Date.now()) + "后"}</span>
            </>
          }
        />
      ) : (
        <Note>{connected ? "没有额度窗口" : "还没有连接额度"}</Note>
      )}
      {agentWindowGroups.length ? (
        <Part title="额度窗口" action={<span className="text-caption text-muted-foreground" data-summary-measure>{host.get().prefs.measure === "used" ? "已用" : "剩余"}</span>}>
          <div className="flex flex-col gap-4">
            {agentWindowGroups.map(group => {
              const isExpanded = Boolean(expandedAgents[group.agent]);
              return (
                <WindowGroup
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
                </WindowGroup>
              );
            })}
          </div>
        </Part>
      ) : null}
      {walletTiles.length ? (
        <Part title="积分与余额">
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
        </Part>
      ) : null}
      <Part title="连接">
        {warned.length ? warned.slice(0, 4).map(entry => <Line key={entry.key} agent={entry.item.agent} name={m.displayName(entry.key, entry.capability.name)} detail={m.brief(entry.item.status.title || entry.item.status.text)} value="需要处理" onClick={() => window.quotaUi?.openDetails?.(entry.item.agent, entry.item.id)} />) : null}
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
    </Frame>
  );
}

/** Interactive Sessions overview drawer: range switch, live search, pinned filter, Agent & project drill-down, direct reader launch. */
function SessionsSummary({ active = true }: { active?: boolean }) {
  const sessionsHost = useSessionsHost(active);
  const list = useSessions(active);
  const usage = useUsage(active);
  const [range, setRange] = useState<SessionRange>("all");
  const [query, setQuery] = useState("");
  const [agentFilter, setAgentFilter] = useState<string>("all");
  const [pinnedOnly, setPinnedOnly] = useState(false);

  // Hold the full session list independently so the right drawer never clobbers SessionsPage's
  // selected range and always retains real day-level token & cost totals across 今日 / 7 天 / 全部.
  useEffect(() => {
    if (!active || !sessionsHost?.holdAll) return;
    return sessionsHost.holdAll();
  }, [active, sessionsHost]);

  const hostSnap = sessionsHost?.get();
  const fullList =
    hostSnap?.all
    ?? (hostSnap?.list && (!hostSnap.listRange || hostSnap.listRange === "all") ? hostSnap.list : null)
    ?? (range === hostSnap?.listRange ? hostSnap?.list : null)
    ?? list;
  const hostLabels = hostSnap?.labels ?? sessionsHost?.labels?.() ?? {};

  const view = useMemo(() => {
    if (!fullList) return null;
    const rawSessions = fullList.sessions ?? [];
    const labels = hostLabels;
    const now = new Date();
    const fallbackToday = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    const todayKey = fullList.today || usage?.today || fallbackToday;
    const cutoff = range === "today" ? todayKey : range === "7" ? shift(todayKey, -6) : null;

    const inRange = rawSessions
      .map(session => {
        const matchingDays = cutoff
          ? session.days.filter(day => day.date >= cutoff && day.date <= todayKey)
          : session.days;
        if (cutoff && !matchingDays.length) return null;
        const pricedDays = matchingDays.filter(day => day.estimatedCostUsd !== null);
        let totalCost = pricedDays.length ? pricedDays.reduce((sum, day) => sum + day.estimatedCostUsd!, 0) : null;
        let totalTok = matchingDays.reduce((sum, day) => sum + day.totalTokens, 0);
        // For "all" sessions whose days array was omitted or empty, recover totals from modelStats if present.
        if (!cutoff && totalTok === 0 && session.modelStats?.length) {
          totalTok = session.modelStats.reduce((sum, stat) => sum + (stat.totalTokens || 0), 0);
          if (totalCost === null) {
            const pricedStats = session.modelStats.filter(stat => stat.estimatedCostUsd !== null);
            if (pricedStats.length) {
              totalCost = pricedStats.reduce((sum, stat) => sum + stat.estimatedCostUsd!, 0);
            }
          }
        }
        const label = labels[session.key];
        const name = label?.alias || session.title || session.project || "未知项目";
        return {
          session,
          name,
          rawProject: session.project || "",
          project: session.project || "未归属项目",
          pinned: Boolean(label?.pinned),
          cost: totalCost,
          tokens: totalTok,
        };
      })
      .filter((row): row is NonNullable<typeof row> => row !== null)
      .sort((a, b) => b.session.end.localeCompare(a.session.end));

    const totalTokens = inRange.reduce((sum, row) => sum + row.tokens, 0);
    const pricedRows = inRange.filter(row => row.cost !== null);
    const totalCost = pricedRows.length ? pricedRows.reduce((sum, row) => sum + row.cost!, 0) : null;
    const pinnedCount = inRange.filter(row => row.pinned).length;

    const byAgentMap = new Map<string, { agent: string; count: number; tokens: number }>();
    const byProjectMap = new Map<string, { project: string; query: string | null; count: number; tokens: number }>();
    for (const row of inRange) {
      const a = byAgentMap.get(row.session.agent) ?? { agent: row.session.agent, count: 0, tokens: 0 };
      a.count++;
      a.tokens += row.tokens;
      byAgentMap.set(row.session.agent, a);
      const p = byProjectMap.get(row.project) ?? { project: row.project, query: row.rawProject || null, count: 0, tokens: 0 };
      p.count++;
      p.tokens += row.tokens;
      byProjectMap.set(row.project, p);
    }

    const q = query.trim().toLowerCase();
    const filtered = inRange.filter(row => {
      if (pinnedOnly && !row.pinned) return false;
      if (agentFilter !== "all" && row.session.agent !== agentFilter) return false;
      if (!q) return true;
      return (
        row.name.toLowerCase().includes(q)
        || row.project.toLowerCase().includes(q)
        || (row.session.models[0] ?? "").toLowerCase().includes(q)
        || agentName(row.session.agent).toLowerCase().includes(q)
      );
    });

    return {
      count: inRange.length,
      totalTokens,
      totalCost,
      pinnedCount,
      agents: [...byAgentMap.values()].sort((a, b) => b.count - a.count || b.tokens - a.tokens),
      projects: [...byProjectMap.values()].sort((a, b) => b.tokens - a.tokens || b.count - a.count).slice(0, 4),
      filtered,
    };
  }, [fullList, hostLabels, usage?.today, range, query, agentFilter, pinnedOnly]);

  if (!view) {
    return (
      <Frame title="会话">
        <Note>{window.sessionsHost?.recentFailed() ? "会话读取失败，下次更新时重试" : "正在读取会话"}</Note>
      </Frame>
    );
  }

  const rangeLabel = range === "today" ? "今日" : range === "7" ? "近 7 天" : "全部";

  return (
    <Frame
      title="会话"
      action={
        <Segmented
          size="compact"
          value={range}
          onChange={next => {
            setRange(next);
            window.sessionsHost?.drillDown(agentFilter, next, query || null);
          }}
          aria-label="会话概要时间范围"
          items={SESSION_RANGE_ITEMS}
        />
      }
    >
      <Lead
        figure={String(view.count)}
        unit="个会话"
        caption={[short(view.totalTokens) + " Token", view.totalCost !== null ? "估算 " + money(view.totalCost) : rangeLabel].join(" · ")}
      />

      <SearchField
        variant="filled"
        value={query}
        onChange={setQuery}
        placeholder="搜索标题、项目或模型…"
        aria-label="筛选会话概要"
      />

      <div className="grid grid-cols-2 gap-2" data-sessions-summary-tiles>
        <button
          type="button"
          data-active={pinnedOnly ? "true" : undefined}
          onClick={() => setPinnedOnly(v => !v)}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="flex items-center gap-1 text-micro text-muted-foreground">
            <IconPin size={12} stroke={1.8} />
            {"已置顶"}
          </span>
          <span className="text-body font-semibold tabular-nums">{view.pinnedCount + " 个"}</span>
          <span className="text-micro text-muted-foreground">{pinnedOnly ? "点击看全部" : "点击仅看置顶"}</span>
        </button>
        <button
          type="button"
          onClick={() => {
            showView("sessions");
            window.sessionsHost?.drillDown(agentFilter, range, query || null);
          }}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="text-micro text-muted-foreground">{rangeLabel + " 估算"}</span>
          <span className="text-body font-semibold tabular-nums">{money(view.totalCost)}</span>
          <span className="text-micro text-muted-foreground tabular-nums">{short(view.totalTokens) + " Token ›"}</span>
        </button>
      </div>

      {view.agents.length > 0 ? (
        <Part
          title="按 Agent 筛选"
          action={agentFilter !== "all" ? <Button variant="ghost" size="compact" onClick={() => setAgentFilter("all")}>{"全部"}</Button> : undefined}
        >
          <div className="flex flex-col gap-0.5">
            {view.agents.slice(0, 5).map((item, index) => (
              <Line
                key={item.agent}
                agent={item.agent}
                name={agentName(item.agent)}
                detailTail={short(item.tokens) + " Token"}
                value={item.count + " 个"}
                share={view.count ? item.count / view.count : null}
                shareTone={tone(item.agent, index)}
                active={agentFilter === item.agent}
                onClick={() => {
                  const next = agentFilter === item.agent ? "all" : item.agent;
                  setAgentFilter(next);
                  window.sessionsHost?.drillDown(next, range, query || null);
                }}
              />
            ))}
          </div>
        </Part>
      ) : null}

      {view.projects.length > 0 ? (
        <Part title="活跃项目">
          <div className="flex flex-col gap-0.5">
            {view.projects.map(item => (
              <Line
                key={item.project}
                name={item.project}
                detail={item.count + " 个会话"}
                value={short(item.tokens)}
                onClick={() => {
                  showView("sessions");
                  window.sessionsHost?.read(null);
                  window.sessionsHost?.drillDown(agentFilter, range, item.query);
                }}
              />
            ))}
          </div>
        </Part>
      ) : null}

      <Part
        title={query.trim() || pinnedOnly || agentFilter !== "all" ? `匹配会话 (${view.filtered.length})` : "最近会话"}
        action={<Button variant="ghost" size="compact" onClick={() => showView("sessions")}>{"全部 ›"}</Button>}
      >
        {view.filtered.length ? (
          <div className="flex flex-col gap-0.5" data-summary-sessions-list>
            {view.filtered.slice(0, 6).map(row => (
              <Line
                key={row.session.key}
                agent={row.session.agent}
                name={row.name}
                detail={row.session.models[0] ?? row.project}
                detailTail={[ago(row.session.end), short(row.tokens)].filter(Boolean).join(" · ")}
                value={money(row.cost)}
                onClick={() => openSummarySession(row.session)}
              />
            ))}
          </div>
        ) : (
          <Note>{query.trim() || pinnedOnly ? "没有符合筛选条件的会话" : "当前范围还没有会话"}</Note>
        )}
      </Part>

      <div className="mt-auto flex flex-wrap items-center gap-2 border-t border-border pt-3.5 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconSearch} onClick={() => { window.dispatchEvent(new Event("quick-switch")); }}>
          {"快速切换"}
        </Button>
        <Button
          variant="secondary"
          size="compact"
          leadingIcon={IconRefresh}
          onClick={() => {
            void Promise.resolve(window.usageHost?.refresh?.())
              .catch(() => undefined)
              .then(() => sessionsHost?.reloadAll?.() ?? sessionsHost?.load?.(range));
          }}
        >
          {"刷新会话"}
        </Button>
      </div>
    </Frame>
  );
}

const SOURCE_STATE: Record<string, string> = {
  verified: "已读取",
  partial: "部分读取",
  unverified: "已读取",
  "not-detected": "未发现",
  error: "读取出错",
};

/** Interactive Sources overview drawer: filter by status, inspect record counts & alerts, click any Agent to jump & expand its paths. */
function SourcesSummary({ active = true }: { active?: boolean }) {
  const usage = useUsage(), host = useSourcesHost(active), hostState = host.get();
  const insights = useInsightsHost(active);
  const [filter, setFilter] = useState<"all" | "recorded" | "attention">("all");
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (active && !hostState.discovery && !hostState.busy) {
      void host.load(false);
    }
  }, [active, host, hostState.discovery, hostState.busy]);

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

  const isUnreportedOnly = (source: (typeof sources)[number]) =>
    source.status === "error" && !source.observedRecords && source.errors.length > 0 && source.errors.every(code => code === "USAGE_UNREPORTED");
  const needsAttention = (source: (typeof sources)[number]) =>
    !isUnreportedOnly(source) && (source.status === "error" || source.status === "partial" || source.errors.length > 0);
  const order = (source: (typeof sources)[number]) =>
    isUnreportedOnly(source) ? 3 : needsAttention(source) ? 0 : source.observedRecords > 0 ? 1 : ["unverified", "verified", "not-detected"].indexOf(source.status) + 2;

  const recorded = sources.filter(source => source.observedRecords > 0);
  const totalRecords = sources.reduce((sum, s) => sum + s.observedRecords, 0);
  const issueCount = sources.filter(needsAttention).length;
  const attentionItems = (insights.items() ?? []).filter(a => (a.fix === "source" || a.kind === "sources") && !a.acknowledged);
  const totalAttention = Math.max(issueCount, attentionItems.length);
  const state = !collection
    ? (recorded.length ? "已读取" : "—")
    : !collection.enabled
      ? "已暂停"
      : collection.collecting
        ? "正在采集"
        : collection.error
          ? "上次没有完成"
          : collection.checkedAt
            ? ago(collection.checkedAt)
            : recorded.length
              ? "已读取"
              : "尚未采集";

  const filteredSources = useMemo(() => {
    const q = query.trim().toLowerCase();
    return [...sources]
      .filter(s => {
        if (filter === "recorded" && s.observedRecords <= 0) return false;
        if (filter === "attention" && !needsAttention(s)) return false;
        if (q && !agentName(s.agent).toLowerCase().includes(q) && !s.agent.toLowerCase().includes(q)) return false;
        return true;
      })
      .sort((a, b) => order(a) - order(b) || b.observedRecords - a.observedRecords);
  }, [sources, filter, query]);

  const focusAgentSource = (agentId: string) => {
    if (window.sourcesUi?.focus) {
      window.sourcesUi.focus(agentId);
    } else {
      showView("sources");
    }
  };

  return (
    <Frame title="用量来源" sub={"采集 · " + state}>
      <Lead
        figure={String(recorded.length)}
        unit={"/ " + sources.length + " 个来源有记录"}
        caption={`共读取 ${totalRecords.toLocaleString("zh-CN")} 条本地记录`}
      />

      <div className="summary-seg-full">
        <Segmented
          size="compact"
          value={filter}
          onChange={setFilter}
          aria-label="筛选用量来源状态"
          items={SOURCE_FILTER_ITEMS}
        />
      </div>

      <div className="grid grid-cols-2 gap-2" data-sources-summary-tiles>
        <button
          type="button"
          onClick={() => { void Promise.all([window.usageHost?.refresh?.(), window.sourcesHost?.load(true)]); }}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="text-micro text-muted-foreground">{"采集记录"}</span>
          <span className="text-body font-semibold tabular-nums">{short(totalRecords)}</span>
          <span className="text-micro text-muted-foreground">{"点击立即刷新"}</span>
        </button>
        <button
          type="button"
          data-tone={totalAttention > 0 ? "warn" : undefined}
          onClick={() => {
            showView("sources");
            window.sourcesUi?.openAttention?.("sources");
          }}
          className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        >
          <span className="flex items-center gap-1 text-micro text-muted-foreground">
            {totalAttention > 0 ? <IconAlertTriangle size={12} stroke={1.8} /> : null}
            {"异常待办"}
          </span>
          <span className="text-body font-semibold tabular-nums">{totalAttention > 0 ? totalAttention + " 项" : "全部正常"}</span>
          <span className="text-micro text-muted-foreground">{totalAttention > 0 ? "点击查看详情 ›" : "来源状态健康"}</span>
        </button>
      </div>

      {sources.length > 6 ? (
        <SearchField
          variant="filled"
          value={query}
          onChange={setQuery}
          placeholder="筛选 Agent 来源…"
          aria-label="筛选用量来源"
        />
      ) : null}

      <Part title={`来源列表 (${filteredSources.length})`}>
        {filteredSources.length ? (
          <div className="flex flex-col gap-0.5" data-summary-sources-list>
            {filteredSources.slice(0, 12).map(source => {
              const unreportedOnly = isUnreportedOnly(source);
              const label = unreportedOnly
                ? "仅会话记录"
                : source.status === "unverified" && !source.observedRecords
                  ? "尚未读取"
                  : SOURCE_STATE[source.status] ?? source.status;
              const valueTone = unreportedOnly ? "muted" : needsAttention(source) ? "warn" : source.observedRecords > 0 ? "default" : "muted";
              return (
                <Line
                  key={source.agent}
                  agent={source.agent}
                  name={agentName(source.agent)}
                  detail={source.observedRecords.toLocaleString("zh-CN") + " 条记录"}
                  detailTail={source.lastSuccess ? ago(source.lastSuccess) : undefined}
                  value={label}
                  valueTone={valueTone}
                  onClick={() => focusAgentSource(source.agent)}
                />
              );
            })}
          </div>
        ) : (
          <Note>{filter === "attention" ? "当前没有待处理的异常来源" : "没有匹配的来源"}</Note>
        )}
      </Part>

      <div className="mt-auto flex flex-wrap items-center gap-2 border-t border-border pt-3.5 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={() => Promise.all([window.usageHost?.refresh?.(), window.sourcesHost?.load(true)])}>
          {"立即采集"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconPlus} onClick={() => { showView("sources"); window.dispatchEvent(new Event("sources-custom-open")); }}>
          {"自定义"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconSettings} onClick={() => showView("settings")}>
          {"设置"}
        </Button>
      </div>
    </Frame>
  );
}

/** Interactive Projects & Worktrees command drawer: quick status tiles, live worktree switcher, searchable project switcher, governance entry. */
function ProjectsSummary({ active = true }: { active?: boolean }) {
  const insights = useInsightsHost(active), snap = insights.get(), view = snap.view, f = insights.format;
  const projectSel = useProjectSelection();
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!active) return;
    void projectNavigation.ensureList();
    if (!insights.get().view && !insights.get().busy) {
      void insights.projects.load(false).catch(() => {});
    }
  }, [active, insights]);

  const activeProject = projectSel.projects.find(p => p.id === projectSel.selectedId) ?? projectSel.projects[0] ?? null;
  const activeGit = projectSel.activeGit;
  const projectCount = Math.max(view?.projectOptions?.length ?? 0, projectSel.projects.length);
  const budgets = snap.general?.budgetOverview?.budgets ?? [];
  const alerted = budgets.filter(b => b.state === "exceeded" || b.state === "possibly-exceeded").length;
  const worktrees = activeGit?.worktrees ?? [];
  const wtCount = worktrees.length || activeProject?.worktreeCount || 0;
  const dirtyCount = activeProject?.dirtyCount ?? 0;
  const conflictCount = activeGit?.conflicts.length ?? activeProject?.conflictCount ?? 0;

  const projectList = useMemo(() => {
    const q = query.trim().toLowerCase();
    return [...projectSel.projects]
      .filter(p => !q || p.name.toLowerCase().includes(q) || (p.branch ?? "").toLowerCase().includes(q) || p.root.toLowerCase().includes(q))
      .sort((a, b) => {
        if (a.id === activeProject?.id) return -1;
        if (b.id === activeProject?.id) return 1;
        if (b.conflictCount !== a.conflictCount) return b.conflictCount - a.conflictCount;
        if (b.dirtyCount !== a.dirtyCount) return b.dirtyCount - a.dirtyCount;
        return b.worktreeCount - a.worktreeCount || a.name.localeCompare(b.name);
      });
  }, [projectSel.projects, activeProject?.id, query]);

  const openProjectTab = (tab: "overview" | "git" | "governance" | "sessions", worktreeId?: string | null) => {
    if (activeProject) {
      projectNavigation.focusProject({ projectId: activeProject.id, tab, worktreeId: worktreeId ?? null });
    } else {
      projectNavigation.setTab(tab);
    }
    showView("projects");
  };

  return (
    <Frame
      title="项目与工作树"
      sub={projectCount ? projectCount + " 个项目" : undefined}
      action={
        <Button variant="ghost" size="compact" onClick={() => void projectNavigation.refreshList()}>
          {"刷新"}
        </Button>
      }
    >
      {view && (view.total.lower !== null || view.total.totalTokens > 0) ? (
        <Lead
          figure={f.cost(view.total)}
          unknown="未定价"
          caption={f.count(view.total.totalTokens) + " Token · " + (f.periods[snap.period] ?? snap.period)}
        />
      ) : activeProject ? (
        <div className="flex min-w-0 flex-col gap-1" data-summary-lead>
          <p className="truncate text-title font-semibold text-foreground">{activeProject.name}</p>
          <p className="truncate text-caption text-muted-foreground tabular-nums">
            {[
              activeProject.branch ?? (activeProject.isGit ? "Git" : "本地目录"),
              wtCount > 0 ? `${wtCount} 个工作树` : null,
              dirtyCount > 0 ? `${dirtyCount} 处未提交改动` : "工作区干净",
            ].filter(Boolean).join(" · ")}
          </p>
        </div>
      ) : (
        <Note>{"选择或添加本地项目查看统计与工作树"}</Note>
      )}

      {activeProject ? (
        <Part
          title={"当前 · " + activeProject.name}
          action={
            <span className="truncate text-micro text-muted-foreground">
              {activeProject.branch ?? (activeProject.isGit ? "Git" : "本地目录")}
            </span>
          }
        >
          <div className="grid grid-cols-2 gap-2" data-projects-summary-tiles>
            <button
              type="button"
              onClick={() => openProjectTab("git")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"工作树"}</span>
              <span className="text-body font-semibold tabular-nums">{wtCount + " 个"}</span>
              <span className="truncate text-micro text-muted-foreground">{activeProject.ahead > 0 ? `领先 ${activeProject.ahead} 提交` : "查看分支 ›"}</span>
            </button>
            <button
              type="button"
              data-tone={dirtyCount > 0 ? "warn" : undefined}
              onClick={() => openProjectTab("git")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"未提交变更"}</span>
              <span className="text-body font-semibold tabular-nums">{dirtyCount + " 个文件"}</span>
              <span className="text-micro text-muted-foreground">{dirtyCount > 0 ? "查看改动 ›" : "工作区干净"}</span>
            </button>
            <button
              type="button"
              data-tone={conflictCount > 0 ? "warn" : undefined}
              onClick={() => openProjectTab("git")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="text-micro text-muted-foreground">{"工作树冲突"}</span>
              <span className="text-body font-semibold tabular-nums">{conflictCount > 0 ? conflictCount + " 项" : "无冲突"}</span>
              <span className="text-micro text-muted-foreground">{conflictCount > 0 ? "立即排查 ›" : "无文件重叠"}</span>
            </button>
            <button
              type="button"
              onClick={() => openProjectTab("governance")}
              className="summary-tile flex min-w-0 flex-col gap-0.5 rounded-lg px-3 py-2 text-left text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="flex items-center gap-1 text-micro text-muted-foreground">
                <IconShieldCheck size={12} stroke={1.8} />
                {"代码检查"}
              </span>
              <span className="text-body font-semibold">{"质量把关"}</span>
              <span className="text-micro text-muted-foreground">{"运行与报告 ›"}</span>
            </button>
          </div>
        </Part>
      ) : null}

      {worktrees.length > 0 ? (
        <Part title={`并行工作树 (${worktrees.length})`}>
          <div className="flex flex-col gap-0.5" data-summary-worktrees-list>
            {worktrees.slice(0, 5).map(wt => {
              const dirty = wt.dirtyFiles.length;
              const statusText = dirty > 0 ? `${dirty} 变动` : wt.ahead > 0 ? `↑${wt.ahead}` : "干净";
              return (
                <Line
                  key={wt.id}
                  name={wt.branch || wt.name}
                  detail={wt.isMain ? "主工作树" : wt.name}
                  detailTail={wt.behind > 0 ? `↓${wt.behind}` : undefined}
                  value={statusText}
                  valueTone={dirty > 0 ? "warn" : "muted"}
                  active={activeGit?.activeWorktreeId === wt.id}
                  onClick={() => openProjectTab("git", wt.id)}
                />
              );
            })}
          </div>
        </Part>
      ) : null}

      {projectSel.projects.length > 0 ? (
        <Part
          title={`切换项目 (${projectList.length})`}
          action={
            <Button variant="ghost" size="compact" leadingIcon={IconFolderPlus} onClick={() => void projectNavigation.addProject()}>
              {"添加"}
            </Button>
          }
        >
          {projectSel.projects.length > 5 ? (
            <SearchField
              variant="filled"
              value={query}
              onChange={setQuery}
              placeholder="搜索项目或分支…"
              aria-label="搜索项目列表"
            />
          ) : null}
          {projectList.length ? (
            <div className="flex flex-col gap-0.5" data-summary-projects-list>
              {projectList.slice(0, 6).map(proj => {
                const detailParts = [proj.branch ?? (proj.isGit ? "Git" : "目录")];
                if (proj.worktreeCount > 1) detailParts.push(proj.worktreeCount + " 工作树");
                const val = proj.conflictCount > 0
                  ? proj.conflictCount + " 冲突"
                  : proj.dirtyCount > 0
                    ? proj.dirtyCount + " 变动"
                    : "干净";
                return (
                  <Line
                    key={proj.id}
                    name={proj.name}
                    detail={detailParts.join(" · ")}
                    value={val}
                    valueTone={proj.conflictCount > 0 || proj.dirtyCount > 0 ? "warn" : "muted"}
                    active={activeProject?.id === proj.id}
                    onClick={() => {
                      projectNavigation.selectProject(proj.id);
                      showView("projects");
                    }}
                  />
                );
              })}
            </div>
          ) : (
            <Note>{"没有匹配的项目"}</Note>
          )}
        </Part>
      ) : null}

      {budgets.length ? (
        <Part title="预算">
          <Line name="已设预算" value={budgets.length + " 项"} onClick={() => openProjectTab("sessions")} />
          <Line
            name="状态"
            value={alerted > 0 ? alerted + " 项达到或可能超过" : "均未超预算"}
            valueTone={alerted > 0 ? "warn" : "default"}
            onClick={() => openProjectTab("sessions")}
          />
        </Part>
      ) : null}

      <div className="mt-auto flex flex-wrap items-center gap-2 border-t border-border pt-3.5 pb-2" data-summary-dock-actions>
        <Button variant="secondary" size="compact" leadingIcon={IconFolder} onClick={() => showView("projects")}>
          {"打开项目页"}
        </Button>
        <Button variant="secondary" size="compact" leadingIcon={IconDownload} onClick={() => window.settingsUi?.openExport()}>
          {"导出"}
        </Button>
      </div>
    </Frame>
  );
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
