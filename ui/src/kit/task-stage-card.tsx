import { useEffect, useId, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  IconClock,
  IconCloudUpload,
  IconDots,
  IconDownload,
  IconRefresh,
  IconShieldCheck,
  IconSparkles,
} from "@tabler/icons-react";
import { instant, reducedFade, taskStage } from "@ui/design/motion";
import { AgentMark } from "./agent-mark";
import { useKitMotion } from "./motion-mode";

export type TaskStageStatus = "pending" | "active" | "done" | "fail";
export type TaskStageLayout = "update" | "governance" | "sync" | "agent";
export type TaskPriorityTone = "urgent" | "high" | "normal" | "ok";

export interface TaskStageItem {
  id: string;
  label: string;
  /** Optional live streaming sub-step label shown while this stage is active (shimmered in place). */
  liveText?: string;
  detail?: string;
  duration?: string;
  status: TaskStageStatus;
  /** Real 0..1 progress inside the active stage (omit for smooth interpolation). */
  progress?: number;
  /** Participating agent ID shown on the right rail (dimmed when pending, vivid when active/done). */
  agent?: string;
  /** Retry / repeat count (>0 draws the curved S-detour branch and `↻ N` badge). */
  retries?: number;
  /** Explicitly shift this stage onto the curved S-detour branch (handoff / recovery). */
  branched?: boolean;
}

export interface TaskAgentChip {
  id: string;
  label?: string;
  agent?: string;
}

export interface TaskStageCardProps {
  title: string;
  badge?: string;
  subtitle: string;
  layout?: TaskStageLayout;
  phase: "idle" | "running" | "done" | "fail";
  stages: TaskStageItem[];
  /** Embed cleanly inside an existing Card ("inset") or render as its own elevated Card ("card"). */
  surface?: "inset" | "card";
  /** Right-side native Kit action controls (e.g. <Button />). */
  action?: ReactNode;
  /** Priority / urgency metadata row shown in AffectUI-style metadata grid & collapsed footer. */
  priority?: { label: string; tone?: TaskPriorityTone };
  /** Participating agents / tools rendered as pill chips (expanded) ↔ overlapping circular avatar stack (collapsed). */
  agents?: TaskAgentChip[];
  /** Optional explicit progress percentage (0..100). Derived smoothly from stages when omitted. */
  progressPct?: number;
  /** Optional fixed runtime in milliseconds (when running, ticks live every second from this baseline). */
  elapsedMs?: number;
  /** Click header to morph smoothly between expanded timeline and compact 2-row card (default true). */
  collapsible?: boolean;
  /** Initial collapsed state (default false). */
  defaultCollapsed?: boolean;
  /** Controlled collapsed state. */
  collapsed?: boolean;
  onCollapsedChange?: (collapsed: boolean) => void;
  /** Optional custom icon inside the top-left tinted rounded-square badge. */
  icon?: ReactNode;
  "data-task-stage"?: string;
}

const ROW_PITCH = 32;
const LANE_PRIMARY_X = 15;
const LANE_DETOUR_X = 27;

/** Multi-stop heat gradient progress bar (coral-red -> amber-orange -> gold -> olive -> sage green). */
export function AgentHeatProgress({
  percent,
  width = 76,
  showPercent = true,
  "aria-label": ariaLabel = "任务进度",
}: {
  percent: number;
  width?: number;
  showPercent?: boolean;
  "aria-label"?: string;
}) {
  const clamped = Math.max(0, Math.min(100, Math.round(Number.isFinite(percent) ? percent : 0)));
  return (
    <div className="ff-agent-progress-wrap" role="progressbar" aria-label={ariaLabel} aria-valuenow={clamped} aria-valuemin={0} aria-valuemax={100}>
      <div className="ff-agent-heat-track" style={{ width }}>
        <div
          className="ff-agent-heat-fill"
          style={{
            width: `${clamped}%`,
            backgroundSize: `${width}px 100%`,
          }}
        />
      </div>
      {showPercent ? <span className="ff-agent-pct tabular-nums">{`${clamped}%`}</span> : null}
    </div>
  );
}

