import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { IconArrowLeft, IconArrowRight, IconCheck, IconX } from "@tabler/icons-react";
import { portalRoot } from "@/lib/portal-root";
import { instant, reducedFade, sidebarPopover, spring } from "../design/motion";
import { Button, IconButton } from "./controls";
import { isComposing } from "./ime";
import { useKitMotion } from "./motion-mode";

export interface ProductTourStep {
  id: string;
  chapter: string;
  title: string;
  summary: string;
  tips: string[];
  /** Comma-separated CSS selectors tried in order inside visible DOM. */
  selector?: string;
  placement?: "auto" | "bottom" | "top" | "left" | "right";
  padding?: number;
  radius?: number;
  /** Programmatically navigates views / switches sub-tabs before spotlight measurement. */
  prepare?: () => void;
}

export interface ProductTourProps {
  open: boolean;
  steps: readonly ProductTourStep[];
  index: number;
  onIndexChange: (next: number) => void;
  onClose: (reason: "finish" | "dismiss") => void;
  /** Optional secondary action shown on the final step (e.g., open account connector). */
  finalAction?: { label: string; onClick: () => void };
}

interface SpotRect {
  x: number;
  y: number;
  width: number;
  height: number;
  radius: number;
}

interface CardPos {
  left: number;
  top: number;
}

const EDGE_MARGIN = 14;
const TITLEBAR_CLEARANCE = 56;
const CARD_GAP = 14;
const DEFAULT_CARD_W = 376;
const DEFAULT_CARD_H = 268;
const MAX_SPOTLIGHT_H_RATIO = 0.62;

function isElementVisible(el: HTMLElement): boolean {
  if (!el.isConnected) return false;
  if (el.closest("[hidden]")) return false;
  const rect = el.getBoundingClientRect();
  return rect.width >= 16 && rect.height >= 16;
}

function findTarget(selector?: string): HTMLElement | null {
  if (!selector) return null;
  const parts = selector.split(",").map(s => s.trim()).filter(Boolean);
  for (const part of parts) {
    try {
      const nodes = document.querySelectorAll<HTMLElement>(part);
      for (const node of nodes) {
        if (isElementVisible(node)) return node;
      }
    } catch {
      /* Ignore invalid selector segments. */
    }
  }
  return null;
}

function isFixedPosition(el: HTMLElement): boolean {
  let cur: HTMLElement | null = el;
  while (cur && cur !== document.body) {
    if (getComputedStyle(cur).position === "fixed") return true;
    cur = cur.parentElement;
  }
  return false;
}

function measureSpotlight(el: HTMLElement, step: ProductTourStep): SpotRect {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const raw = el.getBoundingClientRect();
  const pad = step.padding ?? 8;
  const radius = step.radius ?? 14;

  const topClamp = isFixedPosition(el) ? 8 : TITLEBAR_CLEARANCE;
  const x = Math.max(8, raw.left - pad);
  const y = Math.max(topClamp, raw.top - pad);
  const maxRight = Math.min(vw - 8, raw.right + pad);
  const maxBottom = Math.min(vh - 10, raw.bottom + pad);
  const width = Math.max(32, maxRight - x);
  const rawHeight = Math.max(32, maxBottom - y);
  // Narrow vertical sidebars/rails placed left/right highlight their full visible height;
  // only wide top/bottom anchors clamp at 62% viewport height to leave room for the floating popover.
  const isVerticalRail = (step.placement === "left" || step.placement === "right") && width <= vw * 0.35;
  const height = isVerticalRail
    ? rawHeight
    : Math.min(rawHeight, Math.max(120, Math.round(vh * MAX_SPOTLIGHT_H_RATIO)));

  return { x, y, width, height, radius };
}

