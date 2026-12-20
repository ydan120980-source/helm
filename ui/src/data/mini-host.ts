import { useSyncExternalStore } from "react";
import type { SourceStatus, UsageRow } from "./types";
import { hydrateWidgets, type WidgetState } from "./widgets";
import { MINI_WIDGET_KEY, patchMiniWidgetModel } from "./mini-widget-defaults";
import type { QuotaAccount, QuotaDial, QuotaGrid, QuotaGridItem, QuotaHero, QuotaHeroWindow, QuotaHost, QuotaLane, QuotaModel, QuotaPrefs, QuotaResource, QuotaSnapshot } from "./quota-host";

export interface MiniQuotaRow {
  key: string;
  account: string;
  agent: string;
  agentName: string;
  alias?: string | null;
  plan?: string | null;
  status?: "ok" | "warn";
  poolLabel?: string | null;
  window: string;
  kind?: "percent" | "credit" | "balance";
  unit?: string | null;
  currency?: string | null;
  remaining: number;
  remainingAmount?: number | null;
  totalAmount?: number | null;
  usedAmount?: number | null;
  packCount?: number | null;
  resetsAt?: string | null;
  expiresAt?: string | null;
  fresh: boolean;
  fetchedAt?: string | null;
}

export interface MiniAllTime {
  totalTokens: number;
  inputUncached: number | null;
  output: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
  pricedTokens: number;
  estimatedCostUsd: number | null;
  estimatedCostUpperUsd: number | null;
  activeAgents: number;
  sessions: number;
}

export interface MiniSessionRow {
  key: string;
  agent: string;
  title?: string | null;
  project: string;
  cwd: string;
  models: string[];
  start: string;
  end: string;
  days: {
    date: string;
    totalTokens: number;
    inputUncached: number | null;
    output: number | null;
    cacheRead: number | null;
    cacheWrite: number | null;
    estimatedCostUsd: number | null;
    estimatedCostUpperUsd: number | null;
    pricedTokens: number;
  }[];
}

export interface MiniAgentAllTime {
  totalTokens: number;
  pricedTokens: number;
  estimatedCostUsd: number | null;
  estimatedCostUpperUsd: number | null;
}

export interface MiniUsageSummary {
  today: string | null;
  collectedAt: string | null;
  collection: { enabled: boolean; collecting: boolean; checkedAt: string | null; error: string | null };
  allTime: MiniAllTime;
  allTimeByAgent?: Record<string, MiniAgentAllTime>;
  todayActiveAgents: number;
  todaySessions: number;
  daily: UsageRow[];
  hourly: UsageRow[];
  sources: SourceStatus[];
  recentSessions: MiniSessionRow[];
}

export interface MiniSnapshot {
  rows: MiniQuotaRow[];
  usage: MiniUsageSummary | null;
  lightweightMode: boolean;
  pinned: boolean;
  dockPins: string[];
  drawerOpen: boolean;
  widgets: WidgetState | null;
  memoryMb: number | null;
  theme: "light" | "dark";
  mainOpen: boolean;
}

export interface TrayBridgeApi {
  nativeResize?: boolean;
  rows(): Promise<{ rows: MiniQuotaRow[]; more: number }>;
  snapshot?(): Promise<MiniSnapshot>;
  size(height: number, width?: number, animate?: boolean): Promise<boolean>;
  open(command?: string | null): Promise<boolean>;
  refresh?(): Promise<MiniSnapshot>;
  setDockPins?(pins: string[]): Promise<string[]>;
  setLightweight?(enabled: boolean): Promise<boolean>;
  setPinned?(pinned: boolean): Promise<boolean>;
  setDrawer?(open: boolean): Promise<boolean>;
  saveWidgets?(layout: WidgetState): Promise<WidgetState>;
  quit?(): Promise<boolean>;
  dismiss?(): Promise<boolean>;
  onUpdate(callback: () => void): () => void;
}

declare global {
  interface Window {
    trayBridge?: TrayBridgeApi;
    __MINI_PREVIEW_FIXTURE__?: Partial<MiniSnapshot>;
  }
}

