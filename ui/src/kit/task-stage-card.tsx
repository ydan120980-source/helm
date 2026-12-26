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
import { mixRgb, parseColor, rgbaStr } from "@ui/design/canvas-color";
import { instant, reducedFade, taskStage } from "@ui/design/motion";
import { AgentMark } from "./agent-mark";
import { subscribeBodyClass } from "./body-class";
import { useKitMotion } from "./motion-mode";

export type TaskStageStatus = "pending" | "active" | "done" | "warn" | "fail";
export type TaskStageLayout = "update" | "governance" | "sync" | "agent";
export type TaskPriorityTone = "urgent" | "warn" | "high" | "normal" | "ok";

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
const FULL_COLS = 19;
const FULL_ROWS = 19;
const MINI_COLS = 11;
const MINI_ROWS = 11;
const DOT_FRAME_MIN_MS = 32;

interface DotPoint {
  c: number;
  r: number;
  band: number;
  heroHint: boolean;
  u: number;
}

interface DotBlueprint {
  cols: number;
  rows: number;
  points: DotPoint[];
}

function finalizeBlueprint(
  cols: number,
  rows: number,
  raw: { c: number; r: number; band: number; heroHint: boolean }[],
  bandCount: number,
): DotBlueprint {
  const safeBands = Math.max(1, bandCount);
  const mapped = raw.map(d => ({
    ...d,
    band: Math.min(safeBands - 1, Math.floor((d.band * safeBands) / 4)),
  }));
  const ranges = Array.from({ length: safeBands }, () => ({ min: Infinity, max: -Infinity }));
  for (const d of mapped) {
    const proj = d.c * 0.68 + d.r * 0.32;
    if (proj < ranges[d.band].min) ranges[d.band].min = proj;
    if (proj > ranges[d.band].max) ranges[d.band].max = proj;
  }
  const points = mapped.map(d => {
    const span = Math.max(1, ranges[d.band].max - ranges[d.band].min);
    return { ...d, u: (d.c * 0.68 + d.r * 0.32 - ranges[d.band].min) / span };
  });
  return { cols, rows, points };
}

/**
 * Balanced square 19×19 (full) and 11×11 (mini) monochrome geometric dot-matrix emblems
 * (governance shield, update release tray, sync telemetry cloud, agent hex core) designed to
 * fill the soft tonal well harmoniously without tall empty voids.
 */
