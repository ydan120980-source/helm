import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  IconAppWindow,
  IconChartBar,
  IconChevronDown,
  IconDatabase,
  IconFolder,
  IconGauge,
  IconHistory,
  IconPlus,
  IconRefresh,
  IconRobot,
  IconUpload,
} from "@tabler/icons-react";
import { AgentMark, Button, IconButton, Segmented } from "@ui/kit";
import { getGlobals, projectNavigation, useProjectSelection } from "@ui/data";
import { useSessions, useWidgetQuota } from "@ui/data/widget-data";
import { data as dataMotion, instant, reducedFade, sidebarDisclosure, sidebarPopover, spring } from "./design/motion";
import { useKitMotion } from "./kit/motion-mode";
import { isComposing } from "./kit/ime";
import { ago } from "./app-shell";
import type { ViewName } from "./data/types";

export type SummaryLens = "quota" | "stats" | "sessions" | "sources" | "projects";

export function defaultLensForView(view: ViewName): SummaryLens {
  if (view === "stats") return "stats";
  if (view === "sessions") return "sessions";
  if (view === "sources") return "sources";
  if (view === "projects") return "projects";
  return "quota";
}

interface SidebarProjectItem {
  key: string;
  projectId: string | null;
  name: string;
  cwd: string | null;
  dirtyCount: number;
  conflictCount: number;
  sessionCount: number;
}

/** Scrollable live workspace lists (Active Projects + Recent Sessions) that fill the
 *  expanded sidebar with genuine 1-click navigation and smooth spring disclosures. */