const AGENT_NAMES: Record<string, string> = {
  codex: "Codex",
  claude: "Claude Code",
  antigravity: "Antigravity",
  cursor: "Cursor",
  workbuddy: "WorkBuddy",
  deepseek: "DeepSeek Harness",
  gemini: "Gemini CLI",
  opencode: "OpenCode",
  zcode: "ZCode",
  mimo: "MiMo Code",
  copilot: "GitHub Copilot",
  cline: "Cline",
  pi: "Pi",
  continue: "Continue",
  kilo: "Kilo Code",
  qwen: "Qwen Code",
  kimi: "Kimi",
  qoder: "Qoder",
};

function localIsoDate(date: Date): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

function prevMonthDay(nowDate: Date, dayOfMonth: number): string {
  const d = new Date(nowDate.getFullYear(), nowDate.getMonth() - 1, dayOfMonth);
  return localIsoDate(d);
}

function buildPreviewFixture(): MiniSnapshot {
  const now = Date.now();
  const nowDate = new Date(now);
  const iso = (offsetMs: number) => new Date(now + offsetMs).toISOString();
  const today = localIsoDate(nowDate);
  const shiftDay = (delta: number) => {
    const d = new Date(now);
    d.setDate(d.getDate() + delta);
    return localIsoDate(d);
  };
  const row = (partial: Partial<UsageRow> & Pick<UsageRow, "date" | "agent" | "model" | "totalTokens">): UsageRow => ({
    entry: "e",
    provider: partial.agent,
    records: 1,
    partialRecords: 0,
    inputUncached: null,
    output: null,
    cacheRead: null,
    cacheWrite: null,
    reasoning: null,
    pricedTokens: partial.totalTokens,
    boundedTokens: 0,
    estimatedCostUsd: null,
    estimatedCostUpperUsd: null,
    cacheSavingsUsd: null,
    pricingStatus: "priced",
    priceRule: null,
    ...partial,
  } as UsageRow);
  const daily: UsageRow[] = [
    row({ date: prevMonthDay(nowDate, 1), agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 44_200_000, inputUncached: 1_720_000, output: 460_000, cacheRead: 42_020_000, estimatedCostUsd: 26.8, estimatedCostUpperUsd: 26.8 }),
    row({ date: prevMonthDay(nowDate, 5), agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 52_000_000, inputUncached: 1_960_000, output: 520_000, cacheRead: 49_520_000, estimatedCostUsd: 31.4, estimatedCostUpperUsd: 31.4 }),
    row({ date: prevMonthDay(nowDate, 12), agent: "claude", provider: "anthropic", model: "claude-opus-4-6", totalTokens: 46_000_000, inputUncached: 1_800_000, output: 490_000, cacheRead: 43_710_000, estimatedCostUsd: 28.6, estimatedCostUpperUsd: 28.6 }),
    row({ date: shiftDay(-6), agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 28_400_000, inputUncached: 1_100_000, output: 310_000, cacheRead: 26_990_000, estimatedCostUsd: 16.4, estimatedCostUpperUsd: 16.4 }),
    row({ date: shiftDay(-5), agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 31_200_000, inputUncached: 1_240_000, output: 380_000, cacheRead: 29_580_000, estimatedCostUsd: 19.2, estimatedCostUpperUsd: 19.2 }),
    row({ date: shiftDay(-4), agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 54_100_000, inputUncached: 2_100_000, output: 540_000, cacheRead: 51_460_000, estimatedCostUsd: 33.8, estimatedCostUpperUsd: 33.8 }),
    row({ date: shiftDay(-3), agent: "claude", provider: "anthropic", model: "claude-opus-4-6", totalTokens: 71_800_000, inputUncached: 2_600_000, output: 690_000, cacheRead: 68_510_000, estimatedCostUsd: 41.8, estimatedCostUpperUsd: 41.8 }),
    row({ date: shiftDay(-2), agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 46_200_000, inputUncached: 1_850_000, output: 490_000, cacheRead: 43_860_000, estimatedCostUsd: 28.4, estimatedCostUpperUsd: 28.4 }),
    row({ date: shiftDay(-1), agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 41_900_000, inputUncached: 1_650_000, output: 430_000, cacheRead: 39_820_000, estimatedCostUsd: 25.1, estimatedCostUpperUsd: 25.1 }),
    row({ date: today, agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 38_400_000, inputUncached: 1_350_000, output: 245_000, cacheRead: 36_805_000, estimatedCostUsd: 12.8, estimatedCostUpperUsd: 12.8 }),
    row({ date: today, agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 18_240_000, inputUncached: 620_000, output: 118_000, cacheRead: 17_502_000, estimatedCostUsd: 6.42, estimatedCostUpperUsd: 6.42 }),
    row({ date: today, agent: "claude", provider: "anthropic", model: "claude-opus-4-6", totalTokens: 7_500_000, inputUncached: 280_000, output: 49_000, cacheRead: 7_171_000, estimatedCostUsd: 2.37, estimatedCostUpperUsd: 2.37 }),
  ];
  const sumOpt = (field: "inputUncached" | "output" | "cacheRead" | "cacheWrite" | "estimatedCostUsd" | "estimatedCostUpperUsd") => {
    const known = daily.filter(r => r[field] !== null && r[field] !== undefined);
    if (!known.length) return null;
    const total = known.reduce((s, r) => s + (r[field] ?? 0), 0);
    return Math.round(total * 100) / 100;
  };
  const allTime = {
    totalTokens: daily.reduce((s, r) => s + r.totalTokens, 0),
    inputUncached: sumOpt("inputUncached"),
    output: sumOpt("output"),
    cacheRead: sumOpt("cacheRead"),
    cacheWrite: sumOpt("cacheWrite"),
    pricedTokens: daily.reduce((s, r) => s + r.pricedTokens, 0),
    estimatedCostUsd: sumOpt("estimatedCostUsd"),
    estimatedCostUpperUsd: sumOpt("estimatedCostUpperUsd"),
    activeAgents: new Set(daily.map(r => r.agent)).size,
    sessions: 28,
  };
  const hourly: UsageRow[] = [
    row({ date: today, hour: 1, agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 4_200_000, estimatedCostUsd: 1.5, estimatedCostUpperUsd: 1.5 }),
    row({ date: today, hour: 2, agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 7_800_000, estimatedCostUsd: 2.9, estimatedCostUpperUsd: 2.9 }),
    row({ date: today, hour: 12, agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 3_100_000, estimatedCostUsd: 1.1, estimatedCostUpperUsd: 1.1 }),
    row({ date: today, hour: 13, agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 6_400_000, estimatedCostUsd: 2.2, estimatedCostUpperUsd: 2.2 }),
    row({ date: today, hour: 15, agent: "claude", provider: "anthropic", model: "claude-opus-4-6", totalTokens: 5_100_000, estimatedCostUsd: 1.8, estimatedCostUpperUsd: 1.8 }),
    row({ date: today, hour: 17, agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 14_200_000, pricedTokens: 13_400_000, estimatedCostUsd: 4.8, estimatedCostUpperUsd: 4.8 }),
    row({ date: today, hour: 17, agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 6_800_000, estimatedCostUsd: 2.3, estimatedCostUpperUsd: 2.3 }),
    row({ date: today, hour: 18, agent: "antigravity", provider: "google", model: "gemini-3-pro", totalTokens: 10_000_000, estimatedCostUsd: 3.1, estimatedCostUpperUsd: 3.1 }),
    row({ date: today, hour: 18, agent: "codex", provider: "openai", model: "gpt-5.4-codex", totalTokens: 4_140_000, estimatedCostUsd: 1.52, estimatedCostUpperUsd: 1.52 }),
    row({ date: today, hour: 20, agent: "claude", provider: "anthropic", model: "claude-opus-4-6", totalTokens: 2_400_000, estimatedCostUsd: 0.57, estimatedCostUpperUsd: 0.57 }),
  ];
  const base: MiniSnapshot = {
    rows: [
      { key: "ag/main/weekly", account: "ag", agent: "antigravity", agentName: "Antigravity", alias: "Gemini Models", window: "每周", remaining: 14, resetsAt: iso(3 * 86400000), fresh: true, fetchedAt: iso(-60000) },
      { key: "cx/main/5h", account: "cx", agent: "codex", agentName: "Codex", alias: null, window: "5 小时", remaining: 36, resetsAt: iso(134 * 60000), fresh: true, fetchedAt: iso(-60000) },
      { key: "cx/main/weekly", account: "cx", agent: "codex", agentName: "Codex", alias: null, window: "每周", remaining: 62, resetsAt: iso(90 * 3600000), fresh: true, fetchedAt: iso(-60000) },
      { key: "cu/main/weekly", account: "cu", agent: "cursor", agentName: "Cursor", alias: null, window: "每周统一额度", remaining: 99, resetsAt: iso(72 * 3600000), fresh: true, fetchedAt: iso(-60000) },
      {
        key: "wb/main/cycle",
        account: "wb",
        agent: "workbuddy",
        agentName: "WorkBuddy",
        alias: null,
        poolLabel: "个人月度包",
        window: "周期积分",
        unit: "credits",
        remaining: 88,
        remainingAmount: 1056,
        totalAmount: 1200,
        usedAmount: 144,
        resetsAt: iso(18 * 3600000),
        fresh: true,
        fetchedAt: iso(-60000),
      },
      { key: "cl/main/weekly", account: "cl", agent: "claude", agentName: "Claude Code", alias: null, window: "每周", remaining: 58, resetsAt: iso(105 * 3600000), fresh: true, fetchedAt: iso(-60000) },
    ],
    usage: {
      today,
      collectedAt: iso(-60000),
      collection: { enabled: true, collecting: false, checkedAt: iso(-60000), error: null },
      allTime,
      todayActiveAgents: 3,
      todaySessions: 12,
      daily,
      hourly,
      sources: [
        { agent: "antigravity", status: "ok", observedRecords: 48, realSampleVerified: true, errors: [], lastSuccess: iso(-60000), qualityIssues: [] } as unknown as SourceStatus,
        { agent: "codex", status: "ok", observedRecords: 31, realSampleVerified: true, errors: [], lastSuccess: iso(-60000), qualityIssues: [] } as unknown as SourceStatus,
        { agent: "claude", status: "ok", observedRecords: 19, realSampleVerified: true, errors: [], lastSuccess: iso(-60000), qualityIssues: [] } as unknown as SourceStatus,
        { agent: "cursor", status: "ok", observedRecords: 8, realSampleVerified: true, errors: [], lastSuccess: iso(-60000), qualityIssues: [] } as unknown as SourceStatus,
      ],
      recentSessions: [
        {
          key: "s-1",
          agent: "antigravity",
          title: "Helm 小窗与轻量模式重构",
          project: "helm",
          cwd: "C:/Users/demo/helm",
          models: ["gemini-3-pro"],
          start: iso(-95 * 60000),
          end: iso(-8 * 60000),
          days: [{ date: today, totalTokens: 38_400_000, inputUncached: 1_350_000, output: 245_000, cacheRead: 36_805_000, cacheWrite: null, estimatedCostUsd: 12.8, estimatedCostUpperUsd: 12.8, pricedTokens: 38_400_000 }],
        },
        {
          key: "s-2",
          agent: "codex",
          title: "Dock 原生渲染与单测",
          project: "helm",
          cwd: "C:/Users/demo/helm",
          models: ["gpt-5.4-codex"],
          start: iso(-180 * 60000),
          end: iso(-42 * 60000),
          days: [{ date: today, totalTokens: 18_240_000, inputUncached: 620_000, output: 118_000, cacheRead: 17_502_000, cacheWrite: null, estimatedCostUsd: 6.42, estimatedCostUpperUsd: 6.42, pricedTokens: 18_240_000 }],
        },
      ],
    },
    lightweightMode: true,
    pinned: false,
    dockPins: ["cx/main/5h", "cx/main/weekly"],
    drawerOpen: false,
    widgets: null,
    memoryMb: 15.6,
    theme: document.body.classList.contains("dark") ? "dark" : "light",
    mainOpen: false,
  };
  return { ...base, ...(window.__MINI_PREVIEW_FIXTURE__ ?? {}) };
}

