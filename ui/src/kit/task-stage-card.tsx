import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { instant, reducedFade, taskStage } from "@ui/design/motion";
import { mixRgb, parseColor, rgbaStr, TASK_SHEET_FALLBACK } from "@ui/design/canvas-color";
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

const FULL_COLS = 28;
const FULL_ROWS = 36;
const MINI_COLS = 11;
const MINI_ROWS = 14;
const CHECK_ORDER = [10, 16, 12, 8, 4];
const CROSS_SET = new Set([6, 8, 12, 16, 18]);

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
  bandCount: number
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
 * Three completely distinct domain dot-matrix emblems (governance shield & gates,
 * update release package & download arrow, sync local-bars → filter → cloud mirror)
 * with both full-size (28×36) and dedicated crisp thumbnail (11×14) blueprints.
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
          // Shield & gate checks
          if (r === 1 && ((c >= 1 && c <= 3) || (c >= 6 && c <= 9))) {
            band = 0;
            on = true;
          } else if (r >= 3 && r <= 9) {
            band = 1;
            heroHint = true;
            const dx = Math.abs(c - 5);
            const halfW = r <= 5 ? 3 : r === 6 ? 3 : r === 7 ? 2 : r === 8 ? 1 : 0;
            const outline = (r === 3 && dx <= 3) || (r > 3 && dx === halfW);
            const check = (r === 6 && c === 4) || (r === 7 && c === 5) || (r === 5 && c === 6);
            on = outline || check;
          } else if (r === 11 && (c === 2 || (c >= 4 && c <= 8))) {
            band = 2;
            on = true;
          } else if (r === 12 && c >= 2 && c <= 8) {
            band = 3;
            on = true;
          }
        } else if (layout === "update") {
          // Release beacon + downward download arrow into tray + verify diamond
          if (r === 1 && c >= 3 && c <= 7) {
            band = 0;
            on = true;
          } else if (r >= 3 && r <= 9) {
            band = 1;
            heroHint = true;
            const shaft = c === 5 && r >= 3 && r <= 7;
            const head = (r === 6 && (c === 3 || c === 7)) || (r === 7 && (c === 4 || c === 6));
            const tray = (r === 9 && c >= 2 && c <= 8) || (r === 8 && (c === 2 || c === 8));
            on = shaft || head || tray;
          } else if (r === 11 && (c === 3 || c === 5 || c === 7)) {
            band = 2;
            on = true;
          } else if (r === 12 && c >= 3 && c <= 7) {
            band = 3;
            on = true;
          }
        } else {
          // Sync: local bars → filter line → cloud arc → mirrored parity nodes
          if (r >= 1 && r <= 3) {
            band = 0;
            on = (c === 2 && r >= 2) || (c === 4 && r >= 1) || (c === 6 && r >= 2) || (c === 8 && r >= 1);
          } else if (r === 5 && (c === 2 || c === 4 || c === 6 || c === 8)) {
            band = 1;
            on = true;
          } else if (r >= 7 && r <= 10) {
            band = 2;
            heroHint = true;
            const top = r === 7 && c >= 4 && c <= 6;
            const mid = r === 8 && (c === 3 || c === 7 || c === 5);
            const bot = r === 9 && c >= 2 && c <= 8 && c !== 5;
            const base = r === 10 && c >= 2 && c <= 8;
            on = top || mid || bot || base;
          } else if (r === 12 && (c === 2 || c === 3 || c === 5 || c === 7 || c === 8)) {
            band = 3;
            on = true;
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
        // Band 0 (rows 2..6): Git branch fork + workspace scan header
        if (r >= 2 && r <= 6) {
          band = 0;
          const forkStem = c === 4 && r >= 2 && r <= 6;
          const forkBranch = (r === 2 && c === 7) || (r === 3 && c === 7) || (r === 4 && (c === 5 || c === 6));
          const scanLines =
            (r === 3 && c >= 11 && c <= 21) ||
            (r === 5 && ((c >= 11 && c <= 16) || (c >= 18 && c <= 23)));
          const beacon = (r === 3 || r === 4) && (c === 24 || c === 25);
          on = forkStem || forkBranch || scanLines || beacon;
        }
        // Band 1 (rows 9..21): Crisp geometric Security Shield with inner checkmark
        else if (r >= 9 && r <= 21) {
          band = 1;
          heroHint = true;
          const cx = 13.5;
          const dx = Math.abs(c - cx);
          const halfW =
            r <= 14
              ? 7.5
              : r === 15
                ? 7.0
                : r === 16
                  ? 6.2
                  : r === 17
                    ? 5.2
                    : r === 18
                      ? 4.0
                      : r === 19
                        ? 2.8
                        : r === 20
                          ? 1.6
                          : 0.6;
          const topEdge = (r === 9 || r === 10) && dx <= 7.5;
          const sideEdge = r > 10 && dx <= halfW && dx >= Math.max(0, halfW - 1.55);
          const checkLeft = (r === 15 && (c === 10 || c === 11)) || (r === 16 && (c === 11 || c === 12)) || (r === 17 && (c === 12 || c === 13));
          const checkRight =
            (r === 16 && (c === 13 || c === 14)) ||
            (r === 15 && (c === 14 || c === 15)) ||
            (r === 14 && (c === 15 || c === 16)) ||
            (r === 13 && (c === 16 || c === 17));
          on = topEdge || sideEdge || checkLeft || checkRight;
        }
        // Band 2 (rows 24..29): Three policy/contract rule check rails
        else if (r >= 24 && r <= 29) {
          band = 2;
          const rowActive = r === 24 || r === 26 || r === 28;
          const badge = rowActive && (c === 3 || c === 4);
          const barEnd = r === 24 ? 23 : r === 26 ? 20 : 24;
          const rail = rowActive && c >= 7 && c <= barEnd;
          const okTick = rowActive && (c === 25 && r !== 26 || (c === 24 && r === 26));
          on = badge || rail || okTick;
        }
        // Band 3 (rows 31..33): Sealed evidence ledger bar
        else if (r >= 31 && r <= 33) {
          band = 3;
          const frame = (r === 31 || r === 33) && c >= 3 && c <= 24;
          const ends = r === 32 && (c === 3 || c === 24 || (c >= 11 && c <= 16));
          on = frame || ends;
        }
      } else if (layout === "update") {
        // Band 0 (rows 2..6): Release channel beacon & version tag arcs
        if (r >= 2 && r <= 6) {
          band = 0;
          const d = Math.hypot(c - 13.5, r - 6.5);
          const outerArc = r <= 5 && d >= 4.2 && d <= 5.2;
          const innerArc = r <= 5 && d >= 1.9 && d <= 2.9;
          const centerDot = r === 5 && (c === 13 || c === 14);
          const sideTicks = r === 5 && ((c >= 3 && c <= 6) || (c >= 21 && c <= 24));
          on = outerArc || innerArc || centerDot || sideTicks;
        }
        // Band 1 (rows 9..20): Crisp downward transfer arrow into open package tray
        else if (r >= 9 && r <= 20) {
          band = 1;
          heroHint = true;
          const shaft = (c === 13 || c === 14) && r >= 9 && r <= 15;
          const head =
            (r === 13 && (c === 9 || c === 10 || c === 17 || c === 18)) ||
            (r === 14 && (c === 10 || c === 11 || c === 16 || c === 17)) ||
            (r === 15 && (c === 11 || c === 12 || c === 15 || c === 16)) ||
            (r === 16 && c >= 12 && c <= 15);
          const trayWall = r >= 16 && r <= 20 && (c === 5 || c === 6 || c === 21 || c === 22);
          const trayBase = (r === 19 || r === 20) && c >= 5 && c <= 22;
          on = shaft || head || trayWall || trayBase;
        }
        // Band 2 (rows 23..29): SHA-512 integrity verification ring + digest flanks
        else if (r >= 23 && r <= 29) {
          band = 2;
          const dist = Math.hypot(c - 13.5, r - 26);
          const ring = dist >= 2.2 && dist <= 3.35;
          const core = dist <= 0.9;
          const digestFlank =
            (r === 25 && ((c >= 3 && c <= 7) || (c >= 20 && c <= 24))) ||
            (r === 27 && ((c >= 4 && c <= 8) || (c >= 19 && c <= 23)));
          on = ring || core || digestFlank;
        }
        // Band 3 (rows 32..34): Ready-to-restart launch pill
        else if (r >= 32 && r <= 34) {
          band = 3;
          const rail = r === 33 && ((c >= 4 && c <= 10) || (c >= 17 && c <= 23));
          const chevron =
            (r === 32 && (c === 13 || c === 14)) ||
            (r === 33 && (c === 12 || c === 15)) ||
            (r === 34 && (c === 13 || c === 14));
          on = rail || chevron;
        }
      } else {
        // Sync: Local daily usage bars → privacy filter sieve → private cloud/repo → parity bridge
        // Band 0 (rows 2..9): Ascending local daily aggregation columns
        if (r >= 2 && r <= 9) {
          band = 0;
          const b1 = (c === 5 || c === 6) && r >= 6 && r <= 8;
          const b2 = (c === 9 || c === 10) && r >= 4 && r <= 8;
          const b3 = (c === 13 || c === 14) && r >= 2 && r <= 8;
          const b4 = (c === 17 || c === 18) && r >= 5 && r <= 8;
          const b5 = (c === 21 || c === 22) && r >= 3 && r <= 8;
          const axis = r === 9 && c >= 4 && c <= 23;
          on = b1 || b2 || b3 || b4 || b5 || axis;
        }
        // Band 1 (rows 12..16): Whitelist privacy funnel / filter aperture
        else if (r >= 12 && r <= 16) {
          band = 1;
          const row1 = r === 12 && c >= 5 && c <= 22 && c % 2 === 1;
          const row2 = r === 14 && c >= 8 && c <= 19 && c % 2 === 0;
          const row3 = r === 16 && c >= 11 && c <= 16;
          on = row1 || row2 || row3;
        }
        // Band 2 (rows 19..28): Private cloud / remote repository silhouette with upload arrow
        else if (r >= 19 && r <= 28) {
          band = 2;
          heroHint = true;
          const topDome = Math.hypot(c - 13.5, (r - 22.8) * 1.15) <= 4.3 && r <= 23;
          const leftLobe = Math.hypot(c - 8.2, (r - 24.8) * 1.1) <= 3.5 && r <= 27;
          const rightLobe = Math.hypot(c - 18.8, (r - 24.8) * 1.1) <= 3.5 && r <= 27;
          const flatBase = r >= 24 && r <= 27 && c >= 7 && c <= 20;
          const inside = topDome || leftLobe || rightLobe || flatBase;
          const upShaft = (c === 13 || c === 14) && r >= 22 && r <= 26;
          const upHead = (r === 23 && (c === 11 || c === 12 || c === 15 || c === 16)) || (r === 22 && (c === 12 || c === 15));
          // Cut out an crisp negative-space upload arrow inside the cloud mass
          on = inside && !upShaft && !upHead;
        }
        // Band 3 (rows 31..34): Mirrored local ↔ remote parity bridge
        else if (r >= 31 && r <= 34) {
          band = 3;
          const leftNode = r >= 31 && r <= 34 && c >= 4 && c <= 7 && (r === 31 || r === 34 || c === 4 || c === 7);
          const rightNode = r >= 31 && r <= 34 && c >= 20 && c <= 23 && (r === 31 || r === 34 || c === 20 || c === 23);
          const bridge = (r === 32 || r === 33) && c >= 10 && c <= 17 && (r === 32 ? c % 2 === 0 : c % 2 === 1);
          on = leftNode || rightNode || bridge;
        }
      }

      if (on) raw.push({ c, r, band, heroHint });
    }
  }

  return finalizeBlueprint(FULL_COLS, FULL_ROWS, raw, bandCount);
}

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

  // Persistent fluid animation state across stage updates and layout resizes — never resets or stalls!
  const animRef = useRef<{
    blueprint: DotBlueprint | null;
    dotDone: Float32Array;
    dotEnergy: Float32Array;
    dotFail: Float32Array;
    smoothProgress: number;
    lastActiveIdx: number;
    waveClock: number;
    lastNow: number;
    cssW: number;
    cssH: number;
    dpr: number;
  }>({
    blueprint: null,
    dotDone: new Float32Array(0),
    dotEnergy: new Float32Array(0),
    dotFail: new Float32Array(0),
    smoothProgress: 0,
    lastActiveIdx: -1,
    waveClock: 0,
    lastNow: 0,
    cssW: 0,
    cssH: 0,
    dpr: 1,
  });

  const [themeTick, setThemeTick] = useState(0);
  useEffect(() => subscribeBodyClass(() => setThemeTick(v => v + 1)), []);

  useEffect(() => {
    const canvas = canvasRef.current;
    const host = hostRef.current;
    if (!canvas || !host) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const cs = getComputedStyle(host);
    const tok = (name: string) => cs.getPropertyValue(name).trim();
    const sheetHex = tok("--task-sheet-bg") || TASK_SHEET_FALLBACK;
    const pal = {
      sheet: sheetHex,
      idle: parseColor(tok("--task-dot-idle"), { r: 80, g: 84, b: 94, a: 0.45 }),
      hero: parseColor(tok("--task-dot-hero"), { r: 120, g: 126, b: 140, a: 0.65 }),
      accent: parseColor(tok("--task-accent"), { r: 96, g: 165, b: 250, a: 1 }),
      done: parseColor(tok("--task-good"), { r: 107, g: 196, b: 140, a: 1 }),
      fail: parseColor(tok("--task-fail"), { r: 239, g: 68, b: 68, a: 1 }),
      bands: [
        parseColor(tok("--task-band-0"), { r: 180, g: 196, b: 224, a: 0.92 }),
        parseColor(tok("--task-band-1"), { r: 160, g: 202, b: 252, a: 0.96 }),
        parseColor(tok("--task-band-2"), { r: 148, g: 212, b: 174, a: 0.96 }),
        parseColor(tok("--task-band-3"), { r: 134, g: 224, b: 168, a: 1 }),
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
    }

    let raf = 0;
    let alive = true;
    let layoutDirty = true;
    let w = compact ? 30 : 140;
    let h = compact ? 40 : 186;
    let dpr = Math.max(1, window.devicePixelRatio || 1);
    let pitch = 4;
    let offsetX = 0;
    let offsetY = 0;
    let baseR = 1;
    let xs = new Float32Array(dots.length);
    let ys = new Float32Array(dots.length);

    const syncGeometry = () => {
      const rect = canvas.getBoundingClientRect();
      const nextW = Math.max(compact ? 24 : 96, Math.round(rect.width) || (compact ? 30 : 140));
      const nextH = Math.max(compact ? 32 : 120, Math.round(rect.height) || (compact ? 40 : 186));
      const nextDpr = Math.max(1, window.devicePixelRatio || 1);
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
        const padX = compact ? 3 : 8;
        const padY = compact ? 3.5 : 8;
        pitch = Math.min(
          (w - padX * 2) / Math.max(1, blueprint.cols - 1),
          (h - padY * 2) / Math.max(1, blueprint.rows - 1)
        );
        offsetX = (w - pitch * (blueprint.cols - 1)) * 0.5;
        offsetY = (h - pitch * (blueprint.rows - 1)) * 0.5;
        baseR = Math.max(compact ? 0.92 : 1.25, pitch * (compact ? 0.39 : 0.34));
        if (xs.length !== dots.length) {
          xs = new Float32Array(dots.length);
          ys = new Float32Array(dots.length);
        }
        for (let i = 0; i < dots.length; i++) {
          xs[i] = Math.round((offsetX + dots[i].c * pitch) * dpr) / dpr;
          ys[i] = Math.round((offsetY + dots[i].r * pitch) * dpr) / dpr;
        }
        anim.cssW = w;
        anim.cssH = h;
        anim.dpr = dpr;
        layoutDirty = false;
      }
    };

    const draw = (now: number) => {
      raf = 0;
      if (!alive) return;
      syncGeometry();

      const dt = anim.lastNow > 0 ? Math.min(0.05, Math.max(0.001, (now - anim.lastNow) / 1000)) : 1 / 60;
      anim.lastNow = now;

      const list = stagesRef.current;
      const isRunning = runningRef.current;
      const isFull = fullRef.current;
      const activeIdx = list.findIndex(s => s.status === "active");
      const activeItem = activeIdx >= 0 ? list[activeIdx] : null;

      // Reset smooth frontier gently when stepping into a new active band
      if (activeIdx !== anim.lastActiveIdx) {
        anim.lastActiveIdx = activeIdx;
        if (activeIdx >= 0) {
          const initP = activeItem && typeof activeItem.progress === "number" ? Math.max(0, Math.min(1, activeItem.progress)) : 0;
          anim.smoothProgress = Math.min(anim.smoothProgress, initP);
        }
      }

      // Advance continuous living radar clock (never freezes even while a long discrete check runs at e.g. 4/9)
      if (isRunning && isFull && activeIdx >= 0) {
        anim.waveClock = (anim.waveClock + dt * 0.52) % 1;
      }

      const hasExplicitProgress = Boolean(activeItem && typeof activeItem.progress === "number");
      const targetProgress = hasExplicitProgress ? Math.max(0, Math.min(1, activeItem!.progress!)) : 0;
      const progressRate = 1 - Math.exp(-dt * 5.2);
      if (hasExplicitProgress) {
        anim.smoothProgress += (targetProgress - anim.smoothProgress) * progressRate;
      } else {
        anim.smoothProgress = anim.waveClock;
      }

      // Frontier position for explicit progress + continuous scanning pulse across the active band
      const frontierPos = hasExplicitProgress ? anim.smoothProgress * 1.06 : -1;
      const sweepPos = -0.22 + anim.waveClock * 1.48;
      const dotRate = isFull ? 1 - Math.exp(-dt * 8.5) : 1;
      const energyRate = isFull ? 1 - Math.exp(-dt * 11) : 1;

      ctx.fillStyle = pal.sheet;
      ctx.fillRect(0, 0, w, h);

      let settled = true;
      const allDone = !isRunning && list.length > 0 && list.every(s => s.status === "done");
      for (let i = 0; i < dots.length; i++) {
        const d = dots[i];
        const st = list[d.band]?.status ?? "pending";
        const baseColor = d.heroHint ? pal.hero : pal.idle;
        const rawBandColor = colorForBand(d.band);
        const bandColor = allDone && d.heroHint ? mixRgb(rawBandColor, pal.done, 0.72) : allDone ? mixRgb(rawBandColor, pal.done, 0.28) : rawBandColor;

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
            // Smoothly filled up to frontierPos + continuous subtle living radar sweep across the whole band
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
          Math.abs(targetDone - nextDone) > 0.008 ||
          Math.abs(targetEnergy - nextEnergy) > 0.008 ||
          Math.abs(targetFail - nextFail) > 0.008
        ) {
          settled = false;
        }

        anim.dotDone[i] = Math.abs(targetDone - nextDone) <= 0.004 ? targetDone : nextDone;
        anim.dotEnergy[i] = Math.abs(targetEnergy - nextEnergy) <= 0.004 ? targetEnergy : nextEnergy;
        anim.dotFail[i] = Math.abs(targetFail - nextFail) <= 0.004 ? targetFail : nextFail;

        let color = mixRgb(baseColor, bandColor, anim.dotDone[i]);
        if (anim.dotEnergy[i] > 0.01) {
          color = mixRgb(color, pal.accent, Math.min(1, anim.dotEnergy[i]));
        }
        if (anim.dotFail[i] > 0.01) {
          color = mixRgb(color, pal.fail, anim.dotFail[i]);
        }
        const r = baseR * (1 + 0.22 * anim.dotEnergy[i]);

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
      if (!alive || raf) return;
      raf = requestAnimationFrame(draw);
    };
    wakeRef.current = wake;

    const markResize = () => {
      layoutDirty = true;
      wake();
    };
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(markResize) : null;
    ro?.observe(canvas);
    window.addEventListener("resize", markResize);

    wake();
    return () => {
      alive = false;
      wakeRef.current = null;
      if (raf) cancelAnimationFrame(raf);
      ro?.disconnect();
      window.removeEventListener("resize", markResize);
    };
  }, [blueprint, compact, full, themeTick, hostRef]);

  useEffect(() => {
    wakeRef.current?.();
  }, [stages, running]);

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