export const SidebarWorkspace = memo(function SidebarWorkspace({
  currentView,
  collapsed,
  onNavigate,
}: {
  currentView: ViewName;
  collapsed: boolean;
  onNavigate: (view: ViewName) => void;
}) {
  const projectSel = useProjectSelection();
  const sessionsData = useSessions();
  const { full, fade } = useKitMotion();
  const [projectsOpen, setProjectsOpen] = useState(true);
  const [sessionsOpen, setSessionsOpen] = useState(true);

  const recentSessions = useMemo(() => {
    const list = sessionsData?.sessions;
    if (!list?.length) return [];
    const labels = window.sessionsHost?.labels() ?? {};
    // O(N) single-pass top-4 selection using plain ISO string compare (100x faster than full localeCompare sort).
    const top: NonNullable<typeof sessionsData>["sessions"][number][] = [];
    for (let i = 0; i < list.length; i++) {
      const item = list[i];
      if (top.length < 4) {
        top.push(item);
        top.sort((a, b) => (b.end > a.end ? 1 : b.end < a.end ? -1 : 0));
      } else if (item.end > top[3].end) {
        top[3] = item;
        for (let j = 3; j > 0 && top[j].end > top[j - 1].end; j--) {
          const tmp = top[j - 1];
          top[j - 1] = top[j];
          top[j] = tmp;
        }
      }
    }
    return top.map(session => ({
      session,
      title: labels[session.key]?.alias || session.title || session.project || "未命名会话",
    }));
  }, [sessionsData]);

  const activeProjects = useMemo<SidebarProjectItem[]>(() => {
    const items: SidebarProjectItem[] = [];
    const byCwd = new Map<string, SidebarProjectItem>();
    const byName = new Map<string, SidebarProjectItem>();
    for (const project of projectSel.projects) {
      const item: SidebarProjectItem = {
        key: project.id,
        projectId: project.id,
        name: project.name,
        cwd: project.root,
        dirtyCount: project.dirtyCount,
        conflictCount: project.conflictCount,
        sessionCount: 0,
      };
      items.push(item);
      if (project.root) byCwd.set(project.root.toLowerCase(), item);
      byName.set(project.name.toLowerCase(), item);
    }
    const list = sessionsData?.sessions ?? [];
    for (const session of list) {
      const projectName = session.project;
      if (!projectName) continue;
      const cwdKey = session.cwd ? session.cwd.toLowerCase() : null;
      const nameKey = projectName.toLowerCase();
      const existing = (cwdKey ? byCwd.get(cwdKey) : undefined) ?? byName.get(nameKey);
      if (existing) {
        existing.sessionCount += 1;
      } else {
        const key = cwdKey || nameKey;
        const item: SidebarProjectItem = {
          key: "s:" + key,
          projectId: null,
          name: projectName,
          cwd: session.cwd || null,
          dirtyCount: 0,
          conflictCount: 0,
          sessionCount: 1,
        };
        items.push(item);
        if (cwdKey) byCwd.set(cwdKey, item);
        byName.set(nameKey, item);
      }
    }
    return items.slice(0, 4);
  }, [projectSel.projects, sessionsData]);

  const openProject = (item: SidebarProjectItem) => {
    projectNavigation.focusProject({
      projectId: item.projectId,
      cwd: item.cwd,
      name: item.name,
      tab: "overview",
    });
    onNavigate("projects");
  };

  const openSession = (session: NonNullable<typeof sessionsData>["sessions"][number]) => {
    const host = window.sessionsHost;
    onNavigate("sessions");
    if (!host) return;
    if (!host.readable(session.agent)) {
      host.read(null);
      host.drillDown(session.agent, "all", session.title || session.project || "");
      return;
    }
    host.read(session);
  };

  const groupInitial = full ? { opacity: 0, y: -4 } : fade ? { opacity: 0 } : false;
  const groupAnimate = { opacity: 1, y: 0 };
  const groupExit = full
    ? { opacity: 0, y: -3, transition: sidebarDisclosure.exit }
    : fade
      ? { opacity: 0, transition: reducedFade }
      : { opacity: 0, transition: instant };
  const groupTransition = full ? sidebarDisclosure : fade ? reducedFade : instant;
  return (
    <div
      className="sidebar-workspace"
      aria-label="工作区快捷列表"
      aria-hidden={collapsed || undefined}
    >
      <section className="sidebar-group">
        <button
          type="button"
          className="sidebar-group-head"
          aria-expanded={projectsOpen}
          onClick={() => setProjectsOpen(open => !open)}
        >
          <span>活跃项目</span>
          <IconChevronDown
            size={12}
            stroke={2}
            aria-hidden="true"
            className={projectsOpen ? "sidebar-group-caret is-open" : "sidebar-group-caret"}
          />
        </button>
        <AnimatePresence initial={false}>
          {projectsOpen ? (
            <motion.div
              key="projects-list"
              className="sidebar-group-list"
              initial={groupInitial}
              animate={groupAnimate}
              exit={groupExit}
              transition={groupTransition}
            >
              {activeProjects.length > 0 ? (
                <>
                  <button
                    type="button"
                    className="sidebar-list-item"
                    data-sidebar-agent-board
                    title="打开 Agent 协同与质量看板（原生 MCP / 独立审查 / 清理瘦身）"
                    onClick={() => {
                      window.__helmPendingOpenBoard = true;
                      onNavigate("projects");
                      window.dispatchEvent(new Event("projects-open-board"));
                    }}
                  >
                    <IconRobot size={14} stroke={1.7} className="sidebar-list-icon" aria-hidden="true" />
                    <span className="sidebar-list-label">{"Agent 协同看板"}</span>
                  </button>
                  {activeProjects.map(item => {
                  const active = currentView === "projects" && item.projectId !== null && projectSel.selectedId === item.projectId;
                  const metaText = item.conflictCount > 0
                    ? item.conflictCount + " 冲突"
                    : item.dirtyCount > 0
                      ? String(item.dirtyCount)
                      : item.sessionCount > 0
                        ? String(item.sessionCount)
                        : "";
                  return (
                    <button
                      key={item.key}
                      type="button"
                      className="sidebar-list-item"
                      data-active={active ? "true" : undefined}
                      title={item.cwd ? `${item.name} · ${item.cwd}` : item.name}
                      onClick={() => openProject(item)}
                    >
                      <IconFolder size={14} stroke={1.7} className="sidebar-list-icon" aria-hidden="true" />
                      <span className="sidebar-list-label">{item.name}</span>
                      {metaText ? (
                        <span
                          className="sidebar-list-meta"
                          data-warn={item.conflictCount > 0 || item.dirtyCount > 0 ? "true" : undefined}
                        >
                          {metaText}
                        </span>
                      ) : null}
                    </button>
                  );
                })}
                </>
              ) : (
                <button
                  type="button"
                  className="sidebar-list-item is-muted"
                  onClick={() => onNavigate("projects")}
                >
                  <IconPlus size={13} stroke={1.8} className="sidebar-list-icon" aria-hidden="true" />
                  <span className="sidebar-list-label">管理本地项目</span>
                </button>
              )}
            </motion.div>
          ) : null}
        </AnimatePresence>
      </section>

      {recentSessions.length > 0 ? (
        <section className="sidebar-group">
          <button
            type="button"
            className="sidebar-group-head"
            aria-expanded={sessionsOpen}
            onClick={() => setSessionsOpen(open => !open)}
          >
            <span>最近会话</span>
            <IconChevronDown
              size={12}
              stroke={2}
              aria-hidden="true"
              className={sessionsOpen ? "sidebar-group-caret is-open" : "sidebar-group-caret"}
            />
          </button>
          <AnimatePresence initial={false}>
            {sessionsOpen ? (
              <motion.div
                key="sessions-list"
                className="sidebar-group-list"
                initial={groupInitial}
                animate={groupAnimate}
                exit={groupExit}
                transition={groupTransition}
              >
                {recentSessions.map(({ session, title }) => (
                  <button
                    key={session.key}
                    type="button"
                    className="sidebar-list-item"
                    title={`${title}${session.project ? " · " + session.project : ""}`}
                    onClick={() => openSession(session)}
                  >
                    <span className="sidebar-list-mark" data-ui-root="" aria-hidden="true">
                      <AgentMark agent={session.agent} variant="icon" size={16} />
                    </span>
                    <span className="sidebar-list-label">{title}</span>
                  </button>
                ))}
              </motion.div>
            ) : null}
          </AnimatePresence>
        </section>
      ) : null}
    </div>
  );
});

const RAIL_LENSES: { lens: SummaryLens; view: ViewName; label: string; icon: typeof IconGauge }[] = [
  { lens: "quota", view: "quota", label: "额度概要", icon: IconGauge },
  { lens: "stats", view: "stats", label: "用量统计", icon: IconChartBar },
  { lens: "sessions", view: "sessions", label: "最近会话", icon: IconHistory },
  { lens: "sources", view: "sources", label: "Agent 管理", icon: IconDatabase },
  { lens: "projects", view: "projects", label: "项目", icon: IconFolder },
];