function formatClock(at: number): string {
  const now = new Date();
  const target = new Date(at);
  const hhmm = String(target.getHours()).padStart(2, "0") + ":" + String(target.getMinutes()).padStart(2, "0");
  const sameDay = now.toDateString() === target.toDateString();
  if (sameDay) return "今天 " + hhmm;
  const days = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
  const diffDays = Math.round((at - now.getTime()) / 86400000);
  if (diffDays <= 6) return days[target.getDay()] + " " + hhmm;
  return (target.getMonth() + 1) + " 月 " + target.getDate() + " 日";
}

function formatSpan(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "即将";
  const mins = Math.max(1, Math.round(ms / 60000));
  if (mins < 60) return mins + " 分钟";
  const hrs = Math.floor(mins / 60);
  const rem = mins % 60;
  if (hrs < 24) return rem ? hrs + " 小时 " + rem + " 分" : hrs + " 小时";
  return Math.round(hrs / 24) + " 天";
}

function formatDay(at: number): string {
  const d = new Date(at);
  return (d.getMonth() + 1) + "/" + d.getDate();
}

function buildQuotaAdapter(rows: MiniQuotaRow[], measure: "remaining" | "used"): { grid: QuotaGrid; host: QuotaHost } {
  const byAccount = new Map<string, MiniQuotaRow[]>();
  for (const row of rows) {
    const bucketKey = row.account + "::" + (row.alias ?? "");
    const list = byAccount.get(bucketKey) ?? [];
    list.push(row);
    byAccount.set(bucketKey, list);
  }
  const dials: QuotaDial[] = [];
  const lanes: QuotaLane[] = [];
  const live: QuotaGridItem[] = [];
  const warned: QuotaAccount[] = [];

  for (const [, list] of byAccount) {
    const first = list[0];
    const dialWindows: QuotaHeroWindow[] = list.map(row => {
      const val = measure === "used" ? Math.max(0, 100 - row.remaining) : row.remaining;
      const at = row.resetsAt ? Date.parse(row.resetsAt) : NaN;
      return {
        label: row.window,
        state: !row.fresh ? "stale" : row.remaining <= 0 ? "out" : "ok",
        value: val,
        number: String(Math.round(val)),
        text: Math.round(val) + "%",
        time: null,
        at: Number.isFinite(at) ? at : null,
        pace: null,
        remaining: row.remaining,
      };
    });
    dials.push({
      agent: first.agent,
      account: first.account,
      name: first.agentName || AGENT_NAMES[first.agent] || first.agent,
      logo: "../assets/agents/" + first.agent + ".svg",
      sub: first.alias ?? "",
      windows: dialWindows,
    });
    for (const row of list) {
      const at = row.resetsAt ? Date.parse(row.resetsAt) : NaN;
      lanes.push({
        agent: row.agent,
        account: row.account,
        name: row.agentName || AGENT_NAMES[row.agent] || row.agent,
        logo: "../assets/agents/" + row.agent + ".svg",
        first: false,
        sub: (row.alias ? row.alias + " · " : "") + row.window,
        kind: !row.fresh ? "stale" : row.remaining <= 0 ? "out" : "window",
        at: Number.isFinite(at) ? at : undefined,
        value: Math.round(row.remaining) + "%",
      });
    }
    const low = list.some(row => row.remaining < 20);
    const fakeAccount = {
      agent: first.agent,
      id: first.account,
      alias: first.alias ?? "",
      row: { id: first.account, provider: first.agent, alias: first.alias ?? "", status: low ? "warn" : "ok" },
      quota: {
        pools: [
          {
            id: "main",
            windows: list.map(row => ({
              id: row.key,
              label: row.window,
              remainingPercent: row.remaining,
              usedPercent: Math.max(0, 100 - row.remaining),
              resetsAt: row.resetsAt ?? null,
              durationMins: row.window.includes("5") ? 300 : row.window.includes("周") ? 10080 : 43200,
              state: !row.fresh ? "stale" : row.remaining <= 0 ? "exhausted" : "ok",
              freshness: { state: row.fresh ? "fresh" : "stale" },
            })),
          },
        ],
      },
      status: { text: low ? "额度偏低" : "正常", title: low ? "额度偏低" : "正常", warn: low },
      busy: false,
      refresh: { disabled: false },
      key: first.account,
      members: [],
      lead: null,
    } as unknown as QuotaGridItem["item"];
    if (low) warned.push(fakeAccount);
    live.push({
      key: first.account,
      warn: low,
      item: fakeAccount,
      capability: { provider: first.agent, name: first.agentName || AGENT_NAMES[first.agent] || first.agent, adapters: [] } as unknown as QuotaGridItem["capability"],
      many: false,
    });
  }

  const hero: QuotaHero = {
    now: { dials, lead: null, pills: [], stats: { agents: dials.length, total: rows.length, old: rows.filter(r => !r.fresh).length } },
    next: { span: 7 * 86400000, ticks: [], ranges: [], lanes, silent: [], more: null },
    wallets: null,
    word: measure === "used" ? "已用" : "剩余",
    slide: "now",
    clock: formatClock,
    span: formatSpan,
    day: formatDay,
    short: (v: number) => String(Math.round(v)),
  };

  const prefs: QuotaPrefs = { names: {}, hidden: [], order: [], measure, range: "7d", filter: "all", slide: "now" };
  const grid: QuotaGrid = {
    caps: [],
    list: live.map(e => e.item),
    live,
    idle: [],
    hiddenCount: 0,
    shown: live,
    filtered: live,
    visibleIdle: [],
    hero,
    warned,
  };
  const model = {
    clock: formatClock,
    span: formatSpan,
    day: formatDay,
    brief: (t: string) => t,
    displayName: (_key: string, fallback: string) => fallback,
    outdated: () => false,
    isStale: (item: QuotaResource) => item.freshness?.state === "stale" || item.state === "stale",
    parts: (quota: { pools?: { id: string; windows?: QuotaResource[] }[] } | null) => ({
      percent: (quota?.pools ?? []).flatMap(pool =>
        (pool.windows ?? []).map(item => ({ pool, item, label: item.label ?? "额度" })),
      ),
      money: [],
    }),
    percentOf: (item: QuotaResource) => {
      const rem = item.remainingPercent ?? 0;
      const val = measure === "used" ? Math.max(0, 100 - rem) : rem;
      return { value: val, text: Math.round(val) + "%", word: measure === "used" ? "已用" : "剩余", unknown: false, low: rem < 20 };
    },
    gridView: () => grid,
  } as unknown as QuotaModel;

  const snapshot: QuotaSnapshot = {
    state: { accounts: [] },
    providerState: { accounts: live.map(e => e.item.row) } as unknown as QuotaSnapshot["providerState"],
    codex: [],
    example: false,
    requesting: false,
    refreshingAll: false,
    providerBatch: null,
    error: "",
    message: "",
    connecting: false,
    prefs,
    showHidden: false,
    allLanes: false,
  };

  let version = 1;
  const host = {
    version: () => version,
    gridVersion: () => version,
    get: () => snapshot,
    state: () => snapshot.state,
    providers: () => snapshot.providerState,
    codex: () => [],
    model,
    available: true,
    setPreference: (key: keyof QuotaPrefs, value: QuotaPrefs[keyof QuotaPrefs]) => {
      (prefs as unknown as Record<string, unknown>)[key] = value;
      version += 1;
      window.dispatchEvent(new Event("quota-change"));
    },
  } as unknown as QuotaHost;

  return { grid, host };
}

