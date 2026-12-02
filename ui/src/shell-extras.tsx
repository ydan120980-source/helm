import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { flushSync } from "react-dom";
import {
  IconAppWindow,
  IconChartBar,
  IconCheck,
  IconChevronDown,
  IconDatabase,
  IconFolder,
  IconGauge,
  IconHistory,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlus,
  IconRefresh,
  IconRobot,
  IconUpload,
} from "@tabler/icons-react";
import { AgentMark } from "@ui/kit";
import { projectNavigation, useProjectSelection } from "@ui/data";
import { useSessions, useWidgetQuota } from "@ui/data/widget-data";
import { data as dataMotion, instant, railIndicator, reducedFade, sidebarDisclosure, sidebarPopover } from "./design/motion";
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

const FOCUS_AGENT_KEY = "helm.rail.focusAgent.v1";

function readSavedFocusAgent(): string {
  try {
    return localStorage.getItem(FOCUS_AGENT_KEY) || "auto";
  } catch {
    return "auto";
  }
}

interface FocusDialCandidate {
  key: string;
  agent: string;
  name: string;
  sub: string;
  chipLabel: string;
  pct: number;
  windowLabel: string;
  resetText: string;
  low: boolean;
}

/** Slim right-edge utility rail: single-Agent focus ring with independent quick-control popover at top,
 *  spring-gliding summary lens dock in the middle, and quick refresh / export actions anchored at bottom. */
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
  collectionEnabled,
  collectionCheckedAt,
  onSelectLens,
  onToggleCollection,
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
  collectionEnabled: boolean;
  collectionCheckedAt: string | null;
  onSelectLens: (lens: SummaryLens, targetView: ViewName) => void;
  onToggleCollection: () => void;
  onNavigate: (view: ViewName) => void;
  onRefresh: () => void;
  onExport: () => void;
}) {
  const { grid } = useWidgetQuota();
  const sessionsData = useSessions();
  const { full, fade } = useKitMotion();
  const groupRef = useRef<HTMLDivElement>(null);
  const ringAnchorRef = useRef<HTMLDivElement>(null);
  const [refreshPulse, setRefreshPulse] = useState(false);
  const [popoverOpen, setPopoverOpen] = useState(false);
  const [pinnedKey, setPinnedKey] = useState<string>(() => readSavedFocusAgent());

  useEffect(() => {
    if (!refreshPulse) return;
    const timer = window.setTimeout(() => setRefreshPulse(false), 900);
    return () => window.clearTimeout(timer);
  }, [refreshPulse]);

  useEffect(() => {
    setPopoverOpen(false);
  }, [currentView]);

  useEffect(() => {
    if (!popoverOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!ringAnchorRef.current?.contains(event.target as Node)) {
        setPopoverOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setPopoverOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [popoverOpen]);

  const selectFocusKey = (next: string) => {
    setPinnedKey(next);
    try {
      localStorage.setItem(FOCUS_AGENT_KEY, next);
    } catch {
      /* ignore */
    }
  };

  const focusCandidates = useMemo<FocusDialCandidate[]>(() => {
    const dials = grid.hero?.now?.dials ?? [];
    const out: FocusDialCandidate[] = [];
    const nameCounts = new Map<string, number>();
    for (const dial of dials) {
      nameCounts.set(dial.name, (nameCounts.get(dial.name) ?? 0) + 1);
    }
    for (const dial of dials) {
      let bestPct: number | null = null;
      let bestWinLabel = "";
      let bestResetText = "";
      for (const win of dial.windows) {
        if ((win.state === "ok" || win.state === "out") && typeof win.value === "number" && Number.isFinite(win.value)) {
          const pct = Math.max(0, Math.min(100, win.value));
          if (bestPct === null || pct < bestPct) {
            bestPct = pct;
            bestWinLabel = win.label;
            bestResetText = win.text;
          }
        }
      }
      if (bestPct === null) continue;
      const key = `${dial.agent}:${dial.account}:${dial.sub || dial.name}`;
      const multi = (nameCounts.get(dial.name) ?? 0) > 1;
      const chipLabel = multi && dial.sub ? dial.sub : dial.name;
      out.push({
        key,
        agent: dial.agent,
        name: dial.name,
        sub: dial.sub,
        chipLabel,
        pct: bestPct,
        windowLabel: bestWinLabel,
        resetText: bestResetText,
        low: bestPct < 20,
      });
    }
    out.sort((a, b) => a.pct - b.pct);
    return out;
  }, [grid]);

  const activeFocus = useMemo<FocusDialCandidate | null>(() => {
    if (!focusCandidates.length) return null;
    if (pinnedKey !== "auto") {
      const matched = focusCandidates.find(item => item.key === pinnedKey);
      if (matched) return matched;
    }
    return focusCandidates[0];
  }, [focusCandidates, pinnedKey]);

  const isAutoFocus = pinnedKey === "auto" || !focusCandidates.some(item => item.key === pinnedKey);

  const activeSessions = useMemo(() => {
    const list = sessionsData?.sessions;
    if (!list?.length) return [];
    const cutoff = Date.now() - 3600_000;
    const labels = window.sessionsHost?.labels() ?? {};
    return list
      .filter(session => {
        const endMs = Date.parse(session.end);
        return Number.isFinite(endMs) && endMs >= cutoff;
      })
      .sort((a, b) => b.end.localeCompare(a.end))
      .slice(0, 4)
      .map(session => ({
        session,
        isSubagent: Boolean(session.isSubagent || session.parentKey || session.parentId),
        title: labels[session.key]?.alias || session.title || session.subagentRole || session.project || "未命名会话",
      }));
  }, [sessionsData]);

  const quotaRing = useMemo(() => {
    const radius = 10.5;
    const circumference = 2 * Math.PI * radius;
    if (!activeFocus) {
      return {
        radius,
        circumference,
        dashOffset: circumference,
        tone: "none" as const,
        pct: null as number | null,
        title: "Agent 焦点与快捷控制 · 点击打开",
      };
    }
    const displayPct = Math.max(6, activeFocus.pct);
    const dashOffset = circumference * (1 - displayPct / 100);
    const tone: "none" | "warn" | "ok" = activeFocus.low ? "warn" : "ok";
    const who = activeFocus.sub ? `${activeFocus.name} · ${activeFocus.sub}` : activeFocus.name;
    const modeNote = isAutoFocus ? "自动追踪最低" : "已固定";
    const title = `${who}（${activeFocus.windowLabel} 剩余 ${Math.round(activeFocus.pct)}%）· ${modeNote} · 点击打开快捷控制`;
    return { radius, circumference, dashOffset, tone, pct: displayPct, title };
  }, [activeFocus, isAutoFocus]);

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

  const openSessionFromPopover = (session: NonNullable<typeof sessionsData>["sessions"][number]) => {
    setPopoverOpen(false);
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

  const popTransition = full ? sidebarPopover : fade ? reducedFade : instant;

  return (
    <aside className="right-rail" aria-label="右侧工具栏">
      <div className="right-rail-ring-anchor" ref={ringAnchorRef}>
        <button
          type="button"
          className="right-rail-ring-btn"
          data-tone={quotaRing.tone}
          data-agent={activeFocus?.agent}
          data-open={popoverOpen ? "true" : undefined}
          aria-label={quotaRing.title}
          aria-expanded={popoverOpen}
          aria-haspopup="dialog"
          title={quotaRing.title}
          onClick={() => setPopoverOpen(open => !open)}
        >
          <svg viewBox="0 0 26 26" width="26" height="26" fill="none" aria-hidden="true">
            <circle className="right-rail-ring-track" cx="13" cy="13" r={quotaRing.radius} strokeWidth="2.3" />
            {quotaRing.pct !== null ? (
              full ? (
                <motion.circle
                  className="right-rail-ring-arc"
                  cx="13"
                  cy="13"
                  r={quotaRing.radius}
                  strokeWidth="2.3"
                  strokeLinecap="round"
                  strokeDasharray={quotaRing.circumference}
                  initial={false}
                  animate={{ strokeDashoffset: quotaRing.dashOffset }}
                  transition={dataMotion.update}
                  transform="rotate(-90 13 13)"
                />
              ) : (
                <circle
                  className="right-rail-ring-arc"
                  cx="13"
                  cy="13"
                  r={quotaRing.radius}
                  strokeWidth="2.3"
                  strokeLinecap="round"
                  strokeDasharray={quotaRing.circumference}
                  strokeDashoffset={quotaRing.dashOffset}
                  transform="rotate(-90 13 13)"
                />
              )
            ) : null}
          </svg>
          <span className="right-rail-ring-mark" data-ui-root="" aria-hidden="true">
            {activeFocus ? (
              <AgentMark agent={activeFocus.agent} variant="icon" size={12} />
            ) : (
              <IconGauge size={12} stroke={1.9} />
            )}
          </span>
          {attentionCount > 0 ? <i className="right-rail-dot" aria-hidden="true" /> : null}
          {activeSessions.length > 0 ? <i className="right-rail-active-dot" aria-hidden="true" /> : null}
        </button>

        <AnimatePresence>
          {popoverOpen ? (
            <motion.div
              role="dialog"
              aria-label="Agent 焦点与快捷控制"
              className="right-rail-popover"
              initial={full ? { opacity: 0, x: 6, scale: 0.98 } : fade ? { opacity: 0 } : false}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={full ? { opacity: 0, x: 4, scale: 0.98 } : fade ? { opacity: 0 } : undefined}
              transition={popTransition}
            >
              <div className="right-rail-pop-section">
                <div className="right-rail-pop-head">
                  <span className="right-rail-pop-eyebrow">
                    {isAutoFocus ? "聚焦额度 · 自动追踪最低" : "聚焦额度 · 已固定"}
                  </span>
                  <button
                    type="button"
                    className="right-rail-pop-link"
                    onClick={() => { setPopoverOpen(false); onNavigate("quota"); }}
                  >
                    {"额度页 ›"}
                  </button>
                </div>

                {activeFocus ? (
                  <div className="right-rail-pop-focus">
                    <div className="right-rail-pop-focus-top">
                      <span className="right-rail-pop-mark" data-ui-root="" aria-hidden="true">
                        <AgentMark agent={activeFocus.agent} variant="icon" size={16} />
                      </span>
                      <span className="right-rail-pop-focus-meta">
                        <strong title={activeFocus.sub ? `${activeFocus.name} · ${activeFocus.sub}` : activeFocus.name}>
                          {activeFocus.name}
                        </strong>
                        <span>
                          {[activeFocus.sub, activeFocus.windowLabel].filter(Boolean).join(" · ")}
                        </span>
                      </span>
                      <span className="right-rail-pop-pct" data-tone={activeFocus.low ? "warn" : "ok"}>
                        {Math.round(activeFocus.pct)}%
                      </span>
                    </div>
                    <div className="right-rail-pop-bar" aria-hidden="true">
                      <span
                        className="right-rail-pop-fill"
                        data-agent={activeFocus.agent}
                        data-tone={activeFocus.low ? "warn" : "ok"}
                        style={{ width: `${Math.max(4, Math.min(100, activeFocus.pct))}%` }}
                      />
                    </div>
                    {activeFocus.resetText ? (
                      <div className="right-rail-pop-reset">{activeFocus.resetText}</div>
                    ) : null}

                    {focusCandidates.length > 1 ? (
                      <div className="right-rail-pop-chips" role="listbox" aria-label="切换聚焦的 Agent">
                        <button
                          type="button"
                          role="option"
                          aria-selected={isAutoFocus}
                          className="right-rail-pop-chip"
                          data-active={isAutoFocus ? "true" : undefined}
                          onClick={() => selectFocusKey("auto")}
                        >
                          {isAutoFocus ? <IconCheck size={11} stroke={2.3} aria-hidden="true" /> : null}
                          <span>{"自动"}</span>
                        </button>
                        {focusCandidates.map(item => {
                          const selected = !isAutoFocus && activeFocus.key === item.key;
                          return (
                            <button
                              key={item.key}
                              type="button"
                              role="option"
                              aria-selected={selected}
                              className="right-rail-pop-chip"
                              data-active={selected ? "true" : undefined}
                              title={`${item.name}${item.sub ? " · " + item.sub : ""}（${item.windowLabel} 剩余 ${Math.round(item.pct)}%）`}
                              onClick={() => selectFocusKey(item.key)}
                            >
                              <span className="right-rail-pop-chip-mark" data-ui-root="" aria-hidden="true">
                                <AgentMark agent={item.agent} variant="icon" size={12} />
                              </span>
                              <span className="right-rail-pop-chip-name">{item.chipLabel}</span>
                              <span className="right-rail-pop-chip-pct" data-tone={item.low ? "warn" : undefined}>
                                {Math.round(item.pct)}%
                              </span>
                            </button>
                          );
                        })}
                      </div>
                    ) : null}
                  </div>
                ) : (
                  <div className="right-rail-pop-empty">
                    <span>{"暂无已连接的额度窗口"}</span>
                    <button
                      type="button"
                      className="right-rail-pop-link"
                      onClick={() => { setPopoverOpen(false); onNavigate("quota"); }}
                    >
                      {"去连接 ›"}
                    </button>
                  </div>
                )}
              </div>

              <div className="right-rail-pop-divider" role="separator" />

              <div className="right-rail-pop-section">
                <div className="right-rail-pop-head">
                  <span className="right-rail-pop-eyebrow">
                    {activeSessions.length > 0 ? `近 1 小时活跃会话 (${activeSessions.length})` : "活跃会话"}
                  </span>
                  <button
                    type="button"
                    className="right-rail-pop-link"
                    onClick={() => { setPopoverOpen(false); onNavigate("sessions"); }}
                  >
                    {"全部 ›"}
                  </button>
                </div>
                {activeSessions.length > 0 ? (
                  <div className="right-rail-pop-sessions">
                    {activeSessions.map(({ session, title, isSubagent }) => (
                      <button
                        key={session.key}
                        type="button"
                        className="right-rail-pop-session"
                        title={`${title}${session.project ? " · " + session.project : ""}`}
                        onClick={() => openSessionFromPopover(session)}
                      >
                        <span className="right-rail-pop-session-mark" data-ui-root="" aria-hidden="true">
                          <AgentMark agent={session.agent} variant="icon" size={14} />
                        </span>
                        {isSubagent ? (
                          <span className="right-rail-pop-sub" title="子 Agent 会话">
                            <IconRobot size={11} stroke={1.9} aria-hidden="true" />
                          </span>
                        ) : null}
                        <span className="right-rail-pop-session-title">{title}</span>
                        <span className="right-rail-pop-session-time">{ago(session.end)}</span>
                      </button>
                    ))}
                  </div>
                ) : (
                  <div className="right-rail-pop-empty">
                    <span>{"最近 1 小时暂无活跃会话"}</span>
                  </div>
                )}
              </div>

              <div className="right-rail-pop-divider" role="separator" />

              <div className="right-rail-pop-controls" role="group" aria-label="快捷控制">
                <button
                  type="button"
                  className="right-rail-pop-ctrl"
                  onClick={() => {
                    setPopoverOpen(false);
                    void window.windowBridge?.toggleMini?.();
                  }}
                >
                  <IconAppWindow size={15} stroke={1.75} aria-hidden="true" />
                  <span>{"悬浮小窗"}</span>
                </button>
                <button
                  type="button"
                  className="right-rail-pop-ctrl"
                  data-paused={!collectionEnabled ? "true" : undefined}
                  onClick={onToggleCollection}
                >
                  {collectionEnabled ? (
                    <IconPlayerPause size={15} stroke={1.75} aria-hidden="true" />
                  ) : (
                    <IconPlayerPlay size={15} stroke={1.75} aria-hidden="true" />
                  )}
                  <span>{collectionEnabled ? "暂停采集" : "恢复采集"}</span>
                </button>
                <button
                  type="button"
                  className={busy ? "right-rail-pop-ctrl is-busy" : "right-rail-pop-ctrl"}
                  onClick={() => {
                    setRefreshPulse(true);
                    onRefresh();
                    void window.quotaUi?.refreshAll?.();
                  }}
                >
                  <IconRefresh size={15} stroke={1.75} aria-hidden="true" />
                  <span>{busy ? "刷新中" : "立即刷新"}</span>
                </button>
              </div>
            </motion.div>
          ) : null}
        </AnimatePresence>
      </div>

      <span className="right-rail-sep" aria-hidden="true" />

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