function buildDotBlueprint(layout: TaskStageLayout, bandCount: number, compact = false): DotBlueprint {
  const raw: { c: number; r: number; band: number; heroHint: boolean }[] = [];

  if (compact) {
    for (let r = 0; r < MINI_ROWS; r++) {
      for (let c = 0; c < MINI_COLS; c++) {
        let on = false;
        let band = 0;
        let heroHint = false;

        if (layout === "governance") {
          const dx = Math.abs(c - 5);
          const halfW = r <= 4 ? 4 : r === 5 ? 4 : r === 6 ? 3 : r === 7 ? 2 : r === 8 ? 1 : 0;
          const outline = r >= 1 && r <= 9 && ((r === 1 && dx <= 4) || (r > 1 && dx === halfW));
          const check = (r === 5 && c === 3) || (r === 6 && c === 4) || (r === 7 && c === 5) || (r === 5 && c === 6) || (r === 4 && c === 7);
          if (check) {
            on = true;
            band = 2;
            heroHint = true;
          } else if (outline) {
            on = true;
            band = r <= 4 ? 0 : 1;
          }
        } else if (layout === "update") {
          const shaft = c === 5 && r >= 1 && r <= 6;
          const head = (r === 5 && (c === 3 || c === 7)) || (r === 6 && (c === 4 || c === 6));
          const tray = (r === 9 && c >= 2 && c <= 8) || (r === 8 && (c === 2 || c === 8));
          if (shaft || head) {
            on = true;
            band = 1;
            heroHint = true;
          } else if (tray) {
            on = true;
            band = 2;
          }
        } else if (layout === "sync") {
          const top = r === 3 && c >= 4 && c <= 6;
          const mid = r === 4 && (c === 3 || c === 7);
          const body = r >= 5 && r <= 7 && (c === 2 || c === 8 || r === 7 && c >= 2 && c <= 8);
          const arrow = (c === 5 && r >= 5 && r <= 8) || (r === 6 && (c === 4 || c === 6));
          if (arrow) {
            on = true;
            band = 2;
            heroHint = true;
          } else if (top || mid || body) {
            on = true;
            band = r <= 4 ? 0 : 1;
          }
        } else {
          const dist = Math.hypot(c - 5, r - 5);
          if (dist <= 1.3) {
            on = true;
            band = 2;
            heroHint = true;
          } else if (dist >= 3.2 && dist <= 4.3) {
            on = true;
            band = r <= 5 ? 0 : 1;
          }
        }

        if (on) raw.push({ c, r, band, heroHint });
      }
    }
    return finalizeBlueprint(MINI_COLS, MINI_ROWS, raw, bandCount);
  }

  for (let r = 0; r < FULL_ROWS; r++) {
    for (let c = 0; c < FULL_COLS; c++) {
      let on = false;
      let band = 0;
      let heroHint = false;

      if (layout === "governance") {
        // Full-frame symmetric geometric Shield (rows 1..17) + bold centered Checkmark
        const cx = 9;
        const dx = Math.abs(c - cx);
        const halfW =
          r <= 7 ? 7 : r === 8 ? 6.7 : r === 9 ? 6.2 : r === 10 ? 5.6 : r === 11 ? 4.9 : r === 12 ? 4.1 : r === 13 ? 3.2 : r === 14 ? 2.3 : r === 15 ? 1.4 : r === 16 ? 0.6 : -1;
        const topEdge = (r === 1 || r === 2) && dx <= 7;
        const sideEdge = r > 2 && r <= 16 && dx <= halfW && dx >= Math.max(0, halfW - 1.35);
        const check =
          (r === 9 && (c === 6 || c === 7)) ||
          (r === 10 && (c === 7 || c === 8)) ||
          (r === 11 && (c === 8 || c === 9)) ||
          (r === 10 && (c === 9 || c === 10)) ||
          (r === 9 && (c === 10 || c === 11)) ||
          (r === 8 && (c === 11 || c === 12)) ||
          (r === 7 && (c === 12 || c === 13));
        if (check) {
          on = true;
          band = 3;
          heroHint = true;
        } else if (topEdge) {
          on = true;
          band = 0;
        } else if (sideEdge) {
          on = true;
          band = r <= 10 ? 1 : 2;
        }
      } else if (layout === "update") {
        // Pure SF-style downward arrow (rows 2..11) dropping cleanly into an open dock tray (rows 12..16)
        const shaft = (c === 8 || c === 9 || c === 10) && r >= 2 && r <= 9 && (c === 9 || r >= 3);
        const head =
          (r === 8 && (c === 5 || c === 6 || c === 12 || c === 13)) ||
          (r === 9 && (c === 6 || c === 7 || c === 11 || c === 12)) ||
          (r === 10 && (c === 7 || c === 8 || c === 9 || c === 10 || c === 11)) ||
          (r === 11 && (c === 8 || c === 9 || c === 10)) ||
          (r === 12 && c === 9);
        const trayWall = r >= 12 && r <= 16 && (c === 2 || c === 3 || c === 15 || c === 16);
        const trayBase = (r === 15 || r === 16) && c >= 2 && c <= 16;
        if (head) {
          on = true;
          band = 1;
          heroHint = true;
        } else if (shaft) {
          on = true;
          band = 0;
          heroHint = true;
        } else if (trayWall || trayBase) {
          on = true;
          band = r >= 15 ? 3 : 2;
        }
      } else if (layout === "sync") {
        // Minimalist cloud silhouette (rows 2..11) with crisp upward transfer arrow + local↔remote parity rails (rows 14..17)
        const topDome = Math.hypot(c - 9, (r - 6.2) * 1.15) <= 3.9 && r <= 7;
        const leftLobe = Math.hypot(c - 5.2, (r - 8.2) * 1.1) <= 3.1 && r <= 11;
        const rightLobe = Math.hypot(c - 12.8, (r - 8.2) * 1.1) <= 3.1 && r <= 11;
        const flatBase = r >= 7 && r <= 10 && c >= 4 && c <= 14;
        const cloudBody = topDome || leftLobe || rightLobe || flatBase;
        const upArrow =
          (c === 9 && r >= 6 && r <= 10) ||
          (r === 7 && (c === 7 || c === 8 || c === 10 || c === 11)) ||
          (r === 6 && (c === 8 || c === 10));
        const leftNode = r >= 14 && r <= 16 && c >= 3 && c <= 5;
        const rightNode = r >= 14 && r <= 16 && c >= 13 && c <= 15;
        const bridgeDots = r === 15 && (c === 7 || c === 9 || c === 11);
        if (upArrow) {
          on = true;
          band = 2;
          heroHint = true;
        } else if (cloudBody) {
          on = true;
          band = r <= 6 ? 0 : 1;
        } else if (leftNode || rightNode || bridgeDots) {
          on = true;
          band = 3;
        }
      } else {
        // Agent geometric ring + inner pulse core + 4 orbital satellites
        const dist = Math.hypot(c - 9, r - 9);
        const outerRing = dist >= 6.1 && dist <= 7.5;
        const core = dist <= 2.3;
        const cardinal =
          ((c === 9 && (r === 1 || r === 17)) || (r === 9 && (c === 1 || c === 17)));
        if (core) {
          on = true;
          band = 2;
          heroHint = true;
        } else if (outerRing) {
          on = true;
          band = r <= 9 ? 0 : 1;
        } else if (cardinal) {
          on = true;
          band = 3;
        }
      }

      if (on) raw.push({ c, r, band, heroHint });
    }
  }

  return finalizeBlueprint(FULL_COLS, FULL_ROWS, raw, bandCount);
}