/** Concentric solid blue core dot wrapped in a smoothly rotating 265° active arc + subtle halo. */
export function AgentConcentricSpinner({
  size = 16,
  tone = "accent",
}: {
  size?: number;
  tone?: "accent" | "warn" | "fail";
}) {
  return (
    <span
      className="ff-agent-spinner"
      data-tone={tone}
      style={{ width: size, height: size }}
      aria-hidden="true"
    >
      <svg viewBox="0 0 16 16" width={size} height={size} fill="none" className="ff-agent-spinner-svg">
        <circle cx="8" cy="8" r="6.4" className="ff-agent-spinner-halo" />
        <circle
          cx="8"
          cy="8"
          r="5.6"
          className="ff-agent-spinner-arc"
          strokeDasharray="24 12"
          strokeLinecap="round"
        />
        <circle cx="8" cy="8" r="2.4" className="ff-agent-spinner-core" />
      </svg>
    </span>
  );
}

/** 3-bar ascending signal glyph used for Priority / Urgency indicators (matches video's Urgent icon). */
export function AgentSignalBars({ tone = "normal" }: { tone?: TaskPriorityTone }) {
  const activeBars = tone === "urgent" ? 3 : tone === "high" ? 2 : tone === "ok" ? 3 : 1;
  return (
    <svg width={13} height={12} viewBox="0 0 13 12" fill="none" aria-hidden="true" className="ff-agent-signal" data-tone={tone}>
      <rect x="1" y="7" width="2.4" height="4" rx="1" data-lit={activeBars >= 1 ? "true" : undefined} />
      <rect x="5.2" y="4.5" width="2.4" height="6.5" rx="1" data-lit={activeBars >= 2 ? "true" : undefined} />
      <rect x="9.4" y="1.5" width="2.4" height="9.5" rx="1" data-lit={activeBars >= 3 ? "true" : undefined} />
    </svg>
  );
}

/** Left-to-right shimmering live status text (inner span avoids Chromium transparent ellipsis clipping). */
export function AgentShimmerText({
  text,
  active = true,
  className = "",
}: {
  text: string;
  active?: boolean;
  className?: string;
}) {
  return (
    <span className={className} title={text}>
      <span className={active ? "ff-agent-shimmer" : undefined}>{text}</span>
    </span>
  );
}

/** Overlapping circular avatar stack shown in collapsed cards & compact widgets. */
export function AgentAvatarStack({
  items,
  size = 24,
  max = 4,
}: {
  items: TaskAgentChip[];
  size?: number;
  max?: number;
}) {
  if (!items.length) return null;
  const shown = items.slice(0, max);
  const extra = items.length - shown.length;
  return (
    <div className="ff-agent-avatar-stack" aria-label={shown.map(i => i.label || i.agent || i.id).join("、")}>
      {shown.map((item, idx) => (
        <span
          key={item.id}
          className="ff-agent-avatar-disc"
          style={{ width: size, height: size, zIndex: shown.length - idx }}
          title={item.label || item.agent || item.id}
        >
          {item.agent ? (
            <AgentMark agent={item.agent} variant="icon" size={size <= 20 ? 12 : 14} />
          ) : (
            <span className="text-micro font-semibold text-foreground">{(item.label || item.id).slice(0, 1).toUpperCase()}</span>
          )}
        </span>
      ))}
      {extra > 0 ? (
        <span className="ff-agent-avatar-disc ff-agent-avatar-more tabular-nums" style={{ width: size, height: size }}>
          {`+${extra}`}
        </span>
      ) : null}
    </div>
  );
}

function DomainEmblem({ layout }: { layout: TaskStageLayout }) {
  if (layout === "governance") return <IconShieldCheck size={16} stroke={1.9} aria-hidden="true" />;
  if (layout === "update") return <IconDownload size={16} stroke={1.9} aria-hidden="true" />;
  if (layout === "sync") return <IconCloudUpload size={16} stroke={1.9} aria-hidden="true" />;
  return (
    <svg width={16} height={16} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M8 1.6L13.3 4.65V10.75L8 13.8L2.7 10.75V4.65L8 1.6Z"
        stroke="currentColor"
        strokeWidth="1.7"
        strokeLinejoin="round"
      />
      <circle cx="8" cy="7.7" r="2.1" fill="currentColor" />
    </svg>
  );
}

