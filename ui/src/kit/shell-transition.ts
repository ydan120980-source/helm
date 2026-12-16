import { startTransition } from "react";
import { pageTransition, shellGlide } from "@ui/design/motion";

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
  const frameStyle = document.getElementById("panelFrame")?.style;
  if (frameStyle) {
    frameStyle.removeProperty("--glide-top");
    frameStyle.removeProperty("--glide-left");
    frameStyle.removeProperty("--glide-width");
    frameStyle.removeProperty("--glide-height");
  }
}

function finishShellTransition(): void {
  transitioning = false;
  clearGlideVisuals();
  window.dispatchEvent(new Event("ui-shell-layout"));
  flushShellDeferred();
}

/** Cancels any active shell glide immediately (used on view navigation when shell geometry is unchanged). */
export function cancelShellTransition(): void {
  if (!transitioning && activeAnimations.length === 0 && !activeGlide && !document.body.classList.contains("shell-gliding")) {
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

export interface ShellGeometry {
  collapsed: boolean;
  dock: boolean;
  projects: boolean;
  reading: boolean;
}

let cachedTokens: {
  panelInset: number;
  sidebarRail: number;
  summaryWidth: number;
  summaryGap: number;
  rightRail: number;
  panelRadius: string;
} | null = null;
let cachedSidebarDefault: number | null = null;

function readShellTokens() {
  if (cachedTokens) return cachedTokens;
  const cs = getComputedStyle(document.body);
  const rootCs = getComputedStyle(document.documentElement);
  const px = (v: string, fallback: number) => {
    const n = parseFloat(v);
    return Number.isFinite(n) && n > 0 ? n : fallback;
  };
  cachedTokens = {
    panelInset: px(cs.getPropertyValue("--panel-inset") || rootCs.getPropertyValue("--panel-inset"), 8),
    sidebarRail: px(cs.getPropertyValue("--sidebar-rail") || rootCs.getPropertyValue("--sidebar-rail"), 60),
    summaryWidth: px(cs.getPropertyValue("--summary-width"), 288),
    summaryGap: px(cs.getPropertyValue("--summary-gap"), 10),
    rightRail: px(cs.getPropertyValue("--right-rail"), 42),
    panelRadius: (cs.getPropertyValue("--panel-radius") || rootCs.getPropertyValue("--panel-radius")).trim() || "16px",
  };
  return cachedTokens;
}

/** Reads the stylesheet default --sidebar-width only when no inline custom drag width is set,
 *  preventing saved custom widths from poisoning the default fallback after a resizer reset. */
function readSidebarWidth(): number {
  const inlineSidebar = parseFloat(document.documentElement.style.getPropertyValue("--sidebar-width"));
  if (Number.isFinite(inlineSidebar) && inlineSidebar > 0) return inlineSidebar;
  if (cachedSidebarDefault !== null) return cachedSidebarDefault;
  const computed = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-width"));
  cachedSidebarDefault = Number.isFinite(computed) && computed > 0 ? computed : 176;
  return cachedSidebarDefault;
}

let cachedViewport: { key: string; w: number; h: number } | null = null;

function readViewport() {
  const key = `${window.innerWidth}x${window.innerHeight}`;
  if (cachedViewport && cachedViewport.key === key) return cachedViewport;
  // With html { scrollbar-gutter: stable }, Blink aligns position:fixed right insets
  // to document.body.clientWidth (excluding the reserved 9px scrollbar gutter).
  const w = document.body.clientWidth || document.documentElement.clientWidth || window.innerWidth;
  const h = document.documentElement.clientHeight || window.innerHeight;
  cachedViewport = { key, w, h };
  return cachedViewport;
}

/** O(1) pure-math ShellRect matching .integrated-titlebar .panel-frame with zero DOM reflow. */
function computeShellRect(geom: ShellGeometry): ShellRect {
  const t = readShellTokens();
  const { w, h } = readViewport();
  const narrow = window.innerWidth <= 800;
  const sidebarWidth = readSidebarWidth();
  const left = narrow ? t.panelInset : (geom.collapsed ? t.sidebarRail : sidebarWidth);
  const rightInset = narrow
    ? t.panelInset
    : (geom.dock && !geom.projects && !geom.reading
        ? t.summaryWidth + t.rightRail + t.summaryGap
        : t.rightRail);
  return {
    left,
    right: Math.max(left, w - rightInset),
    top: 44,
    bottom: Math.max(44, h - t.panelInset),
  };
}

export function measureShellMain(geom?: ShellGeometry): ShellRect | null {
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
  return geom ? computeShellRect(geom) : measureFrameOrMain();
}

/** Animates sidebar collapse/expand and right summary dock/undock strictly on the GPU
 *  compositor (transform + clip-path), keeping layout to a single synchronous commit.
 *  When `viewChanged` is true (e.g. entering/leaving Projects or Settings), the new page
 *  stays anchored at its exact resting geometry with zero horizontal translate shove and
 *  zero deferred chart/widget reflow, while `.topbar` and `#panelFrame` glide 1:1. */
export function glideShellTransition(
  before: ShellRect | null,
  sidebarChanged: boolean,
  options?: { viewChanged?: boolean; afterGeom?: ShellGeometry },
): void {
  if (!before) return;
  clearGlideVisuals();
  const viewChanged = Boolean(options?.viewChanged);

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

  const after = options?.afterGeom ? computeShellRect(options.afterGeom) : measureFrameOrMain();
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

  const unionLeft = Math.min(before.left, after.left);
  const unionRight = Math.max(before.right, after.right);
  const unionTop = Math.min(before.top, after.top);
  const unionBottom = Math.max(before.bottom, after.bottom);
  const radius = readShellTokens().panelRadius;

  // Avoid forcing a full synchronous document layout of newly unhidden pages during view switches.
  // Only measure <main> when scrolled mid-page on a same-view toggle so rounded corners stay viewport-aligned.
  const scrollTop = window.scrollY;
  const mainRect: ShellRect = !viewChanged && scrollTop > 0
    ? main.getBoundingClientRect()
    : { left: after.left, right: after.right, top: after.top - scrollTop, bottom: after.bottom };

  // Scope --glide-* CSS custom properties strictly to #panelFrame (leaf node) instead of
  // document.documentElement so toggling glide never invalidates inherited styles on ~5,800 nodes.
  if (frame) {
    const frameStyle = frame.style;
    frameStyle.setProperty("--glide-top", `${Math.max(0, Math.round(unionTop))}px`);
    frameStyle.setProperty("--glide-left", `${Math.max(0, Math.round(unionLeft))}px`);
    frameStyle.setProperty("--glide-width", `${Math.max(0, Math.round(unionRight - unionLeft))}px`);
    frameStyle.setProperty("--glide-height", `${Math.max(0, Math.round(unionBottom - unionTop))}px`);
  }

  // On view switches the newly visible page is already laid out at its final resting width;
  // do NOT defer ResizeObserver measurements for 240ms or charts will jump after landing.
  transitioning = !viewChanged;
  if (viewChanged) flushShellDeferred();
  activeGlide = { from: before, to: after, startTime: performance.now(), durationMs: shellGlide.durationMs };
  document.body.classList.add("shell-gliding");

  const timing: KeyframeAnimationOptions = {
    duration: shellGlide.durationMs,
    easing: shellGlide.easing,
    fill: "forwards",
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
  // Same-view toggles glide <main> laterally with the sidebar edge; view switches keep the
  // incoming page anchored (shiftX = 0) and only unveil/frame its rounded viewport aperture.
  const shiftX = viewChanged ? 0 : dxLeft;
  const clipTopStart = Math.max(0, Math.round(before.top - mainRect.top));
  const clipTopEnd = Math.max(0, Math.round(after.top - mainRect.top));
  const clipBottomStart = Math.max(0, Math.round(mainRect.bottom - before.bottom));
  const clipBottomEnd = Math.max(0, Math.round(mainRect.bottom - after.bottom));
  const clipLeftStart = Math.max(0, Math.round(before.left - (mainRect.left + shiftX)));
  const clipLeftEnd = Math.max(0, Math.round(after.left - mainRect.left));
  const clipRightStart = Math.max(0, Math.round((mainRect.right + shiftX) - before.right));
  const clipRightEnd = Math.max(0, Math.round(mainRect.right - after.right));
  const mainKeyframes: Keyframe[] = shiftX !== 0
    ? [
        {
          transform: `translate3d(${shiftX}px, 0, 0)`,
          clipPath: `inset(${clipTopStart}px ${clipRightStart}px ${clipBottomStart}px ${clipLeftStart}px round ${radius})`,
        },
        {
          transform: "translate3d(0px, 0, 0)",
          clipPath: `inset(${clipTopEnd}px ${clipRightEnd}px ${clipBottomEnd}px ${clipLeftEnd}px round ${radius})`,
        },
      ]
    : [
        {
          clipPath: `inset(${clipTopStart}px ${clipRightStart}px ${clipBottomStart}px ${clipLeftStart}px round ${radius})`,
        },
        {
          clipPath: `inset(${clipTopEnd}px ${clipRightEnd}px ${clipBottomEnd}px ${clipLeftEnd}px round ${radius})`,
        },
      ];
  nextAnims.push(main.animate(mainKeyframes, timing));

  if (sidebarChanged && dxLeft !== 0) {
    const topbar = document.querySelector<HTMLElement>(".topbar");
    const collapsing = dxLeft > 0;
    document.body.classList.toggle("sidebar-collapsing", collapsing);
    document.body.classList.toggle("sidebar-expanding", !collapsing);
    if (topbar && typeof topbar.animate === "function") {
      // Animate pure compositor clip-path instead of layout-thrashing width so the
      // 240ms glide triggers 0 per-frame document layouts on 120-300Hz displays.
      const startW = Math.max(0, Math.round(before.left));
      const endW = Math.max(0, Math.round(after.left));
      const fullW = Math.max(startW, endW);
      const clipStart = Math.max(0, fullW - startW);
      const clipEnd = Math.max(0, fullW - endW);
      nextAnims.push(
        topbar.animate(
          [
            { clipPath: `inset(0px ${clipStart}px 0px 0px)` },
            { clipPath: `inset(0px ${clipEnd}px 0px 0px)` },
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
  releaseTimer = setTimeout(done, shellGlide.durationMs + 160);
}

const activeReveals = new WeakMap<HTMLElement, Animation>();

/** Claude-desktop style performance-first GPU compositor reveal for warm-pooled view & summary switches.
 *  Zero React remount, zero layout reflow, interruptible on rapid clicks, and releases its GPU layer on finish. */
export function playSurfaceReveal(el: HTMLElement | null, tier: "main" | "summary" | "pane" = "main"): void {
  if (!el || typeof el.animate !== "function" || document.hidden) return;
  const prev = activeReveals.get(el);
  if (prev) {
    try { prev.cancel(); } catch { /* Already finished. */ }
    activeReveals.delete(el);
  }
  const mode = document.body.dataset.motion;
  if (mode === "off") return;
  const osReduced = window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
  const reduced = mode === "reduced" || Boolean(osReduced);
  if (mode !== "full" && !reduced) return;

  const spec = pageTransition[tier];
  const anim = reduced
    ? el.animate(
        [{ opacity: 0.35 }, { opacity: 1 }],
        { duration: pageTransition.reduced.durationMs, easing: pageTransition.reduced.easing, fill: "none" },
      )
    : el.animate(
        [
          { opacity: 0.01, transform: `translate3d(0, ${spec.offsetY}px, 0)` },
          { opacity: 1, transform: "translate3d(0, 0, 0)" },
        ],
        { duration: spec.durationMs, easing: spec.easing, fill: "none" },
      );
  activeReveals.set(el, anim);
  const cleanup = () => {
    if (activeReveals.get(el) === anim) activeReveals.delete(el);
  };
  anim.onfinish = cleanup;
  anim.oncancel = cleanup;
}
