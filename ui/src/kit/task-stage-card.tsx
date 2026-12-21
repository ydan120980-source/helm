import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { instant, reducedFade, taskStage } from "@ui/design/motion";
import { subscribeBodyClass } from "./body-class";
import { useKitMotion } from "./motion-mode";

export type TaskStageStatus = "pending" | "active" | "done" | "fail";
export type TaskStageLayout = "update" | "governance" | "sync";

export interface TaskStageItem {
  id: string;
  label: string;
  detail?: string;
  duration?: string;
  status: TaskStageStatus;
  /** Real 0..1 progress inside the active stage (omit for smooth continuous sweep). */
  progress?: number;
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
  "data-task-stage"?: string;
}

const COLS = 30;
const ROWS = 40;
const CHECK_ORDER = [10, 16, 12, 8, 4];
const CROSS_SET = new Set([6, 8, 12, 16, 18]);

interface DotPoint {
  c: number;
  r: number;
  band: number;
  heroHint: boolean;
  u: number;
}

function buildDotBlueprint(layout: TaskStageLayout, bandCount: number): DotPoint[] {
  const safeBands = Math.max(1, bandCount);
  const raw: { c: number; r: number; band: number; heroHint: boolean }[] = [];
  for (let r = 0; r < ROWS; r++) {
    for (let c = 0; c < COLS; c++) {
      let on = false;
      let band = 0;
      let heroHint = false;
      if (r >= 1 && r <= 4) {
        band = 0;
        const logo = c >= 2 && c <= 4 && r >= 2 && r <= 4;
        const nav = r === 3 && ((c >= 9 && c <= 12) || (c >= 14 && c <= 17) || (c >= 19 && c <= 21));
        const cta = c >= 24 && c <= 27 && r >= 2 && r <= 4;
        on = logo || nav || cta;
      } else if (r >= 7 && r <= 20) {
        band = 1;
        heroHint = true;
        if (c >= 2 && c <= 27) {
          on = true;
          if (layout === "update") {
            const h1 = (r === 10 || r === 11) && c >= 4 && c <= 13;
            const h2 = r === 13 && c >= 4 && c <= 15;
            const btn = (r === 16 || r === 17) && c >= 4 && c <= 10;
            const dist = Math.hypot(c - 21.5, r - 13.5);
            if (h1 || h2 || btn || (dist > 2.0 && dist < 4.1) || dist < 1.0) on = false;
          } else if (layout === "governance") {
            const b1 = (r === 10 || r === 11) && c >= 4 && c <= 18;
            const b2 = (r === 14 || r === 15) && c >= 4 && c <= 24;
            const b3 = r === 18 && c >= 4 && c <= 20;
            if (b1 || b2 || b3) on = false;
          } else {
            const colGap = (c === 10 || c === 11 || c === 19 || c === 20) && r >= 9 && r <= 18;
            const barTop = r === 9 && c >= 4 && c <= 25;
            const barBot = r === 18 && c >= 4 && c <= 25;
            if (colGap || barTop || barBot) on = false;
          }
        }
      } else if (r >= 23 && r <= 29) {
        band = 2;
        for (const [x0, x1] of [[2, 9], [11, 18], [20, 27]]) {
          if (c >= x0 && c <= x1) {
            const border = r === 23 || r === 29 || c === x0 || c === x1;
            const mark = (r === 25 || r === 26) && (c === x0 + 2 || c === x0 + 3);
            const line = r === 27 && c >= x0 + 2 && c <= x1 - 2;
            if (border || mark || line) on = true;
          }
        }
      } else if (r >= 32 && r <= 35) {
        band = 3;
        on =
          (r === 32 && c >= 2 && c <= 20) ||
          (r === 33 && c >= 2 && c <= 24) ||
          (r === 34 && c >= 2 && c <= 15) ||
          (r === 35 && ((c >= 2 && c <= 4) || (c >= 7 && c <= 18)));
      } else if (r >= 37 && r <= 38) {
        band = 4;
        on =
          (r === 37 && c >= 2 && c <= 27) ||
          (r === 38 && ((c >= 2 && c <= 5) || (c >= 17 && c <= 20) || (c >= 23 && c <= 27)));
      }
      if (on) raw.push({ c, r, band: Math.min(safeBands - 1, Math.floor((band * safeBands) / 5)), heroHint });
    }
  }

  const ranges = Array.from({ length: safeBands }, () => ({ min: Infinity, max: -Infinity }));
  for (const d of raw) {
    const proj = d.c * 0.72 + d.r * 0.28;
    if (proj < ranges[d.band].min) ranges[d.band].min = proj;
    if (proj > ranges[d.band].max) ranges[d.band].max = proj;
  }
  return raw.map(d => {
    const span = Math.max(1, ranges[d.band].max - ranges[d.band].min);
    return { ...d, u: (d.c * 0.72 + d.r * 0.28 - ranges[d.band].min) / span };
  });
}