function formatRuntimeSeconds(ms: number | null): string | null {
  if (ms === null || !Number.isFinite(ms) || ms < 0) return null;
  if (ms > 0 && ms < 1000) return `${Math.round(ms)}ms`;
  const sec = Math.max(0, Math.floor(ms / 1000));
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}m ${s}s`;
}

function computeStageProgress(stages: TaskStageItem[], phase: TaskStageCardProps["phase"]): number {
  if (phase === "done") return 100;
  if (!stages.length) return phase === "running" ? 12 : 0;
  let score = 0;
  for (const s of stages) {
    if (s.status === "done") {
      score += 1;
    } else if (s.status === "active") {
      score += typeof s.progress === "number" && Number.isFinite(s.progress)
        ? Math.max(0.15, Math.min(0.95, s.progress))
        : 0.48;
    } else if (s.status === "fail") {
      score += 0.65;
    }
  }
  const pct = Math.round((score / stages.length) * 100);
  if (phase === "running") return Math.max(6, Math.min(96, pct));
  return Math.max(0, Math.min(100, pct));
}

export function AgentStageTimeline({
  stages,
  phase,
  fullMotion: fullMotionProp,
}: {
  stages: TaskStageItem[];
  phase: TaskStageCardProps["phase"];
  fullMotion?: boolean;
}) {
  const { full } = useKitMotion();
  const fullMotion = fullMotionProp ?? full;
  // Compute lane x-position for each stage: shifts rightward (+12px) on a smooth cubic Bézier S-detour
  // whenever a stage retries, fails, or explicitly branches (and stays on that branch downstream, matching the video).
  const layoutNodes = useMemo(() => {
    let shifted = false;
    return stages.map((stage, idx) => {
      const triggersDetour = Boolean(stage.branched || (stage.retries ?? 0) > 0 || stage.status === "fail");
      if (triggersDetour && idx > 0) shifted = true;
      const x = shifted ? LANE_DETOUR_X : LANE_PRIMARY_X;
      const cy = idx * ROW_PITCH + ROW_PITCH / 2;
      return { stage, x, cy, isDetour: shifted };
    });
  }, [stages]);

  const svgHeight = Math.max(ROW_PITCH, stages.length * ROW_PITCH);
  const railWidth = layoutNodes.some(n => n.isDetour) ? 42 : 30;

  return (
    <div className="ff-agent-timeline" data-task-timeline style={{ ["--rail-w" as string]: `${railWidth}px` } as CSSProperties}>
      {/* Continuous SVG spine + cubic Bézier S-detour branches + node indicators */}
      <svg
        className="ff-agent-rail-svg"
        width={railWidth}
        height={svgHeight}
        viewBox={`0 0 ${railWidth} ${svgHeight}`}
        fill="none"
        aria-hidden="true"
      >
        {layoutNodes.map((node, idx) => {
          if (idx === layoutNodes.length - 1) return null;
          const next = layoutNodes[idx + 1];
          const midY = (node.cy + next.cy) / 2;
          const d =
            node.x === next.x
              ? `M ${node.x} ${node.cy + 4} L ${next.x} ${next.cy - 4}`
              : `M ${node.x} ${node.cy + 4} C ${node.x} ${midY + 2}, ${next.x} ${midY - 2}, ${next.x} ${next.cy - 4}`;
          const segState =
            node.stage.status === "done"
              ? "done"
              : node.stage.status === "fail"
                ? "fail"
                : node.stage.status === "active"
                  ? "active"
                  : "pending";
          return (
            <path
              key={`seg-${node.stage.id}-${next.stage.id}`}
              d={d}
              className="ff-agent-spine-seg"
              data-state={segState}
              data-curved={node.x !== next.x ? "true" : undefined}
            />
          );
        })}

        {layoutNodes.map(({ stage, x, cy }) => {
          if (stage.status === "active") {
            return (
              <g key={`node-${stage.id}`} className="ff-agent-node-active-g">
                <circle cx={x} cy={cy} r={7.2} className="ff-agent-node-halo" />
                <circle
                  cx={x}
                  cy={cy}
                  r={6.2}
                  className="ff-agent-node-arc"
                  strokeDasharray="26 14"
                  strokeLinecap="round"
                />
                <circle cx={x} cy={cy} r={2.6} className="ff-agent-node-core" />
              </g>
            );
          }
          if (stage.status === "done") {
            return (
              <circle
                key={`node-${stage.id}`}
                cx={x}
                cy={cy}
                r={3.1}
                className="ff-agent-node-done"
                data-all-done={phase === "done" ? "true" : undefined}
              />
            );
          }
          if (stage.status === "fail") {
            return <circle key={`node-${stage.id}`} cx={x} cy={cy} r={3.3} className="ff-agent-node-fail" />;
          }
          return <circle key={`node-${stage.id}`} cx={x} cy={cy} r={3} className="ff-agent-node-pending" />;
        })}
      </svg>

      {/* Step copy rows aligned 1:1 with the SVG spine pitch */}
      <ol className="ff-agent-step-list">
        {layoutNodes.map(({ stage }) => {
          const isActive = stage.status === "active";
          const isDone = stage.status === "done";
          const isFail = stage.status === "fail";
          const activeLabel = isActive ? (stage.liveText || stage.detail || stage.label) : stage.label;
          const secondaryCopy = !isActive && stage.detail && stage.detail !== stage.label && isFail ? stage.detail : null;

          return (
            <li
              key={stage.id}
              data-stage-status={stage.status}
              className="ff-agent-step-row"
              style={{ height: ROW_PITCH }}
            >
              <div className="flex min-w-0 flex-1 items-center gap-1.5">
                <div className="relative min-w-0 flex-1">
                  {fullMotion ? (
                    <AnimatePresence mode="popLayout" initial={false}>
                      <motion.span
                        key={`${stage.id}:${stage.status}:${activeLabel}`}
                        initial={{ opacity: 0, y: 4 }}
                        animate={{ opacity: 1, y: 0 }}
                        exit={{ opacity: 0, y: -4 }}
                        transition={taskStage.stepSwap}
                        className="block truncate"
                      >
                        {isActive ? (
                          <AgentShimmerText text={activeLabel} active={phase === "running"} className="text-caption font-medium" />
                        ) : (
                          <span
                            className={
                              "text-caption " +
                              (isFail
                                ? "font-medium text-destructive"
                                : isDone
                                  ? "text-muted-foreground"
                                  : "text-muted-foreground/55")
                            }
                            title={secondaryCopy ? `${stage.label} — ${secondaryCopy}` : stage.label}
                          >
                            {stage.label}
                          </span>
                        )}
                      </motion.span>
                    </AnimatePresence>
                  ) : (
                    <span className="block truncate">
                      {isActive ? (
                        <AgentShimmerText text={activeLabel} active={false} className="text-caption font-medium text-foreground" />
                      ) : (
                        <span
                          className={
                            "text-caption " +
                            (isFail
                              ? "font-medium text-destructive"
                              : isDone
                                ? "text-muted-foreground"
                                : "text-muted-foreground/55")
                          }
                        >
                          {stage.label}
                        </span>
                      )}
                    </span>
                  )}
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-2">
                {stage.retries && stage.retries > 0 ? (
                  <span
                    className="ff-agent-retry-badge tabular-nums"
                    title={`已重试 ${stage.retries} 次`}
                    data-stage-retry={stage.retries}
                  >
                    <IconRefresh size={11} stroke={2} aria-hidden="true" />
                    <span>{stage.retries}</span>
                  </span>
                ) : null}

                {stage.duration ? (
                  <span className="text-micro tabular-nums text-muted-foreground">{stage.duration}</span>
                ) : null}

                {stage.agent ? (
                  <span
                    className="ff-agent-row-icon"
                    data-dim={stage.status === "pending" ? "true" : undefined}
                  >
                    <AgentMark agent={stage.agent} variant="icon" size={14} />
                  </span>
                ) : null}
              </div>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/**
 * AffectUI-inspired Agent Runtime & Task Stage Card:
 * - Clickable header smoothly morphs between Expanded (SVG timeline + spinning concentric active arc +
 *   curved Bézier S-detour branch + metadata + pill chips) and Collapsed (compact 2-row summary + overlapping avatar stack).
 * - Multi-stop heat gradient progress bar (coral -> orange -> gold -> sage green) + tabular percentage.
 * - Live ticking tabular runtime counter (`0 s` -> `N s`) while running; 0% idle CPU when settled.
 */
export function TaskStageCard({
  title,
  badge,
  subtitle,
  layout = "governance",
  phase,
  stages,
  surface = "inset",
  action,
  priority,
  agents,
  progressPct,
  elapsedMs,
  collapsible = true,
  defaultCollapsed = false,
  collapsed: controlledCollapsed,
  onCollapsedChange,
  icon,
  "data-task-stage": dataTaskStage,
}: TaskStageCardProps) {
  const { mode, full, fade } = useKitMotion();
  const off = mode === "off";
  const bodyId = useId();
  const [uncontrolledCollapsed, setUncontrolledCollapsed] = useState(defaultCollapsed);
  const isCollapsed = controlledCollapsed ?? uncontrolledCollapsed;
  const toggleCollapsed = () => {
    if (!collapsible) return;
    const next = !isCollapsed;
    if (controlledCollapsed === undefined) setUncontrolledCollapsed(next);
    onCollapsedChange?.(next);
  };

  // Live ticking runtime clock strictly while running; resets on idle/project switch & freezes sub-second runs on completion.
  const startRef = useRef<number>(Date.now());
  const prevPhaseRef = useRef<TaskStageCardProps["phase"]>(phase);
  const [liveMs, setLiveMs] = useState<number | null>(() => (typeof elapsedMs === "number" ? elapsedMs : phase === "running" ? 0 : null));
  useEffect(() => {
    const prevPhase = prevPhaseRef.current;
    prevPhaseRef.current = phase;
    if (phase === "running") {
      const base = typeof elapsedMs === "number" ? elapsedMs : 0;
      startRef.current = Date.now() - base;
      setLiveMs(base);
      const id = window.setInterval(() => {
        setLiveMs(Date.now() - startRef.current);
      }, 1000);
      return () => window.clearInterval(id);
    }
    if (typeof elapsedMs === "number") {
      setLiveMs(elapsedMs);
    } else if (phase === "idle") {
      setLiveMs(null);
    } else if (prevPhase === "running") {
      setLiveMs(Math.max(100, Date.now() - startRef.current));
    } else {
      setLiveMs(null);
    }
  }, [phase, elapsedMs]);

  const effectiveProgress = useMemo(
    () => (typeof progressPct === "number" ? progressPct : computeStageProgress(stages, phase)),
    [progressPct, stages, phase],
  );

  const effectivePriority = useMemo<{ label: string; tone: TaskPriorityTone }>(() => {
    if (priority) return { label: priority.label, tone: priority.tone ?? "normal" };
    if (phase === "fail") return { label: "需处理", tone: "urgent" };
    if (phase === "running") return { label: "运行中", tone: "high" };
    if (phase === "done") return { label: "已完成", tone: "ok" };
    return { label: "待命", tone: "normal" };
  }, [priority, phase]);

  // Derive agent chips automatically from stages if caller didn't pass explicit `agents`.
  const effectiveAgents = useMemo<TaskAgentChip[]>(() => {
    if (agents?.length) return agents;
    const seen = new Set<string>();
    const list: TaskAgentChip[] = [];
    for (const s of stages) {
      if (s.agent && !seen.has(s.agent)) {
        seen.add(s.agent);
        list.push({ id: s.agent, agent: s.agent, label: s.agent });
      }
    }
    return list;
  }, [agents, stages]);

  const runtimeLabel = formatRuntimeSeconds(liveMs);
  const bodyTransition = off ? instant : full ? taskStage.panel : reducedFade;
  const bodyInitial = full ? { opacity: 0, height: 0 } : fade ? { opacity: 0 } : false;
  const bodyAnimate = full ? { opacity: 1, height: "auto" } : { opacity: 1 };
  const bodyExit = full ? { opacity: 0, height: 0 } : fade ? { opacity: 0 } : undefined;

  return (
    <div
      data-task-stage={dataTaskStage ?? layout}
      data-task-layout={layout}
      data-task-phase={phase}
      data-task-surface={surface}
      data-collapsed={isCollapsed ? "true" : undefined}
      className="ff-agent-card"
    >
      {/* Header Row — clickable expand/collapse morph trigger */}
      <div className="ff-agent-head">
        <button
          type="button"
          className="ff-agent-head-trigger"
          disabled={!collapsible}
          aria-expanded={!isCollapsed}
          aria-controls={bodyId}
          onClick={toggleCollapsed}
        >
          <span className="ff-agent-emblem" data-phase={phase}>
            {icon ?? <DomainEmblem layout={layout} />}
          </span>
          <span className="flex min-w-0 flex-1 items-baseline gap-2">
            <span className="truncate text-body font-semibold text-foreground">{title}</span>
            {badge ? (
              <span className="shrink-0 truncate rounded-lg bg-surface-2 px-1.5 py-0.5 text-micro text-muted-foreground tabular-nums">
                {badge}
              </span>
            ) : null}
          </span>
        </button>

        <div className="ff-agent-head-right">
          <AgentHeatProgress percent={effectiveProgress} width={76} aria-label={`${title} 进度`} />
          {collapsible ? (
            <button
              type="button"
              className="ff-agent-more-btn"
              onClick={toggleCollapsed}
              aria-label={isCollapsed ? "展开任务详情" : "收起任务详情"}
              title={isCollapsed ? "展开任务详情" : "收起为紧凑卡片"}
            >
              <IconDots size={15} stroke={1.9} aria-hidden="true" />
            </button>
          ) : null}
        </div>
      </div>

      {/* Morphing Body: single smooth transition without zero-height double jump; respects full/reduced/off */}
      <div id={bodyId}>
        <AnimatePresence initial={false}>
          {isCollapsed ? (
            <motion.div
              key="compact"
              initial={bodyInitial}
              animate={bodyAnimate}
              exit={bodyExit}
              transition={bodyTransition}
              className="overflow-hidden"
            >
              <div className="ff-agent-compact-row" onClick={collapsible ? toggleCollapsed : undefined}>
                <div className="flex min-w-0 items-center gap-3 text-caption">
                  <span className="inline-flex items-center gap-1.5 font-medium text-foreground">
                    <AgentSignalBars tone={effectivePriority.tone} />
                    <span>{effectivePriority.label}</span>
                  </span>
                  {runtimeLabel ? (
                    <span className="inline-flex items-center gap-1 text-muted-foreground tabular-nums">
                      <IconClock size={13} stroke={1.8} className="ff-agent-clock-icon" aria-hidden="true" />
                      <span>{runtimeLabel}</span>
                    </span>
                  ) : null}
                  {subtitle && subtitle.trim() !== effectivePriority.label.trim() ? (
                    <span className="hidden truncate text-micro text-muted-foreground sm:inline">{subtitle}</span>
                  ) : null}
                </div>

                <div className="flex shrink-0 items-center gap-2" onClick={e => e.stopPropagation()}>
                  {effectiveAgents.length > 0 ? <AgentAvatarStack items={effectiveAgents} size={22} /> : null}
                  {action ? <div className="flex shrink-0 items-center gap-1.5">{action}</div> : null}
                </div>
              </div>
            </motion.div>
          ) : (
            <motion.div
              key="expanded"
              initial={bodyInitial}
              animate={bodyAnimate}
              exit={bodyExit}
              transition={bodyTransition}
              className="overflow-hidden"
            >
            <div className="ff-agent-expanded-body">
              {stages.length > 0 ? (
                <AgentStageTimeline stages={stages} phase={phase} fullMotion={full} />
              ) : null}

              {/* Clean AffectUI Metadata Grid: Priority + Live Runtime */}
              <div className="ff-agent-meta-grid">
                <span className="ff-agent-meta-key">{"状态"}</span>
                <span className="ff-agent-meta-val">
                  <AgentSignalBars tone={effectivePriority.tone} />
                  <span className="font-medium text-foreground">{effectivePriority.label}</span>
                  {subtitle && subtitle.trim() !== effectivePriority.label.trim() ? (
                    <span className="truncate text-micro text-muted-foreground">{" · " + subtitle}</span>
                  ) : null}
                </span>

                <span className="ff-agent-meta-key">{"耗时"}</span>
                <span className="ff-agent-meta-val tabular-nums">
                  <IconClock size={13} stroke={1.8} className="ff-agent-clock-icon" aria-hidden="true" />
                  <span className={runtimeLabel ? "font-medium text-foreground" : "text-muted-foreground"}>
                    {runtimeLabel ?? "—"}
                  </span>
                </span>
              </div>

              {/* Bottom Pill Chips (with subtle spring settle) + Action Controls */}
              {effectiveAgents.length > 0 || action ? (
                <div className="ff-agent-footer-row">
                  <div className="ff-agent-chip-row" data-agent-chips>
                    {effectiveAgents.map((chip, idx) => (
                      <motion.span
                        key={chip.id}
                        className="ff-agent-chip"
                        initial={full ? { opacity: 0, y: 5, scale: 0.96 } : false}
                        animate={{ opacity: 1, y: 0, scale: 1 }}
                        transition={full ? taskStage.chipSettle(idx) : instant}
                      >
                        {chip.agent ? (
                          <AgentMark agent={chip.agent} variant="icon" size={14} />
                        ) : (
                          <IconSparkles size={12} className="text-muted-foreground" aria-hidden="true" />
                        )}
                        <span>{chip.label || chip.agent || chip.id}</span>
                      </motion.span>
                    ))}
                  </div>
                  {action ? <div className="flex shrink-0 flex-wrap items-center gap-1.5">{action}</div> : null}
                </div>
              ) : null}
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </div>
  );
}