class MiniStore {
  private snap: MiniSnapshot | null = null;
  private version = 0;
  private refreshing = false;
  private measure: "remaining" | "used" = "remaining";
  private listeners = new Set<() => void>();
  private initialized = false;
  private widgetsHydrated = false;

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private emit() {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }

  getVersion = () => this.version;
  getSnapshot = () => this.snap;
  isRefreshing = () => this.refreshing;
  getMeasure = () => this.measure;

  setMeasure(next: "remaining" | "used") {
    if (this.measure === next) return;
    this.measure = next;
    this.syncWidgetGlobals();
    this.emit();
  }

  async init() {
    if (this.initialized) return;
    this.initialized = true;
    this.installViewBridge();
    this.installMiniWidgetStorageHook();
    await this.load();
    window.trayBridge?.onUpdate(() => {
      void this.load();
    });
  }

  private installViewBridge() {
    const viewMap: Record<string, string> = {
      quota: "show-quota",
      usage: "show-usage",
      cost: "show-cost",
      sessions: "show-sessions",
      sources: "show-connect",
      overview: "show-overview",
      settings: "show-settings",
    };
    const g = window as unknown as {
      showView?: (view: string) => void;
      agentCatalog?: { agents: Record<string, { name: string; custom?: boolean }> };
      displayValues?: { usd?: (v: number | null) => string };
    };
    g.showView = (view: string) => {
      void this.openMain(viewMap[view] ?? "show-overview");
    };
    if (!g.agentCatalog) {
      const agents: Record<string, { name: string }> = {};
      for (const [id, name] of Object.entries(AGENT_NAMES)) agents[id] = { name };
      g.agentCatalog = { agents };
    }
    if (!g.displayValues) {
      g.displayValues = {
        usd: (v: number | null) => (v === null || !Number.isFinite(v) ? "未定价" : "$" + v.toFixed(2)),
      };
    }
  }