/**
 * Low-overhead domain dot-matrix visualizer:
 * - Pauses automatically when scrolled offscreen (IntersectionObserver) or when the window is hidden.
 * - Caps active wave redraws to ~30fps (never burns 300fps on high-refresh monitors) and halts RAF at rest (0% idle CPU).
 */
function DotMatrixCanvas({
  blueprint,
  stages,
  running,
  compact,
  hostRef,
}: {
  blueprint: DotBlueprint;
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
  const wakeRef = useRef<(() => void) | null>(null);

  const animRef = useRef<{
    blueprint: DotBlueprint | null;
    dotDone: Float32Array;
    dotEnergy: Float32Array;
    dotFail: Float32Array;
    smoothProgress: number;
    lastActiveIdx: number;
    waveClock: number;
    lastNow: number;
    lastDrawNow: number;
  }>({
    blueprint: null,
    dotDone: new Float32Array(0),
    dotEnergy: new Float32Array(0),
    dotFail: new Float32Array(0),
    smoothProgress: 0,
    lastActiveIdx: -1,
    waveClock: 0,
    lastNow: 0,
    lastDrawNow: 0,
  });

  const [isDark, setIsDark] = useState(() => document.body.classList.contains("dark"));
  useEffect(
    () =>
      subscribeBodyClass(() => {
        const nextDark = document.body.classList.contains("dark");
        setIsDark(prev => (prev === nextDark ? prev : nextDark));
      }),
    [],
  );

  useEffect(() => {
    const canvas = canvasRef.current;
    const host = hostRef.current;
    if (!canvas || !host) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const cs = getComputedStyle(host);
    const tok = (name: string) => cs.getPropertyValue(name).trim();
    const pal = {
      idle: parseColor(tok("--task-dot-idle"), { r: 80, g: 84, b: 94, a: 0.45 }),
      hero: parseColor(tok("--task-dot-hero"), { r: 120, g: 126, b: 140, a: 0.65 }),
      accent: parseColor(tok("--task-accent"), { r: 81, g: 129, b: 251, a: 1 }),
      done: parseColor(tok("--task-good"), { r: 107, g: 196, b: 140, a: 1 }),
      fail: parseColor(tok("--task-fail"), { r: 224, g: 108, b: 108, a: 1 }),
      bands: [
        parseColor(tok("--task-band-0"), { r: 180, g: 196, b: 224, a: 0.92 }),
        parseColor(tok("--task-band-1"), { r: 94, g: 160, b: 255, a: 0.96 }),
        parseColor(tok("--task-band-2"), { r: 163, g: 166, b: 179, a: 0.92 }),
        parseColor(tok("--task-band-3"), { r: 131, g: 134, b: 148, a: 0.96 }),
      ],
    };
    const colorForBand = (band: number) => pal.bands[Math.min(band, pal.bands.length - 1)] || pal.bands[2];

    const dots = blueprint.points;
    const anim = animRef.current;
    if (anim.blueprint !== blueprint || anim.dotDone.length !== dots.length) {
      const list = stagesRef.current;
      anim.blueprint = blueprint;
      anim.dotDone = new Float32Array(dots.length);
      anim.dotEnergy = new Float32Array(dots.length);
      anim.dotFail = new Float32Array(dots.length);
      for (let i = 0; i < dots.length; i++) {
        const st = list[dots[i].band]?.status ?? "pending";
        anim.dotDone[i] = st === "done" ? 1 : 0;
        anim.dotFail[i] = st === "fail" ? 1 : 0;
        anim.dotEnergy[i] = 0;
      }
      anim.lastNow = 0;
      anim.lastDrawNow = 0;
    }

    let raf = 0;
    let alive = true;
    let inView = true;
    let layoutDirty = true;
    let w = compact ? 28 : 112;
    let h = compact ? 34 : 164;
    let dpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
    let pitch = 4;
    let baseR = 1;
    let xs = new Float32Array(dots.length);
    let ys = new Float32Array(dots.length);

    const syncGeometry = () => {
      const rect = canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return false;
      const nextW = Math.max(compact ? 22 : 84, Math.round(rect.width));
      const nextH = Math.max(compact ? 28 : 112, Math.round(rect.height));
      const nextDpr = Math.max(1, Math.min(2, window.devicePixelRatio || 1));
      const pxW = Math.round(nextW * nextDpr);
      const pxH = Math.round(nextH * nextDpr);
      if (layoutDirty || canvas.width !== pxW || canvas.height !== pxH || nextW !== w || nextH !== h || nextDpr !== dpr) {
        w = nextW;
        h = nextH;
        dpr = nextDpr;
        if (canvas.width !== pxW || canvas.height !== pxH) {
          canvas.width = pxW;
          canvas.height = pxH;
        }
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        const padX = compact ? 3 : 10;
        const padY = compact ? 3 : 10;
        pitch = Math.min(
          (w - padX * 2) / Math.max(1, blueprint.cols - 1),
          (h - padY * 2) / Math.max(1, blueprint.rows - 1),
        );
        const offsetX = (w - pitch * (blueprint.cols - 1)) * 0.5;
        const offsetY = (h - pitch * (blueprint.rows - 1)) * 0.5;
        baseR = Math.max(compact ? 0.95 : 1.45, pitch * (compact ? 0.36 : 0.33));
        if (xs.length !== dots.length) {
          xs = new Float32Array(dots.length);
          ys = new Float32Array(dots.length);
        }
        for (let i = 0; i < dots.length; i++) {
          xs[i] = Math.round((offsetX + dots[i].c * pitch) * dpr) / dpr;
          ys[i] = Math.round((offsetY + dots[i].r * pitch) * dpr) / dpr;
        }
        layoutDirty = false;
      }
      return true;
    };

    const draw = (now: number) => {
      raf = 0;
      if (!alive || !inView || document.hidden) {
        anim.lastNow = 0;
        return;
      }
      if (!syncGeometry()) {
        anim.lastNow = 0;
        return;
      }

      const list = stagesRef.current;
      const isRunning = runningRef.current;
      const isFull = fullRef.current;
      const activeIdx = list.findIndex(s => s.status === "active");

      // Pace continuous animation at ~30fps so 240Hz/300Hz monitors never over-draw canvas frames.
      if (anim.lastDrawNow > 0 && now - anim.lastDrawNow < DOT_FRAME_MIN_MS && isRunning && activeIdx >= 0) {
        raf = requestAnimationFrame(draw);
        return;
      }
      anim.lastDrawNow = now;

      const dt = anim.lastNow > 0 ? Math.min(0.08, Math.max(0.008, (now - anim.lastNow) / 1000)) : 1 / 30;
      anim.lastNow = now;

      const activeItem = activeIdx >= 0 ? list[activeIdx] : null;
      if (activeIdx !== anim.lastActiveIdx) {
        anim.lastActiveIdx = activeIdx;
        if (activeIdx >= 0) {
          const initP = activeItem && typeof activeItem.progress === "number" ? Math.max(0, Math.min(1, activeItem.progress)) : 0;
          anim.smoothProgress = Math.min(anim.smoothProgress, initP);
        }
      }

      if (isRunning && isFull && activeIdx >= 0) {
        anim.waveClock = (anim.waveClock + dt * 0.5) % 1;
      }

      const hasExplicitProgress = Boolean(activeItem && typeof activeItem.progress === "number");
      const targetProgress = hasExplicitProgress ? Math.max(0, Math.min(1, activeItem!.progress!)) : 0;
      const progressRate = 1 - Math.exp(-dt * 5.2);
      if (hasExplicitProgress) {
        anim.smoothProgress += (targetProgress - anim.smoothProgress) * progressRate;
      } else {
        anim.smoothProgress = anim.waveClock;
      }

      const frontierPos = hasExplicitProgress ? anim.smoothProgress * 1.06 : -1;
      const sweepPos = -0.22 + anim.waveClock * 1.48;
      const dotRate = isFull ? 1 - Math.exp(-dt * 8.5) : 1;
      const energyRate = isFull ? 1 - Math.exp(-dt * 11) : 1;

      ctx.clearRect(0, 0, w, h);

      let settled = true;
      const allDone = !isRunning && list.length > 0 && list.every(s => s.status === "done");
      for (let i = 0; i < dots.length; i++) {
        const d = dots[i];
        const st = list[d.band]?.status ?? "pending";
        const baseColor = d.heroHint ? pal.hero : pal.idle;
        const rawBandColor = colorForBand(d.band);
        // Keep outer frame crisp silver-graphite; softly tint only the focal hero glyph on full completion.
        const bandColor = allDone && d.heroHint ? mixRgb(rawBandColor, pal.done, 0.78) : rawBandColor;

        let targetDone = 0;
        let targetEnergy = 0;
        let targetFail = 0;

        if (st === "fail") {
          targetFail = 1;
        } else if (st === "done") {
          targetDone = 1;
        } else if (st === "active") {
          if (!isFull) {
            targetEnergy = 0.85;
          } else if (hasExplicitProgress) {
            const behindFrontier = frontierPos - d.u;
            const fillLevel = Math.max(0, Math.min(1, (behindFrontier + 0.08) / 0.16));
            targetDone = fillLevel;
            const frontierGlow = Math.exp(-Math.pow((behindFrontier - 0.02) / 0.13, 2)) * 0.92;
            const sweepGlow = Math.exp(-Math.pow((sweepPos - d.u) / 0.18, 2)) * (fillLevel > 0.5 ? 0.55 : 0.85);
            targetEnergy = Math.max(frontierGlow, sweepGlow);
          } else {
            const dist = sweepPos - d.u;
            targetDone = Math.max(0, Math.min(1, (dist - 0.06) / 0.24)) * 0.72;
            targetEnergy = Math.exp(-Math.pow((dist - 0.02) / 0.16, 2));
          }
        }

        const nextDone = anim.dotDone[i] + (targetDone - anim.dotDone[i]) * dotRate;
        const nextEnergy = anim.dotEnergy[i] + (targetEnergy - anim.dotEnergy[i]) * energyRate;
        const nextFail = anim.dotFail[i] + (targetFail - anim.dotFail[i]) * dotRate;

        if (
          Math.abs(targetDone - nextDone) > 0.01 ||
          Math.abs(targetEnergy - nextEnergy) > 0.01 ||
          Math.abs(targetFail - nextFail) > 0.01
        ) {
          settled = false;
        }

        anim.dotDone[i] = Math.abs(targetDone - nextDone) <= 0.005 ? targetDone : nextDone;
        anim.dotEnergy[i] = Math.abs(targetEnergy - nextEnergy) <= 0.005 ? targetEnergy : nextEnergy;
        anim.dotFail[i] = Math.abs(targetFail - nextFail) <= 0.005 ? targetFail : nextFail;

        let color = mixRgb(baseColor, bandColor, anim.dotDone[i]);
        if (anim.dotEnergy[i] > 0.01) {
          color = mixRgb(color, pal.accent, Math.min(1, anim.dotEnergy[i]));
        }
        if (anim.dotFail[i] > 0.01) {
          color = mixRgb(color, pal.fail, anim.dotFail[i]);
        }
        const r = baseR * (1 + 0.2 * anim.dotEnergy[i]);

        ctx.fillStyle = rgbaStr(color);
        ctx.beginPath();
        ctx.arc(xs[i], ys[i], r, 0, Math.PI * 2);
        ctx.fill();
      }

      const keepSpinning = isFull && ((isRunning && activeIdx >= 0) || !settled);
      if (keepSpinning) {
        raf = requestAnimationFrame(draw);
      } else {
        anim.lastNow = 0;
      }
    };

    const wake = () => {
      if (!alive || raf || !inView || document.hidden) return;
      anim.lastDrawNow = 0;
      raf = requestAnimationFrame(draw);
    };
    wakeRef.current = wake;

    const markResize = () => {
      layoutDirty = true;
      wake();
    };
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(markResize) : null;
    ro?.observe(canvas);
    const io = typeof IntersectionObserver !== "undefined"
      ? new IntersectionObserver(entries => {
          const latest = entries[entries.length - 1];
          if (latest) inView = latest.isIntersecting;
          if (inView) wake();
        })
      : null;
    io?.observe(canvas);
    const onVis = () => {
      if (!document.hidden) wake();
    };
    document.addEventListener("visibilitychange", onVis);

    wake();
    return () => {
      alive = false;
      wakeRef.current = null;
      if (raf) cancelAnimationFrame(raf);
      ro?.disconnect();
      io?.disconnect();
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [blueprint, compact, full, isDark, hostRef]);

  useEffect(() => {
    wakeRef.current?.();
  }, [stages, running]);

  return <canvas ref={canvasRef} className="block h-full w-full" aria-hidden="true" />;
}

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
            clipPath: `inset(0 ${100 - clamped}% 0 0 round 9999px)`,
          }}
        />
      </div>
      {showPercent ? <span className="ff-agent-pct tabular-nums">{`${clamped}%`}</span> : null}
    </div>
  );
}