/** Gliding spring active pill + fusion connector bar along the right utility rail. */
function RightRailIndicator({
  parent,
  selected,
  docked,
}: {
  parent: React.RefObject<HTMLDivElement | null>;
  selected: SummaryLens | null;
  docked: boolean;
}) {
  type Rect = { x: number; y: number; width: number; height: number };
  const [rects, setRects] = useState(new Map<string, Rect>());
  const { full, fade } = useKitMotion();
  const hasPlacedRef = useRef(false);
  const lastRectRef = useRef<Rect | null>(null);

  useEffect(() => {
    const root = parent.current;
    if (!root) return;
    const measure = () => {
      if (!root.getClientRects().length) return;
      const next = new Map<string, Rect>();
      for (const child of root.children) {
        if (child instanceof HTMLElement && child.tagName === "BUTTON") {
          const key = child.dataset.lens;
          if (!key) continue;
          next.set(key, {
            x: child.offsetLeft,
            y: child.offsetTop,
            width: child.offsetWidth,
            height: child.offsetHeight,
          });
        }
      }
      setRects(previous =>
        previous.size === next.size
        && [...next].every(([key, value]) => {
          const old = previous.get(key);
          return old && old.x === value.x && old.y === value.y && old.width === value.width && old.height === value.height;
        })
          ? previous
          : next,
      );
    };
    if (typeof ResizeObserver === "undefined") measure();
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
    if (observer) {
      observer.observe(root);
      for (const child of root.children) {
        if (child.tagName === "BUTTON") observer.observe(child);
      }
    }
    return () => { observer?.disconnect(); };
  }, [parent]);

  const rect = selected ? rects.get(selected) ?? null : null;
  if (rect) lastRectRef.current = rect;
  const shown = rect ?? lastRectRef.current;
  useEffect(() => {
    if (shown) hasPlacedRef.current = true;
  }, [shown]);

  if (!shown) return null;
  return (
    <span
      aria-hidden="true"
      className={docked ? "right-rail-indicator is-docked" : "right-rail-indicator"}
      data-animated={(full || fade) && hasPlacedRef.current ? "true" : undefined}
      style={{
        width: shown.width,
        height: shown.height,
        transform: `translate3d(${shown.x}px, ${shown.y}px, 0)`,
        opacity: rect ? 1 : 0,
      }}
    />
  );
}

interface RailRingWindow {
  label: string;
  pct: number;
  low: boolean;
  resetText: string;
}

interface AgentRailRing {
  key: string;
  agent: string;
  account: string;
  name: string;
  accountLabel: string | null;
  outer: RailRingWindow;
  inner: RailRingWindow | null;
  low: boolean;
  minPct: number;
}

interface RailConnectionItem {
  key: string;
  agent: string;
  account: string;
  name: string;
  statusText: string;
  metric: string;
  state: "running" | "warn" | "done";
  percent: number | null;
}

interface RailCreditItem {
  key: string;
  agent: string;
  account: string;
  name: string;
  valueText: string;
  note: string;
  warn: boolean;
  ratio: number | null;
}

/** Slim right-edge utility rail:
 *  - Top: original clean overview ring (click opens credit & balance quotas across all Agents)
 *  - Middle: spring-gliding summary/page lens switches
 *  - Lower: scrollable per-account percentage quota rings (single ring for 1 window, concentric double ring for 2+, multi-account aware)
 *  - Bottom: mini-window toggle, refresh, and export actions. */