  private installMiniWidgetStorageHook() {
    // Redirect widgetLayoutModel storage key to the dedicated mini-window key so editing
    // DIY widgets inside the mini-window never mutates the main window's home board.
    patchMiniWidgetModel(window.widgetLayoutModel);
    window.addEventListener("widget-layout-change", event => {
      if ((event as CustomEvent<{ hydrated?: boolean }>).detail?.hydrated) return;
      this.widgetsHydrated = true;
      try {
        const raw = localStorage.getItem(MINI_WIDGET_KEY);
        if (raw && window.trayBridge?.saveWidgets) {
          const parsed = JSON.parse(raw) as WidgetState;
          void window.trayBridge.saveWidgets(parsed);
        }
      } catch {
        /* Ignore storage errors in restricted environments. */
      }
    });
  }

  private syncWidgetGlobals() {
    const snap = this.snap;
    if (!snap) return;
    const usage = snap.usage;
    (window as unknown as { usageData?: unknown }).usageData = {
      rows: () => usage?.daily ?? [],
      hourly: () => usage?.hourly ?? [],
      today: () => usage?.today ?? null,
      sources: () => usage?.sources ?? [],
      collection: () =>
        usage?.collection ?? { enabled: false, collecting: false, checkedAt: null, error: null },
    };
    const sessionsHost = {
      recent: () => ({ sessions: usage?.recentSessions ?? [] }),
      labels: () => ({}),
      count: () => usage?.todaySessions ?? 0,
      wantRecent: () => {},
      readable: () => false,
      recentFailed: () => false,
      read: () => {
        void this.openMain("show-sessions");
      },
      drillDown: () => {
        void this.openMain("show-sessions");
      },
    };
    (window as unknown as { sessionsHost?: unknown }).sessionsHost = sessionsHost;
    const { host } = buildQuotaAdapter(snap.rows, this.measure);
    window.quotaHost = host;
    if (snap.widgets && window.widgetLayoutModel && !this.widgetsHydrated) {
      this.widgetsHydrated = true;
      let existing: string | null = null;
      try {
        existing = localStorage.getItem(MINI_WIDGET_KEY);
      } catch {
        /* Storage optional. */
      }
      if (!existing) {
        hydrateWidgets(snap.widgets);
      }
    }
    window.dispatchEvent(new Event("usage-data-change"));
    window.dispatchEvent(new Event("sessions-change"));
    window.dispatchEvent(new Event("quota-change"));
  }

