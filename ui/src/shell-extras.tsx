import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { flushSync } from "react-dom";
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
  IconUpload,
} from "@tabler/icons-react";
import { AgentMark } from "@ui/kit";
import { projectNavigation, useProjectSelection } from "@ui/data";
import { useSessions, useWidgetQuota } from "@ui/data/widget-data";
import { data as dataMotion, instant, railIndicator, reducedFade, sidebarDisclosure, spring } from "./design/motion";
import { useKitMotion } from "./kit/motion-mode";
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
export function SidebarWorkspace({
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
    return [...list]
      .sort((a, b) => b.end.localeCompare(a.end))
      .slice(0, 4)
      .map(session => ({
        session,
        title: labels[session.key]?.alias || session.title || session.project || "未命名会话",
      }));
  }, [sessionsData]);

  const activeProjects = useMemo<SidebarProjectItem[]>(() => {
    const byKey = new Map<string, SidebarProjectItem>();
    for (const project of projectSel.projects) {
      const k = (project.root || project.id).toLowerCase();
      byKey.set(k, {
        key: project.id,
        projectId: project.id,
        name: project.name,
        cwd: project.root,
        dirtyCount: project.dirtyCount,
        conflictCount: project.conflictCount,
        sessionCount: 0,
      });
    }
    const list = sessionsData?.sessions ?? [];
    for (const session of list) {
      const projectName = session.project;
      if (!projectName) continue;
      const cwdKey = (session.cwd || projectName).toLowerCase();
      const existing = [...byKey.values()].find(item =>
        (item.cwd && session.cwd && item.cwd.toLowerCase() === cwdKey)
        || item.name.toLowerCase() === projectName.toLowerCase(),
      );
      if (existing) {
        existing.sessionCount += 1;
      } else {
        byKey.set(cwdKey, {
          key: "s:" + cwdKey,
          projectId: null,
          name: projectName,
          cwd: session.cwd || null,
          dirtyCount: 0,
          conflictCount: 0,
          sessionCount: 1,
        });
      }
    }
    return [...byKey.values()].slice(0, 4);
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

  const groupInitial = full ? { height: 0, opacity: 0 } : fade ? { opacity: 0 } : false;
  const groupAnimate = full ? { height: "auto", opacity: 1 } : { opacity: 1 };
  const groupExit = full
    ? { height: 0, opacity: 0, transition: sidebarDisclosure.exit }
    : fade
      ? { opacity: 0, transition: reducedFade }
      : { opacity: 0, transition: instant };
  const groupTransition = full ? sidebarDisclosure : fade ? reducedFade : instant;
  const workspaceExit = full
    ? { opacity: 0, transition: railIndicator.exit }
    : fade
      ? { opacity: 0, transition: reducedFade }
      : { opacity: 0, transition: instant };

  return (
    <AnimatePresence initial={false}>
      {!collapsed ? (
        <motion.div
          key="sidebar-workspace"
          className="sidebar-workspace"
          aria-label="工作区快捷列表"
          initial={full || fade ? { opacity: 0 } : false}
          animate={{ opacity: 1 }}
          exit={workspaceExit}
          transition={full ? railIndicator : fade ? reducedFade : instant}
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
                activeProjects.map(item => {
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
                })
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
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}

const RAIL_LENSES: { lens: SummaryLens; view: ViewName; label: string; icon: typeof IconGauge }[] = [
  { lens: "quota", view: "quota", label: "额度概要", icon: IconGauge },
  { lens: "stats", view: "stats", label: "统计脉冲", icon: IconChartBar },
  { lens: "sessions", view: "sessions", label: "最近会话", icon: IconHistory },
  { lens: "sources", view: "sources", label: "Agent 来源", icon: IconDatabase },
  { lens: "projects", view: "projects", label: "项目工作树", icon: IconFolder },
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
      flushSync(() => setRects(previous =>
        previous.size === next.size
        && [...next].every(([key, value]) => {
          const old = previous.get(key);
          return old && old.x === value.x && old.y === value.y && old.width === value.width && old.height === value.height;
        })
          ? previous
          : next,
      ));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    for (const child of root.children) {
      if (child.tagName === "BUTTON") observer.observe(child);
    }
    return () => observer.disconnect();
  }, [parent]);

  const rect = selected ? rects.get(selected) : null;
  const indicatorTransition = full ? railIndicator : fade ? reducedFade : instant;

  return (
    <AnimatePresence initial={false}>
      {rect ? (
        <motion.span
          key="rail-indicator"
          aria-hidden="true"
          className={docked ? "right-rail-indicator is-docked" : "right-rail-indicator"}
          initial={full ? { x: rect.x, y: rect.y, opacity: 0, scale: 0.9 } : fade ? { x: rect.x, y: rect.y, opacity: 0 } : false}
          style={{ width: rect.width, height: rect.height }}
          animate={{ x: rect.x, y: rect.y, opacity: 1, scale: 1 }}
          exit={full ? { opacity: 0, scale: 0.92, transition: railIndicator.exit } : fade ? { opacity: 0, transition: reducedFade } : { opacity: 0, transition: instant }}
          transition={indicatorTransition}
        />
      ) : null}
    </AnimatePresence>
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
  outer: RailRingWindow;
  inner: RailRingWindow | null;
  low: boolean;
  minPct: number;
}

/** Slim right-edge utility rail: individual single/double quota rings per percentage-quota Agent at top,
 *  spring-gliding summary lens dock in the middle, and quick mini-window / refresh / export actions at bottom. */
export function RightUtilityRail({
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
  const { grid } = useWidgetQuota();
  const { full, fade } = useKitMotion();
  const groupRef = useRef<HTMLDivElement>(null);
  const [refreshPulse, setRefreshPulse] = useState(false);
  const [hoveredRing, setHoveredRing] = useState<string | null>(null);

  useEffect(() => {
    if (!refreshPulse) return;
    const timer = window.setTimeout(() => setRefreshPulse(false), 900);
    return () => window.clearTimeout(timer);
  }, [refreshPulse]);

  useEffect(() => {
    setHoveredRing(null);
  }, [currentView]);

  // Build one ring per connected percentage-quota Agent (credits & currency-balance providers are excluded).
  // Single percentage window -> single ring; 2+ percentage windows -> concentric double ring (outer = tightest, inner = secondary).
  const agentRings = useMemo<AgentRailRing[]>(() => {
    const dials = grid.hero?.now?.dials ?? [];
    const byAgent = new Map<string, { agent: string; account: string; name: string; windows: RailRingWindow[] }>();
    for (const dial of dials) {
      for (const win of dial.windows) {
        if ((win.state !== "ok" && win.state !== "out") || typeof win.value !== "number" || !Number.isFinite(win.value)) {
          continue;
        }
        const pct = Math.max(0, Math.min(100, win.value));
        const label = dial.sub ? `${dial.sub} · ${win.label}` : win.label;
        const entry = byAgent.get(dial.agent) ?? {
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
        byAgent.set(dial.agent, entry);
      }
    }
    const out: AgentRailRing[] = [];
    for (const group of byAgent.values()) {
      if (!group.windows.length) continue;
      const sorted = [...group.windows].sort((a, b) => a.pct - b.pct);
      const outer = sorted[0];
      const inner = sorted.length > 1 ? sorted[1] : null;
      out.push({
        key: group.agent,
        agent: group.agent,
        account: group.account,
        name: group.name,
        outer,
        inner,
        low: outer.low || Boolean(inner?.low),
        minPct: outer.pct,
      });
    }
    out.sort((a, b) => a.minPct - b.minPct || a.name.localeCompare(b.name));
    return out;
  }, [grid]);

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

  const openAgentQuota = (ring: AgentRailRing) => {
    setHoveredRing(null);
    if (currentView !== "quota") {
      onNavigate("quota");
    }
    window.quotaUi?.openDetails?.(ring.agent, ring.account);
  };

  const tipTransition = full ? spring.fast : fade ? reducedFade : instant;

  const SINGLE_R = 11;
  const SINGLE_C = 2 * Math.PI * SINGLE_R;
  const OUTER_R = 13.4;
  const OUTER_C = 2 * Math.PI * OUTER_R;
  const INNER_R = 10.1;
  const INNER_C = 2 * Math.PI * INNER_R;

  return (
    <aside className="right-rail" aria-label="右侧工具栏">
      {agentRings.length > 0 ? (
        <>
          <div className="right-rail-rings" role="group" aria-label="各 Agent 实时额度圆环">
            {agentRings.map(ring => {
              const dual = ring.inner !== null;
              const outerR = dual ? OUTER_R : SINGLE_R;
              const outerC = dual ? OUTER_C : SINGLE_C;
              const outerPct = Math.max(4, ring.outer.pct);
              const outerOffset = outerC * (1 - outerPct / 100);
              const innerPct = ring.inner ? Math.max(4, ring.inner.pct) : 0;
              const innerOffset = INNER_C * (1 - innerPct / 100);
              const isHover = hoveredRing === ring.key;
              const ariaText = ring.inner
                ? `${ring.name}：${ring.outer.label} ${Math.round(ring.outer.pct)}%，${ring.inner.label} ${Math.round(ring.inner.pct)}%`
                : `${ring.name}：${ring.outer.label} ${Math.round(ring.outer.pct)}%`;

              return (
                <div
                  key={ring.key}
                  className="right-rail-ring-item"
                  onMouseEnter={() => setHoveredRing(ring.key)}
                  onMouseLeave={() => setHoveredRing(prev => (prev === ring.key ? null : prev))}
                >
                  <button
                    type="button"
                    className="right-rail-ring-btn"
                    data-agent={ring.agent}
                    data-dual={dual ? "true" : undefined}
                    data-outer-tone={ring.outer.low ? "warn" : "ok"}
                    data-inner-tone={ring.inner?.low ? "warn" : "ok"}
                    aria-label={ariaText}
                    onFocus={() => setHoveredRing(ring.key)}
                    onBlur={() => setHoveredRing(prev => (prev === ring.key ? null : prev))}
                    onClick={() => openAgentQuota(ring)}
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
                      <AgentMark agent={ring.agent} variant="icon" size={dual ? 12 : 14} />
                    </span>
                  </button>

                  <AnimatePresence>
                    {isHover ? (
                      <motion.div
                        role="tooltip"
                        className="right-rail-ring-tip"
                        data-agent={ring.agent}
                        initial={full ? { opacity: 0, x: 4, scale: 0.97 } : fade ? { opacity: 0 } : false}
                        animate={{ opacity: 1, x: 0, scale: 1 }}
                        exit={full ? { opacity: 0, x: 3, scale: 0.97 } : fade ? { opacity: 0 } : undefined}
                        transition={tipTransition}
                      >
                        <div className="right-rail-tip-head">
                          <span className="right-rail-tip-title">{ring.name}</span>
                        </div>
                        <div className="right-rail-tip-row">
                          <i className="right-rail-tip-dot is-outer" data-tone={ring.outer.low ? "warn" : "ok"} aria-hidden="true" />
                          <span className="right-rail-tip-label">{ring.outer.label}</span>
                          <span className="right-rail-tip-pct" data-tone={ring.outer.low ? "warn" : "ok"}>
                            {Math.round(ring.outer.pct)}%
                          </span>
                        </div>
                        {ring.inner ? (
                          <div className="right-rail-tip-row">
                            <i className="right-rail-tip-dot is-inner" data-tone={ring.inner.low ? "warn" : "ok"} aria-hidden="true" />
                            <span className="right-rail-tip-label">{ring.inner.label}</span>
                            <span className="right-rail-tip-pct" data-tone={ring.inner.low ? "warn" : "ok"}>
                              {Math.round(ring.inner.pct)}%
                            </span>
                          </div>
                        ) : null}
                      </motion.div>
                    ) : null}
                  </AnimatePresence>
                </div>
              );
            })}
          </div>
          <span className="right-rail-sep" aria-hidden="true" />
        </>
      ) : null}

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
}