/** Concentric solid core dot wrapped in a GPU-composited rotating 265° active arc + subtle halo. */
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
        <circle cx="8" cy="8" r="2.4" className="ff-agent-spinner-core" />
      </svg>
      <svg viewBox="0 0 16 16" width={size} height={size} fill="none" className="ff-agent-spinner-svg ff-agent-spinner-rot">
        <circle
          cx="8"
          cy="8"
          r="5.6"
          className="ff-agent-spinner-arc"
          strokeDasharray="24 12"
          strokeLinecap="round"
        />
      </svg>
    </span>
  );
}

/** Curved AffectUI cubic-Bézier sub-agent connector spanning the full 48px row height seamlessly. */
export function AgentSubagentConnector({
  active = false,
  isLast = false,
}: {
  active?: boolean;
  isLast?: boolean;
}) {
  return (
    <svg
      width={20}
      height={48}
      viewBox="0 0 20 48"
      fill="none"
      aria-hidden="true"
      className="ff-agent-branch-svg shrink-0"
      data-active={active ? "true" : undefined}
    >
      <path
        d={isLast ? "M 8 -6 L 8 15 C 8 22, 12 24, 17 24" : "M 8 -6 L 8 54 M 8 15 C 8 22, 12 24, 17 24"}
        className="ff-agent-branch-seg"
        data-state={active ? "active" : "done"}
        data-curved="true"
      />
      <circle
        cx={17}
        cy={24}
        r={2.2}
        className={active ? "ff-agent-node-core" : "ff-agent-branch-dot"}
      />
    </svg>
  );
}