  async load() {
    const bridge = window.trayBridge;
    let next: MiniSnapshot;
    if (bridge?.snapshot) {
      next = await bridge.snapshot();
    } else if (bridge?.rows) {
      const legacy = await bridge.rows();
      next = {
        rows: legacy.rows.map((r, idx) => ({
          ...r,
          key: r.key || r.agent + "/" + idx,
          account: r.account || r.agent,
        })),
        usage: null,
        lightweightMode: true,
        pinned: false,
        dockPins: [],
        drawerOpen: false,
        widgets: null,
        memoryMb: null,
        theme: document.body.classList.contains("dark") ? "dark" : "light",
        mainOpen: false,
      };
    } else {
      next = buildPreviewFixture();
    }
    this.snap = next;
    document.documentElement.classList.toggle("dark", next.theme === "dark");
    document.body.classList.toggle("dark", next.theme === "dark");
    this.syncWidgetGlobals();
    this.emit();
  }

  async refresh() {
    if (this.refreshing) return;
    this.refreshing = true;
    this.emit();
    try {
      if (window.trayBridge?.refresh) {
        this.snap = await window.trayBridge.refresh();
        this.syncWidgetGlobals();
      } else {
        await this.load();
      }
    } catch {
      /* Preserve prior snapshot when native refresh rejects. */
    } finally {
      this.refreshing = false;
      this.emit();
    }
  }