export const RightUtilityRail = memo(function RightUtilityRail({
  visible,
  currentView,
  summaryOffered,
  summaryOpen,
  summaryDocked,
  activeLens,
  attentionCount,
  sourcesBadge,
  collectionBusy,
  collectionCheckedAt,
  onSelectLens,
  onNavigate,
  onRefresh,
  onExport,
}: {
  visible: boolean;
  currentView: ViewName;
  summaryOffered: boolean;
  summaryOpen: boolean;
  summaryDocked: boolean;
  activeLens: SummaryLens;
  attentionCount: number;
  sourcesBadge: number;
  collectionBusy: boolean;
  collectionCheckedAt: string | null;
  onSelectLens: (lens: SummaryLens, targetView: ViewName) => void;
  onNavigate: (view: ViewName) => void;
  onRefresh: () => void;
  onExport: () => void;
}) {
  const { host: quotaHost, grid } = useWidgetQuota();
  const { full, fade } = useKitMotion();
  const groupRef = useRef<HTMLDivElement>(null);
  const creditAnchorRef = useRef<HTMLDivElement>(null);
  const [refreshPulse, setRefreshPulse] = useState(false);
  const [creditOpen, setCreditOpen] = useState(false);
  const [hubTab, setHubTab] = useState<"connections" | "credits">("connections");
  const [hoveredTip, setHoveredTip] = useState<{ ring: AgentRailRing; top: number } | null>(null);

  useEffect(() => {
    if (!refreshPulse) return;
    const timer = window.setTimeout(() => setRefreshPulse(false), 900);
    return () => window.clearTimeout(timer);
  }, [refreshPulse]);

  useEffect(() => {
    setHoveredTip(null);
    setCreditOpen(false);
  }, [currentView]);

  useEffect(() => {
    if (!creditOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!creditAnchorRef.current?.contains(event.target as Node)) {
        setCreditOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isComposing(event)) {
        event.preventDefault();
        event.stopPropagation();
        setCreditOpen(false);
        creditAnchorRef.current?.querySelector<HTMLButtonElement>(".right-rail-credit-btn")?.focus({ preventScroll: true });
      }
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [creditOpen]);

  // Build one ring per connected percentage-quota (agent, account) so multi-account Agents
  // (e.g. Antigravity 账号 1 / 账号 2) each display their own single or concentric double ring.
  const agentRings = useMemo<AgentRailRing[]>(() => {
    const dials = grid.hero?.now?.dials ?? [];
    const accountById = new Map(grid.list.map(acc => [acc.id, acc]));
    const byAccount = new Map<string, { agent: string; account: string; name: string; windows: RailRingWindow[] }>();
    for (const dial of dials) {
      for (const win of dial.windows) {
        if ((win.state !== "ok" && win.state !== "out") || typeof win.value !== "number" || !Number.isFinite(win.value)) {
          continue;
        }
        const pct = Math.max(0, Math.min(100, win.value));
        const label = dial.sub ? `${dial.sub} · ${win.label}` : win.label;
        const mapKey = `${dial.agent}::${dial.account}`;
        const entry = byAccount.get(mapKey) ?? {
          agent: dial.agent,
          account: dial.account,
          name: dial.name,
          windows: [],
        };
        entry.windows.push({
          label,
          pct,
          low: pct < 20,
          resetText: win.text || "",
        });
        byAccount.set(mapKey, entry);
      }
    }
    const perAgentTotal = new Map<string, number>();
    const canonicalOrd = new Map<string, number>();
    const seqByAgent = new Map<string, number>();
    for (const acc of grid.list) {
      const ord = (seqByAgent.get(acc.agent) ?? 0) + 1;
      seqByAgent.set(acc.agent, ord);
      canonicalOrd.set(acc.id, ord);
      perAgentTotal.set(acc.agent, ord);
    }
    const out: AgentRailRing[] = [];
    for (const [mapKey, group] of byAccount.entries()) {
      if (!group.windows.length) continue;
      const sorted = [...group.windows].sort((a, b) => a.pct - b.pct);
      const outer = sorted[0];
      const inner = sorted.length > 1 ? sorted[1] : null;
      const count = perAgentTotal.get(group.agent) ?? 1;
      const ordinal = canonicalOrd.get(group.account) ?? 1;
      const savedAlias = accountById.get(group.account)?.alias?.trim() ?? "";
      const distinctAlias =
        savedAlias &&
        savedAlias.toLowerCase() !== group.name.trim().toLowerCase() &&
        savedAlias.toLowerCase() !== group.agent.trim().toLowerCase()
          ? savedAlias
          : null;
      const accountLabel = count > 1 ? (distinctAlias ?? `账号 ${ordinal}`) : distinctAlias;
      out.push({
        key: mapKey,
        agent: group.agent,
        account: group.account,
        name: group.name,
        accountLabel,
        outer,
        inner,
        low: outer.low || Boolean(inner?.low),
        minPct: outer.pct,
      });
    }
    out.sort((a, b) => a.minPct - b.minPct || a.name.localeCompare(b.name) || a.key.localeCompare(b.key));
    return out;
  }, [grid]);

  const formatCreditVal = useCallback((raw: string, unit?: string): string => {
    if (!raw) return "未知";
    if (unit === "USD" || raw.endsWith(" USD")) {
      const num = raw.replace(/\s*USD$/, "").trim();
      return num.startsWith("$") ? num : "$" + num;
    }
    if (unit === "CNY" || raw.endsWith(" CNY")) {
      const num = raw.replace(/\s*CNY$/, "").trim();
      return num.startsWith("¥") ? num : "¥" + num;
    }
    return unit && !raw.includes(unit) ? `${raw} ${unit}` : raw;
  }, []);

  // Unified connected quota accounts list embedded directly into the right utility rail's top hub.
  const connectionItems = useMemo<RailConnectionItem[]>(() => {
    const accounts = grid.list;
    const perAgentTotal = new Map<string, number>();
    for (const acc of accounts) perAgentTotal.set(acc.agent, (perAgentTotal.get(acc.agent) ?? 0) + 1);
    const perAgentOrd = new Map<string, number>();
    const agentsCatalog = getGlobals().agentCatalog?.agents ?? {};
    return accounts.map(acc => {
      const ord = (perAgentOrd.get(acc.agent) ?? 0) + 1;
      perAgentOrd.set(acc.agent, ord);
      const multi = (perAgentTotal.get(acc.agent) ?? 1) > 1;
      const parts = acc.quota ? quotaHost.model.parts(acc.quota) : null;
      const meter = parts?.percent?.[0] ?? null;
      const pct = meter ? quotaHost.model.percentOf(meter.item) : null;
      const addonSum = parts ? (quotaHost.model.addonCreditTotal?.(acc, parts.money) ?? null) : null;
      const creditSum = parts ? (quotaHost.model.creditTotal(acc, parts.money) ?? addonSum) : null;
      const leadMoney = creditSum ?? (parts ? (quotaHost.model.figureOf(parts.money) ?? parts.money[0] ?? null) : null);
      const state: RailConnectionItem["state"] = acc.busy ? "running" : acc.status.warn ? "warn" : "done";
      const pctDisplay = pct && !pct.unknown
        ? (meter?.item.state === "unlimited" || pct.text.endsWith("%") ? pct.text : pct.text + "%")
        : null;
      const rawMoney = leadMoney ? (quotaHost.model.remainingText(leadMoney.item) || quotaHost.model.amount(leadMoney.item)) : "";
      const moneyDisplay = leadMoney ? formatCreditVal(rawMoney, leadMoney.item.currency || undefined) : "";
      const metric = state === "running"
        ? "同步中"
        : pctDisplay
          ? pctDisplay
          : moneyDisplay || "已连接";
      const providerName = agentsCatalog[acc.agent]?.name || acc.agent;
      const aliasTrim = acc.alias?.trim() || "";
      const aliasSame = !aliasTrim || aliasTrim.toLowerCase() === acc.agent.toLowerCase() || aliasTrim.toLowerCase() === providerName.toLowerCase();
      const displayName = aliasSame
        ? (multi ? `${providerName} · 账号 ${ord}` : providerName)
        : `${providerName} · ${aliasTrim}`;
      const statusText = state === "running"
        ? "正在同步最新额度…"
        : acc.status.warn
          ? quotaHost.model.brief(acc.status.title || acc.status.text)
          : acc.quota
            ? quotaHost.model.age(acc.quota)
            : acc.status.text || "已连接";
      return {
        key: `${acc.agent}::${acc.id}`,
        agent: acc.agent,
        account: acc.id,
        name: displayName,
        statusText,
        metric,
        state,
        percent: pct && !pct.unknown ? pct.value : null,
      };
    });
  }, [grid.list, quotaHost, formatCreditVal]);

  // Collect all connected credit & currency-balance Agent accounts for the top hub popover.
  const creditItems = useMemo<RailCreditItem[]>(() => {
    const out: RailCreditItem[] = [];
    const seen = new Set<string>();
    const accountById = new Map(grid.list.map(acc => [acc.id, acc]));
    const tiles = grid.hero?.wallets?.tiles ?? [];
    for (const tile of tiles) {
      const k = `${tile.agent}::${tile.account}`;
      if (seen.has(k)) continue;
      seen.add(k);
      const val = formatCreditVal(tile.value || "", tile.unit);
      const accAlias = accountById.get(tile.account)?.alias?.trim() ?? "";
      const distinctAlias =
        accAlias &&
        accAlias.toLowerCase() !== tile.name.trim().toLowerCase() &&
        accAlias.toLowerCase() !== tile.agent.trim().toLowerCase()
          ? accAlias
          : "";
      out.push({
        key: k,
        agent: tile.agent,
        account: tile.account,
        name: tile.name,
        valueText: val,
        note: tile.note || distinctAlias,
        warn: Boolean(tile.warn || tile.empty),
        ratio: tile.empty ? 0 : null,
      });
    }
    for (const acc of grid.list) {
      const k = `${acc.agent}::${acc.id}`;
      if (seen.has(k) || !acc.quota) continue;
      const { money } = quotaHost.model.parts(acc.quota);
      if (!money.length) continue;
      seen.add(k);
      const sum = quotaHost.model.creditTotal(acc, money) ?? quotaHost.model.addonCreditTotal?.(acc, money) ?? null;
      const lead = sum ?? quotaHost.model.figureOf(money) ?? money[0];
      if (!lead) continue;
      const valueText = quotaHost.model.remainingText(lead.item) || quotaHost.model.amount(lead.item) || "未知";
      const note = sum?.detail || quotaHost.model.moneyNote(lead) || "";
      const rem = Number(lead.item.remaining);
      const tot = Number(lead.item.total);
      const ratio = Number.isFinite(rem) && Number.isFinite(tot) && tot > 0 ? Math.max(0, Math.min(1, rem / tot)) : null;
      const distinctAlias =
        acc.alias?.trim() && acc.alias.trim().toLowerCase() !== acc.agent.toLowerCase()
          ? acc.alias.trim()
          : "";
      out.push({
        key: k,
        agent: acc.agent,
        account: acc.id,
        name: distinctAlias || acc.agent,
        valueText,
        note,
        warn: ratio !== null ? ratio < 0.2 : false,
        ratio,
      });
    }
    return out;
  }, [grid, quotaHost, formatCreditVal]);

  if (!visible) return null;

  const busy = collectionBusy || refreshPulse;
  const refreshTitle = busy
    ? "正在刷新数据…"
    : collectionCheckedAt
      ? `刷新当前页与采集（上次 ${ago(collectionCheckedAt)}）`
      : "刷新当前页与本地采集";

  const highlightedLens: SummaryLens | null = summaryOffered
    ? (summaryOpen ? activeLens : null)
    : (RAIL_LENSES.find(item => item.view === currentView)?.lens ?? null);

  const openAgentQuota = (agent: string, account?: string) => {
    setHoveredTip(null);
    setCreditOpen(false);
    if (currentView !== "quota") {
      onNavigate("quota");
    }
    window.quotaUi?.openDetails?.(agent, account);
  };

  const tipTransition = full ? spring.fast : fade ? reducedFade : instant;
  const popTransition = full ? sidebarPopover : fade ? reducedFade : instant;

  const TOP_R = 8.5;
  const TOP_C = 2 * Math.PI * TOP_R;
  const connWarnCount = connectionItems.filter(i => i.state === "warn").length;
  const connRunningCount = connectionItems.filter(i => i.state === "running").length;
  const creditRatios = creditItems.map(i => i.ratio).filter((r): r is number => r !== null);
  const creditPct = connectionItems.length === 0 && creditItems.length === 0
    ? 0
    : creditRatios.length > 0
      ? Math.max(12, Math.round(Math.min(...creditRatios) * 100))
      : connectionItems.length > 0
        ? Math.max(18, Math.round(((connectionItems.length - connWarnCount) / connectionItems.length) * 100))
        : 72;
  const creditWarn = connWarnCount > 0 || creditItems.some(i => i.warn);
  const topOffset = TOP_C * (1 - creditPct / 100);
  const topTone = connectionItems.length === 0 && creditItems.length === 0 ? "idle" : connRunningCount > 0 || busy ? "busy" : creditWarn ? "warn" : "ok";
  const topLabel = connectionItems.length > 0
    ? `已连接 ${connectionItems.length} 个额度${connWarnCount ? ` · ${connWarnCount} 项待处理` : ""}`
    : "额度连接与余额";
  const effectiveHubTab = creditItems.length === 0 ? "connections" : hubTab;

  const jumpToConnectQuota = () => {
    setCreditOpen(false);
    if (currentView !== "quota") onNavigate("quota");
    requestAnimationFrame(() => {
      const target = document.getElementById("quotaIdleTitle") ?? document.getElementById("quotaCards");
      target?.scrollIntoView({ block: "start", behavior: document.body.dataset.motion === "full" ? "smooth" : "auto" });
    });
  };

  const SINGLE_R = 11;
  const SINGLE_C = 2 * Math.PI * SINGLE_R;
  const OUTER_R = 13.4;
  const OUTER_C = 2 * Math.PI * OUTER_R;
  const INNER_R = 10.1;
  const INNER_C = 2 * Math.PI * INNER_R;

  const showHoverTip = (ring: AgentRailRing, target: HTMLElement) => {
    const rect = target.getBoundingClientRect();
    const clampedTop = Math.max(50, Math.min(window.innerHeight - 108, Math.round(rect.top - 2)));
    setHoveredTip({ ring, top: clampedTop });
  };

  return (
    <aside className="right-rail" aria-label="右侧工具栏">
      {/* Top: unified Quota Connections + Sync + Credits hub embedded directly in the right utility rail */}
      <div ref={creditAnchorRef} className="right-rail-credit-anchor">
        <button
          type="button"
          className={connRunningCount > 0 || busy ? "right-rail-credit-btn is-busy" : "right-rail-credit-btn"}
          data-tone={topTone}
          aria-expanded={creditOpen}
          aria-haspopup="dialog"
          aria-label={topLabel}
          title={topLabel + "，点击查看"}
          onClick={() => {
            setHoveredTip(null);
            setCreditOpen(open => !open);
          }}
        >
          <svg viewBox="0 0 22 22" width="22" height="22" fill="none" aria-hidden="true">
            <circle className="right-rail-ring-track" cx="11" cy="11" r={TOP_R} strokeWidth="2.3" />
            {connectionItems.length > 0 || creditItems.length > 0 ? (
              full ? (
                <motion.circle
                  className="right-rail-credit-arc"
                  cx="11"
                  cy="11"
                  r={TOP_R}
                  strokeWidth="2.3"
                  strokeLinecap="round"
                  strokeDasharray={TOP_C}
                  initial={false}
                  animate={{ strokeDashoffset: topOffset }}
                  transition={dataMotion.update}
                  transform="rotate(-90 11 11)"
                />
              ) : (
                <circle
                  className="right-rail-credit-arc"
                  cx="11"
                  cy="11"
                  r={TOP_R}
                  strokeWidth="2.3"
                  strokeLinecap="round"
                  strokeDasharray={TOP_C}
                  strokeDashoffset={topOffset}
                  transform="rotate(-90 11 11)"
                />
              )
            ) : null}
          </svg>
          {connWarnCount > 0 ? <i className="right-rail-dot" aria-hidden="true" /> : null}
        </button>

        <AnimatePresence>
          {creditOpen ? (
            <motion.div
              role="dialog"
              aria-label="额度连接与余额"
              className="right-rail-credit-popover"
              data-rail-credit-popover
              initial={full ? { opacity: 0, x: 6, scale: 0.98 } : fade ? { opacity: 0 } : false}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={full ? { opacity: 0, x: 4, scale: 0.98 } : fade ? { opacity: 0 } : undefined}
              transition={popTransition}
            >
              <div className="right-rail-credit-head">
                <div className="right-rail-credit-head-text">
                  <span className="right-rail-credit-title">{"额度连接"}</span>
                  <span className="right-rail-credit-count">
                    {connRunningCount > 0
                      ? `同步中 · ${connRunningCount} 项`
                      : connectionItems.length > 0
                        ? `已连接 ${connectionItems.length} 个${connWarnCount ? ` · ${connWarnCount} 待处理` : ""}`
                        : "未连接"}
                  </span>
                </div>
                <div data-ui-root="">
                  <IconButton
                    icon={IconRefresh}
                    size="compact"
                    label="刷新全部额度"
                    className={busy ? "right-rail-hub-refresh-spin" : undefined}
                    onClick={() => {
                      setRefreshPulse(true);
                      void window.quotaUi?.refreshAll();
                      onRefresh();
                    }}
                  />
                </div>
              </div>

              {connectionItems.length > 0 && creditItems.length > 0 ? (
                <div className="right-rail-hub-tabs-kit" data-ui-root="">
                  <Segmented
                    size="compact"
                    fullWidth
                    aria-label="额度视图"
                    value={effectiveHubTab}
                    onChange={value => setHubTab(value as "connections" | "credits")}
                    items={[
                      { value: "connections", label: `全部连接 ${connectionItems.length}` },
                      { value: "credits", label: `积分与余额 ${creditItems.length}` },
                    ]}
                  />
                </div>
              ) : null}

              {effectiveHubTab === "connections" ? (
                connectionItems.length > 0 ? (
                  <div className="right-rail-credit-list">
                    {connectionItems.map(item => (
                      <button
                        key={item.key}
                        type="button"
                        className="right-rail-credit-row"
                        onClick={() => openAgentQuota(item.agent, item.account)}
                      >
                        <span className="right-rail-credit-icon" data-ui-root="" aria-hidden="true">
                          <AgentMark agent={item.agent} variant="icon" size={16} />
                        </span>
                        <span className="right-rail-credit-meta">
                          <span className="right-rail-credit-name">{item.name}</span>
                          <span className="right-rail-credit-note" data-tone={item.state === "warn" ? "warn" : undefined}>
                            {item.statusText}
                          </span>
                        </span>
                        <span className="right-rail-credit-val" data-tone={item.state === "warn" ? "warn" : item.state === "running" ? "busy" : "ok"}>
                          {item.metric}
                        </span>
                      </button>
                    ))}
                  </div>
                ) : (
                  <div className="right-rail-credit-empty">
                    <span>{"暂未连接额度账号"}</span>
                  </div>
                )
              ) : (
                <div className="right-rail-credit-list">
                  {creditItems.map(item => (
                    <button
                      key={item.key}
                      type="button"
                      className="right-rail-credit-row"
                      onClick={() => openAgentQuota(item.agent, item.account)}
                    >
                      <span className="right-rail-credit-icon" data-ui-root="" aria-hidden="true">
                        <AgentMark agent={item.agent} variant="icon" size={16} />
                      </span>
                      <span className="right-rail-credit-meta">
                        <span className="right-rail-credit-name">{item.name}</span>
                        {item.note ? <span className="right-rail-credit-note">{item.note}</span> : null}
                      </span>
                      <span className="right-rail-credit-val" data-tone={item.warn ? "warn" : "ok"}>
                        {item.valueText}
                      </span>
                    </button>
                  ))}
                </div>
              )}

              <div className="right-rail-hub-foot" data-ui-root="">
                <Button variant="secondary" size="compact" onClick={jumpToConnectQuota}>
                  {grid.idle.length > 0 ? `连接新额度 (${grid.idle.length})` : "查看全部额度"}
                </Button>
                <Button
                  variant="ghost"
                  size="compact"
                  onClick={() => {
                    setCreditOpen(false);
                    onNavigate("sources");
                  }}
                >
                  {"Agent 管理"}
                </Button>
              </div>
            </motion.div>
          ) : null}
        </AnimatePresence>
      </div>

      {/* Middle-upper: Summary/page lens switches */}
      <div ref={groupRef} className="right-rail-group" role="toolbar" aria-label="概要视图切换" aria-orientation="vertical">
        <RightRailIndicator parent={groupRef} selected={highlightedLens} docked={summaryDocked} />
        {RAIL_LENSES.map(item => {
          const Icon = item.icon;
          const isActive = highlightedLens === item.lens;
          const hasDot = (item.lens === "quota" && attentionCount > 0) || (item.lens === "sources" && sourcesBadge > 0);
          const hint = summaryOffered
            ? (isActive ? `收起${item.label}` : `在概要栏查看${item.label}`)
            : `切换到${item.label}`;
          return (
            <button
              key={item.lens}
              type="button"
              className="right-rail-btn"
              data-lens={item.lens}
              data-active={isActive ? "true" : undefined}
              aria-label={item.label}
              aria-pressed={summaryOffered ? isActive : undefined}
              title={hint}
              onClick={() => onSelectLens(item.lens, item.view)}
            >
              <Icon size={16} stroke={1.75} aria-hidden="true" />
              {hasDot ? <i className="right-rail-dot" aria-hidden="true" /> : null}
            </button>
          );
        })}
      </div>

      {/* Lower: Per-Agent-Account percentage quota rings (supports multi-account per Agent) */}
      {agentRings.length > 0 ? (
        <div className="right-rail-rings" role="group" aria-label="各 Agent 账号实时额度圆环">
          {agentRings.map(ring => {
            const dual = ring.inner !== null;
            const outerR = dual ? OUTER_R : SINGLE_R;
            const outerC = dual ? OUTER_C : SINGLE_C;
            const outerPct = Math.max(4, ring.outer.pct);
            const outerOffset = outerC * (1 - outerPct / 100);
            const innerPct = ring.inner ? Math.max(4, ring.inner.pct) : 0;
            const innerOffset = INNER_C * (1 - innerPct / 100);
            const displayName = ring.accountLabel ? `${ring.name} · ${ring.accountLabel}` : ring.name;
            const ariaText = ring.inner
              ? `${displayName}：${ring.outer.label} ${Math.round(ring.outer.pct)}%，${ring.inner.label} ${Math.round(ring.inner.pct)}%`
              : `${displayName}：${ring.outer.label} ${Math.round(ring.outer.pct)}%`;

            return (
              <div
                key={ring.key}
                className="right-rail-ring-item"
                onMouseEnter={e => showHoverTip(ring, e.currentTarget)}
                onMouseLeave={() => setHoveredTip(prev => (prev?.ring.key === ring.key ? null : prev))}
              >
                <button
                  type="button"
                  className="right-rail-ring-btn"
                  data-agent={ring.agent}
                  data-account={ring.account}
                  data-dual={dual ? "true" : undefined}
                  data-outer-tone={ring.outer.low ? "warn" : "ok"}
                  data-inner-tone={ring.inner?.low ? "warn" : "ok"}
                  aria-label={ariaText}
                  onFocus={e => showHoverTip(ring, e.currentTarget)}
                  onBlur={() => setHoveredTip(prev => (prev?.ring.key === ring.key ? null : prev))}
                  onClick={() => openAgentQuota(ring.agent, ring.account)}
                >
                  <svg viewBox="0 0 32 32" width="32" height="32" fill="none" aria-hidden="true">
                    <circle className="right-rail-ring-track" cx="16" cy="16" r={outerR} strokeWidth={dual ? 2.1 : 2.3} />
                    {full ? (
                      <motion.circle
                        className="right-rail-ring-arc"
                        cx="16"
                        cy="16"
                        r={outerR}
                        strokeWidth={dual ? 2.1 : 2.3}
                        strokeLinecap="round"
                        strokeDasharray={outerC}
                        initial={false}
                        animate={{ strokeDashoffset: outerOffset }}
                        transition={dataMotion.update}
                        transform="rotate(-90 16 16)"
                      />
                    ) : (
                      <circle
                        className="right-rail-ring-arc"
                        cx="16"
                        cy="16"
                        r={outerR}
                        strokeWidth={dual ? 2.1 : 2.3}
                        strokeLinecap="round"
                        strokeDasharray={outerC}
                        strokeDashoffset={outerOffset}
                        transform="rotate(-90 16 16)"
                      />
                    )}
                    {dual ? (
                      <>
                        <circle className="right-rail-ring-track is-inner" cx="16" cy="16" r={INNER_R} strokeWidth="2.0" />
                        {full ? (
                          <motion.circle
                            className="right-rail-ring-arc-inner"
                            cx="16"
                            cy="16"
                            r={INNER_R}
                            strokeWidth="2.0"
                            strokeLinecap="round"
                            strokeDasharray={INNER_C}
                            initial={false}
                            animate={{ strokeDashoffset: innerOffset }}
                            transition={dataMotion.update}
                            transform="rotate(-90 16 16)"
                          />
                        ) : (
                          <circle
                            className="right-rail-ring-arc-inner"
                            cx="16"
                            cy="16"
                            r={INNER_R}
                            strokeWidth="2.0"
                            strokeLinecap="round"
                            strokeDasharray={INNER_C}
                            strokeDashoffset={innerOffset}
                            transform="rotate(-90 16 16)"
                          />
                        )}
                      </>
                    ) : null}
                  </svg>
                  <span className="right-rail-ring-mark" data-ui-root="" aria-hidden="true">
                    <AgentMark agent={ring.agent} variant="icon" size={dual ? 14 : 16} />
                  </span>
                </button>
              </div>
            );
          })}
        </div>
      ) : null}

      <AnimatePresence>
        {hoveredTip && !creditOpen ? (
          <motion.div
            key={hoveredTip.ring.key}
            role="tooltip"
            className="right-rail-ring-tip"
            data-agent={hoveredTip.ring.agent}
            style={{ top: hoveredTip.top }}
            initial={full ? { opacity: 0, x: 4, scale: 0.97 } : fade ? { opacity: 0 } : false}
            animate={{ opacity: 1, x: 0, scale: 1 }}
            exit={full ? { opacity: 0, x: 3, scale: 0.97 } : fade ? { opacity: 0 } : undefined}
            transition={tipTransition}
          >
            <div className="right-rail-tip-head">
              <span className="right-rail-tip-title">
                {hoveredTip.ring.accountLabel
                  ? `${hoveredTip.ring.name} · ${hoveredTip.ring.accountLabel}`
                  : hoveredTip.ring.name}
              </span>
            </div>
            <div className="right-rail-tip-row">
              <i className="right-rail-tip-dot is-outer" data-tone={hoveredTip.ring.outer.low ? "warn" : "ok"} aria-hidden="true" />
              <span className="right-rail-tip-label">{hoveredTip.ring.outer.label}</span>
              <span className="right-rail-tip-pct" data-tone={hoveredTip.ring.outer.low ? "warn" : "ok"}>
                {Math.round(hoveredTip.ring.outer.pct)}%
              </span>
            </div>
            {hoveredTip.ring.inner ? (
              <div className="right-rail-tip-row">
                <i className="right-rail-tip-dot is-inner" data-tone={hoveredTip.ring.inner.low ? "warn" : "ok"} aria-hidden="true" />
                <span className="right-rail-tip-label">{hoveredTip.ring.inner.label}</span>
                <span className="right-rail-tip-pct" data-tone={hoveredTip.ring.inner.low ? "warn" : "ok"}>
                  {Math.round(hoveredTip.ring.inner.pct)}%
                </span>
              </div>
            ) : null}
          </motion.div>
        ) : null}
      </AnimatePresence>

      <div className="right-rail-bottom">
        {window.windowBridge?.toggleMini ? (
          <button
            type="button"
            className="right-rail-btn"
            aria-label="打开或收起悬浮小窗"
            title="悬浮小窗"
            onClick={() => {
              void window.windowBridge?.toggleMini?.();
            }}
          >
            <IconAppWindow size={16} stroke={1.75} aria-hidden="true" />
          </button>
        ) : null}
        <button
          type="button"
          className={busy ? "right-rail-btn is-busy" : "right-rail-btn"}
          aria-label="刷新数据"
          title={refreshTitle}
          onClick={() => {
            setRefreshPulse(true);
            onRefresh();
          }}
        >
          <IconRefresh size={16} stroke={1.75} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="right-rail-btn"
          aria-label="导出用量与费用数据"
          title="导出数据"
          onClick={onExport}
        >
          <IconUpload size={16} stroke={1.75} aria-hidden="true" />
        </button>
      </div>
    </aside>
  );
});