/** 3-bar ascending signal glyph used for Priority / Urgency indicators (matches video's Urgent icon). */
export function AgentSignalBars({ tone = "normal" }: { tone?: TaskPriorityTone }) {
  const activeBars = tone === "urgent" ? 3 : tone === "warn" ? 2 : tone === "high" ? 2 : tone === "ok" ? 3 : 1;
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
  decorative = false,
}: {
  items: TaskAgentChip[];
  size?: number;
  max?: number;
  decorative?: boolean;
}) {
  if (!items.length) return null;
  const shown = items.slice(0, max);
  const extra = items.length - shown.length;
  return (
    <span
      className="ff-agent-avatar-stack"
      data-compact={size <= 18 ? "true" : undefined}
      aria-hidden={decorative ? "true" : undefined}
      title={decorative ? undefined : shown.map(i => i.label || i.agent || i.id).join("、")}
    >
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
    </span>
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
    } else if (s.status === "warn") {
      score += 0.8;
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
            next.stage.status === "fail"
              ? "fail"
              : next.stage.status === "active"
                ? "active"
                : node.stage.status === "done" && next.stage.status === "done"
                  ? "done"
                  : "pending";
          return (
            <path
              key={`seg-${node.stage.id}-${next.stage.id}`}
              d={d}
              className="ff-agent-spine-seg"
              data-state={segState}
              data-all-done={phase === "done" ? "true" : undefined}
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
          if (stage.status === "warn") {
            return <circle key={`node-${stage.id}`} cx={x} cy={cy} r={3.3} className="ff-agent-node-warn" />;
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
          const isWarn = stage.status === "warn";
          const isFail = stage.status === "fail";
          const liveDetail = isActive ? (stage.liveText || stage.detail || null) : null;
          const inlineDetail = isActive
            ? (liveDetail && liveDetail !== stage.label ? liveDetail : null)
            : (stage.detail && stage.detail !== stage.label ? stage.detail : null);
          const swapKey = `${stage.id}:${stage.status}:${inlineDetail ?? stage.label}`;

          const renderRowContent = (shimmerActive: boolean) => (
            <span
              className="ff-agent-step-text"
              data-has-detail={inlineDetail ? "true" : undefined}
              title={inlineDetail ? `${stage.label} · ${inlineDetail}` : stage.label}
            >
              {isActive ? (
                <AgentShimmerText
                  text={stage.label}
                  active={shimmerActive}
                  className={"ff-agent-step-label min-w-0 truncate text-caption font-medium" + (shimmerActive ? "" : " text-foreground")}
                />
              ) : (
                <span
                  className={
                    "ff-agent-step-label min-w-0 truncate text-caption " +
                    (isFail
                      ? "font-medium text-destructive"
                      : isWarn
                        ? "font-medium text-foreground"
                        : isDone
                          ? "text-foreground/90"
                          : "text-muted-foreground")
                  }
                >
                  {stage.label}
                </span>
              )}
              {inlineDetail ? (
                <span
                  className={
                    "ff-agent-step-detail truncate text-micro " +
                    (isFail
                      ? "text-destructive"
                      : isWarn
                        ? "text-warn-text"
                        : "text-muted-foreground")
                  }
                >
                  <span className="ff-agent-step-sep" aria-hidden="true">{"· "}</span>
                  {inlineDetail}
                </span>
              ) : null}
            </span>
          );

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
                      <motion.div
                        key={swapKey}
                        initial={{ opacity: 0, y: 4 }}
                        animate={{ opacity: 1, y: 0 }}
                        exit={{ opacity: 0, y: -4 }}
                        transition={taskStage.stepSwap}
                        className="min-w-0"
                      >
                        {renderRowContent(phase === "running")}
                      </motion.div>
                    </AnimatePresence>
                  ) : (
                    renderRowContent(false)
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
  const hostRef = useRef<HTMLDivElement>(null);
  const { mode, full, fade } = useKitMotion();
  const off = mode === "off";
  const bodyId = useId();
  const [uncontrolledCollapsed, setUncontrolledCollapsed] = useState(defaultCollapsed);
  const isCollapsed = controlledCollapsed ?? uncontrolledCollapsed;
  const fullBlueprint = useMemo(() => buildDotBlueprint(layout, stages.length, false), [layout, stages.length]);
  const miniBlueprint = useMemo(() => buildDotBlueprint(layout, stages.length, true), [layout, stages.length]);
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
      ref={hostRef}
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
          {isCollapsed && stages.length > 0 ? (
            <span className="ff-agent-thumb" data-phase={phase}>
              <DotMatrixCanvas blueprint={miniBlueprint} stages={stages} running={phase === "running"} compact hostRef={hostRef} />
            </span>
          ) : (
            <span className="ff-agent-emblem" data-phase={phase}>
              {icon ?? <DomainEmblem layout={layout} />}
            </span>
          )}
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
              aria-expanded={!isCollapsed}
              aria-controls={bodyId}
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
              <div className={stages.length > 0 ? "ff-agent-workspace" : "flex min-w-0 flex-col gap-3"}>
                {stages.length > 0 ? (
                  <div className="ff-agent-matrix-well" data-task-matrix={layout}>
                    <DotMatrixCanvas
                      blueprint={fullBlueprint}
                      stages={stages}
                      running={phase === "running"}
                      compact={false}
                      hostRef={hostRef}
                    />
                  </div>
                ) : null}

                <div className="ff-agent-main-col">
                  {stages.length > 0 ? (
                    <AgentStageTimeline stages={stages} phase={phase} fullMotion={full} />
                  ) : null}

                  {/* Clean Borderless Metadata Strip: horizontal on wide cards, stacked 2-row on narrow cards */}
                  <div className="ff-agent-meta-grid" data-task-meta>
                    <div className="ff-agent-meta-item">
                      <span className="ff-agent-meta-key">{"状态"}</span>
                      <span className="ff-agent-meta-val">
                        <AgentSignalBars tone={effectivePriority.tone} />
                        <span className="font-medium text-foreground">{effectivePriority.label}</span>
                        {subtitle && subtitle.trim() !== effectivePriority.label.trim() ? (
                          <span className="truncate text-micro text-muted-foreground">{" · " + subtitle}</span>
                        ) : null}
                      </span>
                    </div>

                    <div className="ff-agent-meta-item ff-agent-meta-runtime">
                      <span className="ff-agent-meta-key">{"耗时"}</span>
                      <span className="ff-agent-meta-val tabular-nums">
                        <IconClock size={13} stroke={1.8} className="ff-agent-clock-icon" aria-hidden="true" />
                        <span className={runtimeLabel ? "font-medium text-foreground" : "text-muted-foreground"}>
                          {runtimeLabel ?? "—"}
                        </span>
                      </span>
                    </div>
                  </div>

                  {/* Bottom Borderless Pill Chips + Action Controls */}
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
                      {action ? <div className="ff-agent-action-row">{action}</div> : null}
                    </div>
                  ) : null}
                </div>
              </div>
            </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </div>
  );
}