  async toggleDockPin(key: string) {
    if (!this.snap) return;
    const current = [...this.snap.dockPins];
    const idx = current.indexOf(key);
    let next: string[];
    if (idx >= 0) {
      next = current.filter(k => k !== key);
    } else if (current.length < 2) {
      next = [...current, key];
    } else {
      // Smooth rotation: drop oldest pin so user can always pin with a single click.
      next = [current[1], key];
    }
    this.snap = { ...this.snap, dockPins: next };
    this.emit();
    if (window.trayBridge?.setDockPins) {
      try {
        const saved = await window.trayBridge.setDockPins(next);
        if (this.snap) {
          this.snap = { ...this.snap, dockPins: saved };
          this.emit();
        }
      } catch {
        if (this.snap) {
          this.snap = { ...this.snap, dockPins: current };
          this.emit();
        }
      }
    }
  }

  async setLightweight(enabled: boolean) {
    if (!this.snap) return;
    const prev = this.snap.lightweightMode;
    this.snap = { ...this.snap, lightweightMode: enabled };
    this.emit();
    if (window.trayBridge?.setLightweight) {
      try {
        await window.trayBridge.setLightweight(enabled);
      } catch {
        if (this.snap) {
          this.snap = { ...this.snap, lightweightMode: prev };
          this.emit();
        }
      }
    }
  }