function computeCardPosition(
  spot: SpotRect | null,
  preferred: ProductTourStep["placement"],
  cardW: number,
  cardH: number,
): CardPos {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const rightSafe = document.querySelector(".right-rail") ? 60 : EDGE_MARGIN;
  const maxLeft = Math.max(EDGE_MARGIN, vw - cardW - rightSafe);
  const maxTop = Math.max(TITLEBAR_CLEARANCE, vh - cardH - EDGE_MARGIN);

  const clamp = (left: number, top: number): CardPos => ({
    left: Math.round(Math.min(Math.max(EDGE_MARGIN, left), maxLeft)),
    top: Math.round(Math.min(Math.max(TITLEBAR_CLEARANCE, top), maxTop)),
  });

  if (!spot) {
    return clamp((vw - cardW) / 2, Math.max(TITLEBAR_CLEARANCE + 24, (vh - cardH) / 2));
  }

  const spaceBottom = vh - (spot.y + spot.height) - EDGE_MARGIN;
  const spaceTop = spot.y - TITLEBAR_CLEARANCE;
  const spaceLeft = spot.x - EDGE_MARGIN;
  const spaceRight = vw - rightSafe - (spot.x + spot.width);

  const candidates: Array<"bottom" | "top" | "left" | "right"> =
    preferred && preferred !== "auto"
      ? [preferred, "bottom", "left", "right", "top"]
      : ["bottom", "right", "left", "top"];

  const seen = new Set<string>();
  for (const side of candidates) {
    if (seen.has(side)) continue;
    seen.add(side);
    if (side === "bottom" && spaceBottom >= cardH + CARD_GAP) {
      return clamp(spot.x + (spot.width - cardW) / 2, spot.y + spot.height + CARD_GAP);
    }
    if (side === "top" && spaceTop >= cardH + CARD_GAP) {
      return clamp(spot.x + (spot.width - cardW) / 2, spot.y - cardH - CARD_GAP);
    }
    if (side === "left" && spaceLeft >= cardW + CARD_GAP) {
      return clamp(spot.x - cardW - CARD_GAP, spot.y + Math.min(24, (spot.height - cardH) / 2));
    }
    if (side === "right" && spaceRight >= cardW + CARD_GAP) {
      return clamp(spot.x + spot.width + CARD_GAP, spot.y + Math.min(24, (spot.height - cardH) / 2));
    }
  }

  // Large viewport-spanning spotlight: anchor cleanly at bottom-right away from page header.
  return clamp(vw - cardW - rightSafe - 8, vh - cardH - 22);
}

/**
 * Multi-page interactive product tour inspired by Driver.js & Onborda SVG spotlight patterns,
 * adapted to Helm's borderless frosted Apple surface and spring motion rules.
 */