function DotMatrixCanvas({
  dots,
  stages,
  running,
  compact,
  hostRef,
}: {
  dots: DotPoint[];
  stages: TaskStageItem[];
  running: boolean;
  compact: boolean;
  hostRef: React.RefObject<HTMLDivElement | null>;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const { full } = useKitMotion();
  const stagesRef = useRef(stages);
  stagesRef.current = stages;
  const runningRef = useRef(running);
  runningRef.current = running;
  const fullRef = useRef(full);
  fullRef.current = full;

  const [themeTick, setThemeTick] = useState(0);
  useEffect(() => subscribeBodyClass(() => setThemeTick(v => v + 1)), []);

  useEffect(() => {
    const canvas = canvasRef.current;
    const host = hostRef.current;
    if (!canvas || !host) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const w = 140;
    const h = 186;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const cs = getComputedStyle(host);
    const tok = (name: string) => cs.getPropertyValue(name).trim();
    const pal = {
      sheet: tok("--task-sheet-bg"),
      idle: tok("--task-dot-idle"),
      hero: tok("--task-dot-hero"),
      accent: tok("--task-accent"),
      fail: tok("--task-fail"),
      bands: [tok("--task-band-0"), tok("--task-band-1"), tok("--task-band-2"), tok("--task-band-3")],
    };

    const colorForBand = (band: number) => pal.bands[Math.min(band, pal.bands.length - 1)] || pal.bands[2];

    let raf = 0;
    const startedAt = performance.now();

    const draw = (now: number) => {
      const list = stagesRef.current;
      const isRunning = runningRef.current;
      const isFull = fullRef.current;

      ctx.fillStyle = pal.sheet;
      ctx.fillRect(0, 0, w, h);

      const padX = 7;
      const padY = 7;
      const sx = (w - padX * 2) / (COLS - 1);
      const sy = (h - padY * 2) / (ROWS - 1);
      const baseR = compact ? 1.65 : 1.32;

      const activeIdx = list.findIndex(s => s.status === "active");
      const activeItem = activeIdx >= 0 ? list[activeIdx] : null;
      const autoPhase = ((now - startedAt) % 1800) / 1800;
      const waveProgress =
        activeItem && typeof activeItem.progress === "number"
          ? Math.max(0, Math.min(1, activeItem.progress))
          : autoPhase;
      const wavePos = -0.18 + waveProgress * 1.4;

      for (let i = 0; i < dots.length; i++) {
        const d = dots[i];
        const st = list[d.band]?.status ?? "pending";
        const x = padX + d.c * sx;
        const y = padY + d.r * sy;
        let fill = d.heroHint ? pal.hero : pal.idle;
        let r = baseR;

        if (st === "fail") {
          fill = pal.fail;
        } else if (st === "done") {
          fill = colorForBand(d.band);
        } else if (st === "active") {
          if (!isFull) {
            fill = pal.accent;
          } else {
            const dist = wavePos - d.u;
            if (dist > 0.24) {
              fill = colorForBand(d.band);
            } else if (dist >= -0.18) {
              const energy = Math.exp(-Math.pow((dist - 0.03) / 0.11, 2));
              fill = energy > 0.26 ? pal.accent : dist > 0 ? colorForBand(d.band) : fill;
              r = baseR * (1 + 0.26 * energy);
            }
          }
        }

        ctx.fillStyle = fill;
        ctx.beginPath();
        ctx.arc(x, y, r, 0, Math.PI * 2);
        ctx.fill();
      }

      if (isRunning && isFull && activeIdx >= 0) {
        raf = requestAnimationFrame(draw);
      }
    };

    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  }, [dots, stages, running, compact, full, themeTick, hostRef]);

  return <canvas ref={canvasRef} className="block h-full w-full" aria-hidden="true" />;
}

function StageDotIcon({ status }: { status: TaskStageStatus }) {
  return (
    <svg width={16} height={16} viewBox="0 0 16 16" aria-hidden="true" className="shrink-0">
      {Array.from({ length: 25 }, (_, idx) => {
        const r = Math.floor(idx / 5);
        const c = idx % 5;
        const cx = 2 + c * 3;
        const cy = 2 + r * 3;
        if (status === "active") {
          return (
            <circle
              key={idx}
              cx={cx}
              cy={cy}
              r={0.96}
              className="ff-dot5-active"
              style={{ ["--d" as string]: c + r } as CSSProperties}
            />
          );
        }
        if (status === "done") {
          const order = CHECK_ORDER.indexOf(idx);
          if (order >= 0) {
            return (
              <circle
                key={idx}
                cx={cx}
                cy={cy}
                r={0.96}
                className="ff-dot5-check"
                style={{ ["--cd" as string]: order } as CSSProperties}
              />
            );
          }
          return <circle key={idx} cx={cx} cy={cy} r={0.96} fill="var(--task-dot-ghost)" />;
        }
        if (status === "fail") {
          return (
            <circle
              key={idx}
              cx={cx}
              cy={cy}
              r={0.96}
              fill={CROSS_SET.has(idx) ? "var(--task-fail)" : "var(--task-dot-ghost)"}
            />
          );
        }
        return <circle key={idx} cx={cx} cy={cy} r={0.96} fill="var(--task-dot-idle)" />;
      })}
    </svg>
  );
}

/** Unbroken vertical elastic Bezier spine: bows subtly toward active stage and snaps straight on completion. */
function ElasticSpine({ stages, phase }: { stages: TaskStageItem[]; phase: TaskStageCardProps["phase"] }) {
  const { full } = useKitMotion();
  const H = 200;
  const x0 = 4.5;
  const count = Math.max(2, stages.length);
  const stepSpan = H / (count - 1);

  const failIdx = stages.findIndex(s => s.status === "fail");
  const activeIdx = stages.findIndex(s => s.status === "active");
  const doneCount = stages.filter(s => s.status === "done").length;

  const trackD = `M ${x0} 0 L ${x0} ${H}`;

  if (failIdx >= 0) {
    const startY = Math.max(0, (failIdx - 1) * stepSpan);
    const endY = Math.min(H, failIdx * stepSpan);
    return (
      <svg className="ff-task-spine" viewBox={`0 0 14 ${H}`} preserveAspectRatio="none" aria-hidden="true">
        <path d={trackD} fill="none" stroke="var(--task-spine-track)" strokeWidth={1.5} strokeLinecap="round" />
        {startY > 0 ? (
          <path
            d={`M ${x0} 0 L ${x0} ${startY.toFixed(1)}`}
            fill="none"
            stroke="var(--task-spine-done)"
            strokeWidth={1.7}
            strokeLinecap="round"
          />
        ) : null}
        <path
          d={`M ${x0} ${startY.toFixed(1)} L ${x0} ${endY.toFixed(1)}`}
          fill="none"
          stroke="var(--task-fail)"
          strokeWidth={1.7}
          strokeLinecap="round"
        />
      </svg>
    );
  }

  let activeD = "";
  const isDone = phase === "done" || (doneCount === stages.length && stages.length > 0);
  if (isDone) {
    activeD = trackD;
  } else if (activeIdx >= 0) {
    const localP = typeof stages[activeIdx].progress === "number" ? stages[activeIdx].progress! : 0.6;
    const tip = Math.min(H, Math.max(16, activeIdx * stepSpan + localP * stepSpan * 0.78));
    if (!full || tip < 18 || tip >= H - 2) {
      activeD = `M ${x0} 0 L ${x0} ${tip.toFixed(1)}`;
    } else {
      const amp = 4.4;
      const halfWave = Math.min(18, tip * 0.42);
      const crestY = tip - halfWave;
      const startY = Math.max(0, crestY - halfWave);
      const topSpan = crestY - startY;
      const botSpan = tip - crestY;
      activeD =
        `M ${x0} 0 L ${x0} ${startY.toFixed(1)} ` +
        `C ${x0} ${(startY + topSpan * 0.5).toFixed(1)}, ${(x0 + amp).toFixed(2)} ${(crestY - topSpan * 0.45).toFixed(1)}, ${(x0 + amp).toFixed(2)} ${crestY.toFixed(1)} ` +
        `C ${(x0 + amp).toFixed(2)} ${(crestY + botSpan * 0.45).toFixed(1)}, ${x0} ${(tip - botSpan * 0.5).toFixed(1)}, ${x0} ${tip.toFixed(1)}`;
    }
  } else if (doneCount > 0) {
    const tip = Math.min(H, (doneCount - 1) * stepSpan);
    if (tip > 0) activeD = `M ${x0} 0 L ${x0} ${tip.toFixed(1)}`;
  }

  return (
    <svg className="ff-task-spine" viewBox={`0 0 14 ${H}`} preserveAspectRatio="none" aria-hidden="true">
      <path d={trackD} fill="none" stroke="var(--task-spine-track)" strokeWidth={1.5} strokeLinecap="round" />
      {activeD ? (
        <path
          d={activeD}
          fill="none"
          stroke={isDone ? "var(--task-good)" : "var(--task-accent)"}
          strokeWidth={1.7}
          strokeLinecap="round"
        />
      ) : null}
    </svg>
  );
}

/**
 * In-flow borderless dot-matrix task progress card embedded directly inside Helm pages.
 * Expands in-place while running, holds briefly on completion, and folds cleanly back to a
 * compact bar preserving the materialized miniature preview.
 */
export function TaskStageCard({
  title,
  badge,
  subtitle,
  layout = "update",
  phase,
  stages,
  surface = "inset",
  action,
  "data-task-stage": dataTag,
}: TaskStageCardProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const { full, fade } = useKitMotion();
  const [expanded, setExpanded] = useState(phase === "running" || phase === "fail");
  const inspectingRef = useRef(false);
  const pendingCollapseRef = useRef(false);
  const prevPhaseRef = useRef(phase);

  const dots = useMemo(() => buildDotBlueprint(layout, stages.length), [layout, stages.length]);

  useEffect(() => {
    const prev = prevPhaseRef.current;
    prevPhaseRef.current = phase;
    let timer: ReturnType<typeof setTimeout> | undefined;

    if (phase === "running" || phase === "fail") {
      inspectingRef.current = false;
      pendingCollapseRef.current = false;
      setExpanded(true);
    } else if (phase === "done" && prev === "running") {
      timer = setTimeout(() => {
        if (inspectingRef.current) {
          pendingCollapseRef.current = true;
          return;
        }
        setExpanded(false);
      }, 1050);
    } else if (phase === "idle" && prev === "running") {
      setExpanded(false);
    }

    return () => {
      if (timer) clearTimeout(timer);
    };
  }, [phase]);

  const canToggle = stages.length > 0 && phase !== "running";
  const panelTransition = full ? taskStage.panel : fade ? reducedFade : instant;
  const contentTransition = full ? taskStage.content : fade ? reducedFade : instant;

  const containerCls =
    surface === "card"
      ? "ff-task-stage flex min-w-0 flex-col overflow-hidden rounded-2xl bg-card shadow-card"
      : "ff-task-stage flex min-w-0 flex-col overflow-hidden rounded-xl bg-surface-2";
  const wellCls =
    surface === "card"
      ? "ff-task-well rounded-xl bg-surface-2"
      : "ff-task-well rounded-xl bg-card";

  return (
    <div
      ref={hostRef}
      data-task-stage={dataTag || layout}
      data-task-phase={phase}
      data-task-expanded={expanded || undefined}
      className={containerCls}
      onPointerLeave={() => {
        inspectingRef.current = false;
        if (pendingCollapseRef.current && phase === "done") {
          pendingCollapseRef.current = false;
          setExpanded(false);
        }
      }}
    >
      <AnimatePresence initial={false}>
        {expanded && stages.length > 0 ? (
          <motion.div
            key="workspace"
            initial={full ? { height: 0, opacity: 0 } : fade ? { opacity: 0 } : false}
            animate={full ? { height: "auto", opacity: 1 } : { opacity: 1 }}
            exit={full ? { height: 0, opacity: 0, transition: taskStage.panel.exit } : fade ? { opacity: 0, transition: reducedFade } : undefined}
            transition={panelTransition}
            className="overflow-hidden"
            onPointerMove={() => {
              if (phase === "running" || phase === "done") inspectingRef.current = true;
            }}
          >
            <motion.div
              initial={full ? { opacity: 0 } : false}
              animate={{ opacity: 1 }}
              exit={full ? { opacity: 0, transition: taskStage.content.exit } : undefined}
              transition={contentTransition}
              className="ff-task-workspace p-3 pb-1"
            >
              <div className={wellCls}>
                <div className="ff-task-sheet rounded-lg">
                  <DotMatrixCanvas dots={dots} stages={stages} running={phase === "running"} compact={false} hostRef={hostRef} />
                </div>
              </div>
              <div className="ff-task-timeline">
                <ElasticSpine stages={stages} phase={phase} />
                {stages.map(stage => {
                  const activeOrDone = stage.status === "active" || stage.status === "done" || stage.status === "fail";
                  return (
                    <div key={stage.id} data-stage-status={stage.status} className="ff-task-stage-row">
                      <span className="mt-0.5 flex items-center justify-center">
                        <StageDotIcon status={stage.status} />
                      </span>
                      <div className="flex min-w-0 flex-col">
                        <span className={"text-body font-medium leading-tight " + (activeOrDone ? "text-foreground" : "text-muted-foreground")}>
                          {stage.label}
                        </span>
                        {stage.detail ? (
                          <span
                            className={
                              "truncate font-mono text-micro leading-snug " +
                              (stage.status === "fail" ? "text-destructive" : "text-muted-foreground")
                            }
                          >
                            {stage.detail}
                          </span>
                        ) : null}
                      </div>
                      {stage.duration ? (
                        <span
                          className={
                            "shrink-0 font-mono text-micro tabular-nums " +
                            (stage.status === "fail" ? "text-destructive" : "text-muted-foreground")
                          }
                        >
                          {stage.duration}
                        </span>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            </motion.div>
          </motion.div>
        ) : null}
      </AnimatePresence>

      {/* Compact bar (native borderless tonal surface, zero nested wireframe boxes) */}
      <div className="flex min-h-14 flex-wrap items-center justify-between gap-3 px-3.5 py-2.5">
        <div className="flex min-w-0 flex-1 items-center gap-3">
          {!expanded ? (
            <button
              type="button"
              disabled={!canToggle}
              onClick={() => { if (canToggle) setExpanded(true); }}
              aria-label={canToggle ? "展开执行明细" : title}
              className={"ff-task-thumb rounded-lg outline-none focus-visible:ring-1 focus-visible:ring-ring " + (canToggle ? "cursor-pointer" : "cursor-default")}
            >
              <DotMatrixCanvas dots={dots} stages={stages} running={false} compact hostRef={hostRef} />
            </button>
          ) : null}
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex min-w-0 items-baseline gap-2">
              <button
                type="button"
                disabled={!canToggle}
                onClick={() => { if (canToggle) setExpanded(v => !v); }}
                className={"truncate text-left text-body font-semibold text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring " + (canToggle ? "cursor-pointer" : "cursor-default")}
              >
                {title}
              </button>
              {badge ? <span className="shrink-0 font-mono text-micro text-muted-foreground">{badge}</span> : null}
            </div>
            <span className="truncate text-caption text-muted-foreground tabular-nums">{subtitle}</span>
          </div>
        </div>
        {action ? <div className="flex shrink-0 flex-wrap items-center gap-2">{action}</div> : null}
      </div>
    </div>
  );
}
