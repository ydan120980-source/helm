import { startTransition } from "react";
import { shellGlide } from "@ui/design/motion";

export interface ShellRect {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

interface ActiveGlide {
  from: ShellRect;
  to: ShellRect;
  startTime: number;
  durationMs: number;
}

let transitioning = false;
let releaseTimer: ReturnType<typeof setTimeout> | null = null;
let activeAnimations: Animation[] = [];
let activeGlide: ActiveGlide | null = null;
const deferred = new Map<unknown, () => void>();

/** Evaluates cubic-bezier(x1, y1, x2, y2) at normalized time t in [0, 1]. */
function cubicBezierAt(x1: number, y1: number, x2: number, y2: number, t: number): number {
  if (t <= 0) return 0;
  if (t >= 1) return 1;
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sampleX = (u: number) => ((ax * u + bx) * u + cx) * u;
  const sampleDX = (u: number) => (3 * ax * u + 2 * bx) * u + cx;
  const sampleY = (u: number) => ((ay * u + by) * u + cy) * u;
  let u = t;
  for (let i = 0; i < 6; i++) {
    const err = sampleX(u) - t;
    if (Math.abs(err) < 1e-5) break;
    const d = sampleDX(u);
    if (Math.abs(d) < 1e-6) break;
    u -= err / d;
  }
  u = Math.max(0, Math.min(1, u));
  return sampleY(u);
}

function lerp(a: number, b: number, p: number): number {
  return a + (b - a) * p;
}

export function isShellTransitioning(): boolean {
  return transitioning || document.body.classList.contains("sidebar-resizing");
}

/** Runs immediately when idle; during a shell glide or drag-resize, coalesces by key
 *  and flushes once after the GPU glide lands so charts never thrash mid-animation. */
export function deferUntilShellSettled(key: unknown, callback: () => void): void {
  if (!isShellTransitioning()) {
    callback();
    return;
  }
  deferred.set(key, callback);
}

export function cancelShellDeferred(key: unknown): void {
  deferred.delete(key);
}

export function flushShellDeferred(): void {
  if (!deferred.size) return;
  const tasks = [...deferred.values()];
  deferred.clear();
  startTransition(() => {
    for (const run of tasks) run();
  });
}

function clearGlideVisuals(): void {
  for (const anim of activeAnimations) {
    try { anim.cancel(); } catch { /* Already finished. */ }
  }
  activeAnimations = [];
  activeGlide = null;
  if (releaseTimer !== null) {
    clearTimeout(releaseTimer);
    releaseTimer = null;
  }
  document.body.classList.remove("shell-gliding", "sidebar-collapsing", "sidebar-expanding");
  const root = document.documentElement.style;
  root.removeProperty("--glide-top");
  root.removeProperty("--glide-left");
  root.removeProperty("--glide-width");
  root.removeProperty("--glide-height");
}

function finishShellTransition(): void {
  transitioning = false;
  clearGlideVisuals();
  flushShellDeferred();
}

/** Cancels any active shell glide immediately (used on view navigation so layout commits in 1 frame with zero flash). */
export function cancelShellTransition(): void {
  if (!transitioning && activeAnimations.length === 0 && !document.body.classList.contains("shell-gliding")) {
    flushShellDeferred();
    return;
  }
  finishShellTransition();
}

function measureFrameOrMain(): ShellRect | null {
  const frame = document.getElementById("panelFrame");
  if (frame) {
    const fRect = frame.getBoundingClientRect();
    if (fRect.width > 0 && fRect.height > 0) {
      return { left: fRect.left, right: fRect.right, top: fRect.top, bottom: fRect.bottom };
    }
  }
  const main = document.getElementById("main");
  if (!main) return null;
  const rect = main.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
}

export function measureShellMain(): ShellRect | null {
  if (activeGlide) {
    const elapsed = Math.max(0, performance.now() - activeGlide.startTime);
    const t = Math.min(1, elapsed / activeGlide.durationMs);
    const p = cubicBezierAt(0.22, 1, 0.36, 1, t);
    return {
      left: lerp(activeGlide.from.left, activeGlide.to.left, p),
      right: lerp(activeGlide.from.right, activeGlide.to.right, p),
      top: lerp(activeGlide.from.top, activeGlide.to.top, p),
      bottom: lerp(activeGlide.from.bottom, activeGlide.to.bottom, p),
    };
  }
  return measureFrameOrMain();
}

/** Animates sidebar collapse/expand and right summary dock/undock strictly on the GPU
 *  compositor (transform + clip-path), keeping layout to a single synchronous commit. */
export function glideShellTransition(before: ShellRect | null, sidebarChanged: boolean): void {
  if (!before) return;
  clearGlideVisuals();

  const motionFull = document.body.dataset.motion === "full";
  if (
    !motionFull
    || document.hidden
    || document.body.classList.contains("sidebar-resizing")
    || window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches
  ) {
    transitioning = false;
    flushShellDeferred();
    return;
  }

  const main = document.getElementById("main");
  const frame = document.getElementById("panelFrame");
  if (!main || typeof main.animate !== "function") {
    transitioning = false;
    flushShellDeferred();
    return;
  }

  const after = measureFrameOrMain();
  if (!after) {
    transitioning = false;
    flushShellDeferred();
    return;
  }
  const dxLeft = Math.round(before.left - after.left);
  const dxRight = Math.round(before.right - after.right);
  if (Math.abs(dxLeft) < 2 && Math.abs(dxRight) < 2) {
    transitioning = false;
    flushShellDeferred();
    return;
  }

  const mainRect = main.getBoundingClientRect();
  const unionLeft = Math.min(before.left, after.left);
  const unionRight = Math.max(before.right, after.right);
  const unionTop = Math.min(before.top, after.top);
  const unionBottom = Math.max(before.bottom, after.bottom);
  const radius = getComputedStyle(document.body).getPropertyValue("--panel-radius").trim() || "16px";

  const root = document.documentElement.style;
  root.setProperty("--glide-top", `${Math.max(0, Math.round(unionTop))}px`);
  root.setProperty("--glide-left", `${Math.max(0, Math.round(unionLeft))}px`);
  root.setProperty("--glide-width", `${Math.max(0, Math.round(unionRight - unionLeft))}px`);
  root.setProperty("--glide-height", `${Math.max(0, Math.round(unionBottom - unionTop))}px`);

  transitioning = true;
  activeGlide = { from: before, to: after, startTime: performance.now(), durationMs: shellGlide.durationMs };
  document.body.classList.add("shell-gliding");

  const timing: KeyframeAnimationOptions = {
    duration: shellGlide.durationMs,
    easing: shellGlide.easing,
    fill: "none",
  };
  const nextAnims: Animation[] = [];

  if (frame && typeof frame.animate === "function") {
    const startLeft = Math.max(0, Math.round(before.left - unionLeft));
    const startRight = Math.max(0, Math.round(unionRight - before.right));
    const endLeft = Math.max(0, Math.round(after.left - unionLeft));
    const endRight = Math.max(0, Math.round(unionRight - after.right));
    nextAnims.push(
      frame.animate(
        [
          { clipPath: `inset(0px ${startRight}px 0px ${startLeft}px round ${radius})` },
          { clipPath: `inset(0px ${endRight}px 0px ${endLeft}px round ${radius})` },
        ],
        timing,
      ),
    );
  }

  // Viewport-aligned rounded clip on <main> keeps crisp 16px corners and bottom inset
  // throughout the 240ms glide even when scrolled down (scrollY > 0).
  const clipTopStart = Math.max(0, Math.round(before.top - mainRect.top));
  const clipTopEnd = Math.max(0, Math.round(after.top - mainRect.top));
  const clipBottomStart = Math.max(0, Math.round(mainRect.bottom - before.bottom));
  const clipBottomEnd = Math.max(0, Math.round(mainRect.bottom - after.bottom));
  const clipLeftStart = Math.max(0, Math.round(before.left - (mainRect.left + dxLeft)));
  const clipLeftEnd = Math.max(0, Math.round(after.left - mainRect.left));
  const clipRightStart = Math.max(0, Math.round((mainRect.right + dxLeft) - before.right));
  const clipRightEnd = Math.max(0, Math.round(mainRect.right - after.right));
  nextAnims.push(
    main.animate(
      [
        {
          transform: `translate3d(${dxLeft}px, 0, 0)`,
          clipPath: `inset(${clipTopStart}px ${clipRightStart}px ${clipBottomStart}px ${clipLeftStart}px round ${radius})`,
        },
        {
          transform: "translate3d(0px, 0, 0)",
          clipPath: `inset(${clipTopEnd}px ${clipRightEnd}px ${clipBottomEnd}px ${clipLeftEnd}px round ${radius})`,
        },
      ],
      timing,
    ),
  );

  if (sidebarChanged && dxLeft !== 0) {
    const topbar = document.querySelector<HTMLElement>(".topbar");
    const collapsing = dxLeft > 0;
    document.body.classList.toggle("sidebar-collapsing", collapsing);
    document.body.classList.toggle("sidebar-expanding", !collapsing);
    if (topbar && typeof topbar.animate === "function") {
      const startW = Math.max(0, Math.round(before.left));
      const endW = Math.max(0, Math.round(after.left));
      nextAnims.push(
        topbar.animate(
          [
            { width: `${startW}px` },
            { width: `${endW}px` },
          ],
          timing,
        ),
      );
    }
  }

  const primary = nextAnims[0];
  if (!primary) {
    finishShellTransition();
    return;
  }
  activeAnimations = nextAnims;
  let settled = false;
  const done = () => {
    if (settled) return;
    settled = true;
    finishShellTransition();
  };
  primary.onfinish = done;
  primary.oncancel = () => { settled = true; };
  // Safety guard if WebView pauses or skips WAAPI finish callback.
  releaseTimer = setTimeout(done, shellGlide.durationMs + 48);
}