export function ProductTour({ open, steps, index, onIndexChange, onClose, finalAction }: ProductTourProps) {
  const maskId = useId();
  const { full, mode } = useKitMotion();
  const cardRef = useRef<HTMLDivElement>(null);
  const [spot, setSpot] = useState<SpotRect | null>(null);
  const [cardSize, setCardSize] = useState({ width: DEFAULT_CARD_W, height: DEFAULT_CARD_H });

  const clampedIndex = Math.min(Math.max(0, index), Math.max(0, steps.length - 1));
  const step = steps[clampedIndex] ?? null;
  const isFirst = clampedIndex === 0;
  const isLast = clampedIndex === steps.length - 1;

  const goPrev = useCallback(() => {
    if (!isFirst) onIndexChange(clampedIndex - 1);
  }, [isFirst, clampedIndex, onIndexChange]);

  const goNext = useCallback(() => {
    if (isLast) onClose("finish");
    else onIndexChange(clampedIndex + 1);
  }, [isLast, clampedIndex, onIndexChange, onClose]);

  // Step preparation + live DOM target discovery & geometry synchronization.
  useEffect(() => {
    if (!open || !step) {
      setSpot(null);
      return;
    }

    step.prepare?.();

    let cancelled = false;
    let frame = 0;
    let attempts = 0;
    let settleTimer: ReturnType<typeof setTimeout> | null = null;
    let targetEl: HTMLElement | null = null;
    let resizeObs: ResizeObserver | null = null;
    let scrolledOnce = false;

    const syncRect = () => {
      if (cancelled) return;
      if (!targetEl || !isElementVisible(targetEl)) {
        targetEl = findTarget(step.selector);
      }
      if (!targetEl) {
        setSpot(null);
        return;
      }
      if (!scrolledOnce && !isFixedPosition(targetEl)) {
        scrolledOnce = true;
        const rect = targetEl.getBoundingClientRect();
        if (rect.top < TITLEBAR_CLEARANCE || rect.bottom > window.innerHeight - 24) {
          targetEl.scrollIntoView({
            block: "nearest",
            inline: "nearest",
            behavior: full ? "smooth" : "auto",
          });
        }
      }
      setSpot(measureSpotlight(targetEl, step));
    };

    const attachObservers = (el: HTMLElement) => {
      resizeObs?.disconnect();
      resizeObs = new ResizeObserver(syncRect);
      resizeObs.observe(el);
      resizeObs.observe(document.documentElement);
    };

    const discover = () => {
      if (cancelled) return;
      const found = findTarget(step.selector);
      if (found) {
        targetEl = found;
        attachObservers(found);
        syncRect();
        // Re-sync after smooth scroll or shell glide settles.
        settleTimer = setTimeout(() => { if (!cancelled) syncRect(); }, 280);
        return;
      }
      if (++attempts < 40) {
        frame = requestAnimationFrame(discover);
      } else {
        setSpot(null);
      }
    };

    frame = requestAnimationFrame(discover);
    window.addEventListener("resize", syncRect);
    window.addEventListener("scroll", syncRect, true);

    return () => {
      cancelled = true;
      cancelAnimationFrame(frame);
      if (settleTimer) clearTimeout(settleTimer);
      resizeObs?.disconnect();
      window.removeEventListener("resize", syncRect);
      window.removeEventListener("scroll", syncRect, true);
    };
  }, [open, step, full]);

  // Measure floating tour card size so smart placement never clips viewport edges.
  useLayoutEffect(() => {
    if (!open || !cardRef.current) return;
    const node = cardRef.current;
    const measure = () => {
      const r = node.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) {
        setCardSize(prev => (Math.abs(prev.width - r.width) < 1 && Math.abs(prev.height - r.height) < 1 ? prev : { width: r.width, height: r.height }));
      }
    };
    measure();
    const obs = new ResizeObserver(measure);
    obs.observe(node);
    return () => obs.disconnect();
  }, [open, clampedIndex]);

  // Keyboard navigation: ArrowLeft / ArrowRight / Escape.
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (isComposing(event)) return;
      if (event.key === "Escape") {
        event.preventDefault();
        onClose("dismiss");
        return;
      }
      const target = event.target as HTMLElement | null;
      const inInput = target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      if (inInput) return;
      if (event.key === "ArrowRight") {
        event.preventDefault();
        goNext();
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        goPrev();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, goNext, goPrev, onClose]);

  const spotTransition = mode === "off" ? instant : full ? spring.moderate : reducedFade;
  const cardTransition = mode === "off" ? instant : full ? sidebarPopover : reducedFade;
  const pos = computeCardPosition(spot, step?.placement, cardSize.width, cardSize.height);

  if (typeof document === "undefined") return null;

  return createPortal(
    <AnimatePresence>
      {open && step ? (
        <div className="ff-tour-root" data-product-tour-root>
          <motion.svg
            className="ff-tour-scrim"
            aria-hidden="true"
            initial={mode === "off" ? false : { opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={mode === "off" ? undefined : { opacity: 0 }}
            transition={mode === "off" ? instant : reducedFade}
          >
            <defs>
              <mask id={maskId}>
                <rect x="0" y="0" width="100%" height="100%" fill="white" />
                {spot ? (
                  <motion.rect
                    fill="black"
                    initial={false}
                    animate={{
                      x: spot.x,
                      y: spot.y,
                      width: spot.width,
                      height: spot.height,
                      rx: spot.radius,
                      ry: spot.radius,
                    }}
                    transition={spotTransition}
                  />
                ) : null}
              </mask>
            </defs>
            <rect
              x="0"
              y="0"
              width="100%"
              height="100%"
              className="ff-tour-scrim-fill"
              mask={`url(#${maskId})`}
            />
            {spot ? (
              <motion.rect
                className="ff-tour-spotlight"
                initial={false}
                animate={{
                  x: spot.x,
                  y: spot.y,
                  width: spot.width,
                  height: spot.height,
                  rx: spot.radius,
                  ry: spot.radius,
                }}
                transition={spotTransition}
              />
            ) : null}
          </motion.svg>

          <motion.div
            ref={cardRef}
            role="dialog"
            aria-modal="false"
            aria-label={`功能引导：${step.chapter} · ${step.title}`}
            data-product-tour=""
            data-tour-step={step.id}
            data-tour-index={clampedIndex}
            className="ff-tour-card flex flex-col gap-3.5 rounded-2xl p-5"
            initial={mode === "off" ? false : { opacity: 0, x: pos.left, y: pos.top, scale: full ? 0.98 : 1 }}
            animate={{ opacity: 1, x: pos.left, y: pos.top, scale: 1 }}
            exit={mode === "off" ? undefined : { opacity: 0, scale: full ? 0.98 : 1 }}
            transition={cardTransition}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <span className="ff-tour-chapter">{step.chapter}</span>
                <span className="text-micro tabular-nums text-muted-foreground">
                  {clampedIndex + 1} / {steps.length}
                </span>
              </div>
              <IconButton
                icon={IconX}
                size="compact"
                label="退出引导"
                onClick={() => onClose("dismiss")}
              />
            </div>

            <div className="flex flex-col gap-1.5">
              <h2 className="text-subtitle font-semibold text-foreground">{step.title}</h2>
              <p className="text-body leading-relaxed text-muted-foreground">{step.summary}</p>
            </div>

            {step.tips.length > 0 ? (
              <ul className="flex flex-col gap-2 rounded-xl bg-surface-2 px-3.5 py-3">
                {step.tips.map((tip, tipIdx) => (
                  <li key={tipIdx} className="flex items-start gap-2 text-caption leading-relaxed text-foreground">
                    <span className="ff-tour-tip-dot" aria-hidden="true" />
                    <span className="min-w-0 flex-1">{tip}</span>
                  </li>
                ))}
              </ul>
            ) : null}

            <div className="flex items-center justify-between gap-2 pt-0.5">
              <div className="flex items-center gap-1.5" role="tablist" aria-label="引导章节">
                {steps.map((item, idx) => (
                  <button
                    key={item.id}
                    type="button"
                    role="tab"
                    className="ff-tour-dot"
                    aria-label={`第 ${idx + 1} 步：${item.chapter} · ${item.title}`}
                    aria-selected={idx === clampedIndex}
                    aria-current={idx === clampedIndex ? "step" : undefined}
                    data-done={idx < clampedIndex ? "true" : undefined}
                    title={`${idx + 1}. ${item.chapter} · ${item.title}`}
                    onClick={() => onIndexChange(idx)}
                  >
                    <span className="ff-tour-dot-pill" aria-hidden="true" />
                  </button>
                ))}
              </div>
              <span className="inline-flex items-center gap-1 text-micro text-muted-foreground">
                <kbd className="ff-tour-kbd">←</kbd>
                <kbd className="ff-tour-kbd">→</kbd>
                <kbd className="ff-tour-kbd">Esc</kbd>
              </span>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
              <div>
                {!isFirst ? (
                  <Button variant="ghost" size="compact" leadingIcon={IconArrowLeft} onClick={goPrev}>
                    {"上一步"}
                  </Button>
                ) : (
                  <Button variant="ghost" size="compact" onClick={() => onClose("dismiss")}>
                    {"稍后再看"}
                  </Button>
                )}
              </div>
              <div className="flex items-center gap-2">
                {isLast && finalAction ? (
                  <Button variant="secondary" size="compact" onClick={finalAction.onClick}>
                    {finalAction.label}
                  </Button>
                ) : null}
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={isLast ? IconCheck : undefined}
                  trailingIcon={isLast ? undefined : IconArrowRight}
                  onClick={goNext}
                >
                  {isLast ? "完成引导" : "下一步"}
                </Button>
              </div>
            </div>
          </motion.div>
        </div>
      ) : null}
    </AnimatePresence>,
    portalRoot(),
  );
}