  async togglePinned() {
    if (!this.snap) return;
    const prev = this.snap.pinned;
    const next = !prev;
    this.snap = { ...this.snap, pinned: next };
    this.emit();
    if (window.trayBridge?.setPinned) {
      try {
        await window.trayBridge.setPinned(next);
      } catch {
        if (this.snap) {
          this.snap = { ...this.snap, pinned: prev };
          this.emit();
        }
      }
    }
  }

  async toggleDrawer() {
    if (!this.snap) return;
    const prev = this.snap.drawerOpen;
    const next = !prev;
    this.snap = { ...this.snap, drawerOpen: next };
    this.emit();
    if (window.trayBridge?.setDrawer) {
      try {
        await window.trayBridge.setDrawer(next);
      } catch {
        if (this.snap) {
          this.snap = { ...this.snap, drawerOpen: prev };
          this.emit();
        }
      }
    }
  }

  isNativeResize(): boolean {
    return Boolean(window.trayBridge?.nativeResize);
  }

  async reportSize(width: number, height: number, animate?: boolean) {
    if (window.trayBridge?.size) {
      await window.trayBridge.size(height, width, animate);
    }
  }

  async openMain(command?: string | null) {
    if (window.trayBridge?.open) {
      await window.trayBridge.open(command ?? null);
    }
  }

  async quit() {
    if (window.trayBridge?.quit) {
      await window.trayBridge.quit();
    } else {
      window.close();
    }
  }

  async dismiss() {
    if (window.trayBridge?.dismiss) {
      await window.trayBridge.dismiss();
    }
  }
}

export const miniStore = new MiniStore();

export function useMiniStore() {
  useSyncExternalStore(miniStore.subscribe, miniStore.getVersion);
  return {
    snapshot: miniStore.getSnapshot(),
    refreshing: miniStore.isRefreshing(),
    measure: miniStore.getMeasure(),
    store: miniStore,
  };
}