/** Crisp straight vertical progress rail aligned directly through the 16px stage icons. */
function StageRail({ stages, phase }: { stages: TaskStageItem[]; phase: TaskStageCardProps["phase"] }) {
  const count = Math.max(2, stages.length);
  const stepPct = 100 / (count - 1);
  const failIdx = stages.findIndex(s => s.status === "fail");
  const activeIdx = stages.findIndex(s => s.status === "active");
  const doneCount = stages.filter(s => s.status === "done").length;
  const isDone = phase === "done" || (doneCount === stages.length && stages.length > 0);

  if (failIdx >= 0) {
    const donePct = Math.max(0, Math.min(100, (failIdx - 1) * stepPct));
    const failPct = Math.max(0, Math.min(100, failIdx * stepPct));
    return (
      <div className="ff-task-rail" aria-hidden="true">
        {donePct > 0 ? (
          <span className="ff-task-rail-fill" style={{ height: `${donePct.toFixed(1)}%`, background: "var(--task-spine-done)" }} />
        ) : null}
        <span
          className="ff-task-rail-fill"
          style={{
            top: `${donePct.toFixed(1)}%`,
            height: `${Math.max(0, failPct - donePct).toFixed(1)}%`,
            background: "var(--task-fail)",
          }}
        />
      </div>
    );
  }

  let pct = 0;
  if (isDone) {
    pct = 100;
  } else if (activeIdx >= 0) {
    const localP = typeof stages[activeIdx].progress === "number" ? stages[activeIdx].progress! : 0.45;
    pct = Math.min(100, Math.max(4, activeIdx * stepPct + localP * stepPct * 0.72));
  } else if (doneCount > 0) {
    pct = Math.min(100, (doneCount - 1) * stepPct);
  }

  return (
    <div className="ff-task-rail" aria-hidden="true">
      {pct > 0 ? (
        <span
          className="ff-task-rail-fill"
          style={{
            height: `${pct.toFixed(1)}%`,
            background: isDone ? "var(--task-good)" : "var(--task-accent)",
          }}
        />
      ) : null}
    </div>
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

  const fullBlueprint = useMemo(() => buildDotBlueprint(layout, stages.length, false), [layout, stages.length]);
  const miniBlueprint = useMemo(() => buildDotBlueprint(layout, stages.length, true), [layout, stages.length]);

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

  const iconBackCls = surface === "card" ? "bg-card" : "bg-surface-2";

  return (
    <div
      ref={hostRef}
      data-task-stage={dataTag || layout}
      data-task-layout={layout}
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
                  <DotMatrixCanvas blueprint={fullBlueprint} stages={stages} running={phase === "running"} compact={false} hostRef={hostRef} />
                </div>
              </div>
              <div className="ff-task-timeline">
                <StageRail stages={stages} phase={phase} />
                {stages.map(stage => {
                  const activeOrDone = stage.status === "active" || stage.status === "done" || stage.status === "fail";
                  return (
                    <div key={stage.id} data-stage-status={stage.status} className="ff-task-stage-row">
                      <span className={"ff-task-stage-icon mt-0.5 flex items-center justify-center py-0.5 " + iconBackCls}>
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
              <DotMatrixCanvas blueprint={miniBlueprint} stages={stages} running={false} compact hostRef={hostRef} />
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
