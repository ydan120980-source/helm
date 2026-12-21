import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { animate, motion, useMotionValue } from "motion/react";
import { dragSettle, dragSlotPulse, dragSpring, reducedFade, spring, velocityTracker } from "@ui/design/motion";
import { useKitMotion } from "./motion-mode";
import { isComposing } from "./ime";
import { ForceSettled } from "./settled";

export interface SortableProps {
  items: { key: string; node: ReactNode; label: string }[];
  onReorder: (keys: string[]) => void;
  "aria-label": string;
  immediate?: boolean;
  // Pick up on a hold OR on a small move, the way the Agent cards do. For a board whose items are
  // also click targets: a tap stays a tap, and either habit (hold, then drag) works without the
  // person having to learn which one this board wants.
  eager?: boolean;
  // Whether the item itself joins the tab order. Leave it on where the item is the only focusable
  // thing; turn it off where the content inside already carries focus, so Tab visits one stop.
  focusable?: boolean;
  delay?: number;
}

type Slot = { left: number; top: number; width: number; height: number; cx: number; cy: number };
// Pointer travel that still counts as a click, not a drag. Small enough to feel instant for a real
// drag, big enough that a tap on a widget does not become one.
const DRAG_SLOP = 8;
// The controls a drag must never swallow. Same list as the widget card's own click gate
// (ui/src/kit/widgets.tsx) so a press that belongs to a control cannot become a card pickup.
export const INTERACTIVE = "button, a, input, select, textarea, summary, [role=button], [role=switch], [role=slider], [contenteditable]";
type Hold = {
  key: string;
  pointer: number;
  startX: number;
  startY: number;
  startScrollX: number;
  startScrollY: number;
  dx: number;
  dy: number;
  live: boolean;
  original: string[];
  preview: string[];
  slots: Slot[];
  docSlots: Slot[];
  lastSwapAt: number;
  originalIndex: number;
  initialRect: { left: number; top: number; width: number; height: number };
};

export function Sortable({
  items,
  onReorder,
  "aria-label": label,
  immediate = false,
  eager = false,
  focusable = true,
  delay = 350,
}: SortableProps) {
  const root = useRef<HTMLDivElement>(null);
  const hold = useRef<Hold | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const suppressTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const suppress = useRef(false);
  const pendingReorder = useRef<{ cancel: boolean; keys: string[]; changed: boolean } | null>(null);
  const dragActiveRef = useRef(false);
  const stopLandingRef = useRef<(() => void) | null>(null);
  const { full, fade } = useKitMotion();
  // The latest `onReorder`, held in a ref. Callers pass an inline arrow, so its identity changes on
  // every parent render; keeping it in the dependency array of the landing effect made an unrelated
  // re-render mid-landing stop the springs and start them again (a visible backtrack and up to
  // +200 ms), and re-applied the release velocity that `thrown` still held.
  const reorder = useRef(onReorder);
  useLayoutEffect(() => { reorder.current = onReorder; });
  const track = useRef({ x: velocityTracker(), y: velocityTracker() });
  const thrown = useRef({ x: 0, y: 0 });
  const tiltSmooth = useRef(0);
  const tiltRaf = useRef(0);
  const tiltLastAt = useRef(0);
  const focusBack = useRef<string | null>(null);
  const placeholderRef = useRef<HTMLDivElement>(null);
  const [lifted, setLifted] = useState(false);
  const [swapTick, setSwapTick] = useState(0);

  const x = useMotionValue(0);
  const y = useMotionValue(0);
  const rotate = useMotionValue(0);
  const scale = useMotionValue(1);
  // Two coordinate spaces, on purpose. While the card is in hand it is `fixed`: the pointer lives in
  // viewport space, so a fixed card tracks it exactly with no arithmetic. The moment it is released
  // it has to land on a placeholder that travels with the document, and no amount of scroll
  // arithmetic can do that without trailing the compositor by a frame - which is what "the card is
  // glued to the screen" looks like. So the landing switches to `absolute` in document coordinates:
  // the compositor moves it with the page and there is nothing left to correct.
  const [landing, setLanding] = useState<{ left: number; top: number } | null>(null);

  const [preview, setPreview] = useState<string[] | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [heldSlot, setHeldSlot] = useState<Slot | null>(null);
  const [release, setRelease] = useState(0);
  const [settling, setSettling] = useState(false);
  // Cards that have ever been dragged skip initial opacity/y enter animations when remounting
  // into the drag portal or back into the column list, preventing pickup invisibility and drop white flashes.
  const settledKeysRef = useRef<Set<string>>(new Set());

  const byKey = new Map(items.map(item => [item.key, item]));
  const order = preview?.length === items.length && preview.every(key => byKey.has(key))
    ? preview
    : items.map(item => item.key);

  const nodes = () => [...root.current?.querySelectorAll<HTMLElement>("[data-sort-key]:not([data-sort-placeholder])") ?? []];

  const clearSuppression = () => {
    clearTimeout(suppressTimer.current);
    suppressTimer.current = setTimeout(() => {
      suppress.current = false;
    }, 50);
  };

  // A picked-up card is swapped for a placeholder, so the node that held focus is unmounted and
  // focus drops to <body>. React's onKeyDown is rooted at the list, so it never sees Escape once
  // that happens; the native card grid binds Escape on `window` for the same reason
  // (design/desktop-reference/quota-card-grid.js). Hand focus back once the card has landed.
  const restoreFocus = () => {
    const key = focusBack.current;
    focusBack.current = null;
    if (!key || document.activeElement !== document.body) return;
    nodes().find(item => item.dataset.sortKey === key)?.focus({ preventScroll: true });
  };

  const startDrag = (held: Hold) => {
    const sx = window.scrollX;
    const sy = window.scrollY;
    held.startScrollX = sx;
    held.startScrollY = sy;
    const allLive = [...root.current?.querySelectorAll<HTMLElement>("[data-sort-key]") ?? []];
    const byDomKey = new Map(allLive.map(el => [el.dataset.sortKey!, el]));
    held.slots = held.original.map(k => {
      const item = byDomKey.get(k);
      const b = item ? item.getBoundingClientRect() : held.initialRect;
      return {
        left: b.left,
        top: b.top,
        width: b.width,
        height: b.height,
        cx: b.left + b.width / 2,
        cy: b.top + b.height / 2,
      };
    });
    held.docSlots = held.slots.map(s => ({
      left: s.left + sx,
      top: s.top + sy,
      width: s.width,
      height: s.height,
      cx: s.cx + sx,
      cy: s.cy + sy,
    }));
    held.live = true;
    dragActiveRef.current = true;
    settledKeysRef.current.add(held.key);
    x.set(held.dx);
    y.set(held.dy);
    tiltSmooth.current = 0;
    rotate.set(0);
    setLifted(false);
    setSwapTick(0);
    // Smooth Apple pickup lift spring (0.992 -> 1.028) instead of abrupt jump; reduced/off motion stays 1.
    if (full) {
      scale.set(0.992);
      animate(scale, 1.028, spring.fast);
    } else {
      scale.set(1);
    }
    setLanding(null);
    // The node is about to be swapped for the placeholder. Remember it so Escape's handler can put
    // focus back where it was instead of leaving a keyboard user on <body>.
    focusBack.current = root.current?.contains(document.activeElement) ? held.key : null;
    const now = performance.now();
    track.current.x.reset(held.startX + held.dx, now);
    track.current.y.reset(held.startY + held.dy, now);
    setPicked(held.key);
    const originSlot = held.slots[held.originalIndex] || {
      left: held.initialRect.left,
      top: held.initialRect.top,
      width: held.initialRect.width,
      height: held.initialRect.height,
      cx: held.initialRect.left + held.initialRect.width / 2,
      cy: held.initialRect.top + held.initialRect.height / 2,
    };
    setHeldSlot(originSlot);
    setPreview([...held.original]);
    document.body.classList.add("is-sorting");
    requestAnimationFrame(() => {
      if (hold.current === held) setLifted(true);
    });
    // Frame-rate-independent velocity tilt loop so tilt tracks smoothly across 60–300Hz and returns to 0 when steady.
    cancelAnimationFrame(tiltRaf.current);
    tiltLastAt.current = now;
    const stepTilt = (frameNow: number) => {
      if (hold.current !== held || !held.live) {
        tiltRaf.current = 0;
        return;
      }
      const dt = Math.min(0.032, Math.max(0.001, (frameNow - tiltLastAt.current) / 1000));
      tiltLastAt.current = frameNow;
      if (full) {
        const vx = track.current.x.velocity();
        const targetTilt = Math.max(-4.5, Math.min(4.5, (vx / 1000) * 11));
        const alpha = 1 - Math.exp(-dt * 14);
        tiltSmooth.current += (targetTilt - tiltSmooth.current) * alpha;
        rotate.set(tiltSmooth.current);
      } else {
        rotate.set(0);
      }
      tiltRaf.current = requestAnimationFrame(stepTilt);
    };
    tiltRaf.current = requestAnimationFrame(stepTilt);
  };

  const finish = (cancel: boolean) => {
    clearTimeout(timer.current);
    cancelAnimationFrame(tiltRaf.current);
    tiltRaf.current = 0;
    document.body.classList.remove("is-sorting");
    const held = hold.current;
    hold.current = null;
    if (!held?.live) return;

    const keys = cancel ? held.original : held.preview;
    const changed = !cancel && keys.some((key, i) => key !== held.original[i]);
    pendingReorder.current = { cancel, keys, changed };

    const originSlot = held.slots[held.originalIndex] || {
      left: held.initialRect.left,
      top: held.initialRect.top,
      width: held.initialRect.width,
      height: held.initialRect.height,
      cx: held.initialRect.left + held.initialRect.width / 2,
      cy: held.initialRect.top + held.initialRect.height / 2,
    };

    thrown.current = cancel
      ? { x: 0, y: 0 }
      : { x: track.current.x.velocity(), y: track.current.y.velocity() };

    setPreview(keys);
    suppress.current = true;
    clearTimeout(suppressTimer.current);

    // Hand the card from viewport space to document space in the same commit that starts the
    // landing, so the switch cannot be seen: document position = viewport position + scroll.
    setLanding({ left: originSlot.left + window.scrollX, top: originSlot.top + window.scrollY });
    setSettling(true);
    setRelease(v => v + 1);
  };

  useLayoutEffect(() => {
    if (!settling) return;
    if (!full) {
      x.set(0);
      y.set(0);
      tiltSmooth.current = 0;
      rotate.set(0);
      scale.set(1);
      const dropped = root.current?.querySelector<HTMLElement>("[data-sort-key][aria-grabbed=true]");
      if (fade && dropped) animate(dropped, { opacity: [0.4, 1] }, reducedFade);
      const pending = pendingReorder.current;
      pendingReorder.current = null;
      dragActiveRef.current = false;
      if (pending?.changed) reorder.current(pending.keys);
      setPicked(null);
      setPreview(null);
      setHeldSlot(null);
      setLanding(null);
      setSettling(false);
      clearSuppression();
      return;
    }

    // One read, in the layer's own space. The layer is `absolute` at `landing`, so the destination is
    // the placeholder's document position minus that origin; a scroll between the release and this
    // measure is already inside both numbers and needs no separate correction.
    const placeholderEl = root.current?.querySelector<HTMLElement>("[data-sort-placeholder]");
    const placeholderRect = placeholderEl?.getBoundingClientRect();
    const targetX = placeholderRect && landing ? placeholderRect.left + window.scrollX - landing.left : 0;
    const targetY = placeholderRect && landing ? placeholderRect.top + window.scrollY - landing.top : 0;

    const { x: vx, y: vy } = thrown.current;
    // The release velocity is handed to the springs once. Clearing it here means a rerun of this
    // effect (a motion-mode change, or a second release) cannot kick the card again.
    thrown.current = { x: 0, y: 0 };
    const animX = animate(x, targetX, vx ? { ...dragSpring, velocity: vx } : dragSpring);
    const animY = animate(y, targetY, vy ? { ...dragSpring, velocity: vy } : dragSpring);
    const animR = animate(rotate, 0, dragSettle);
    const animS = animate(scale, 1, dragSettle);

    let cancelled = false;
    const stopAll = () => {
      cancelled = true;
      animX.stop();
      animY.stop();
      animR.stop();
      animS.stop();
    };
    stopLandingRef.current = stopAll;
    void Promise.all([animX, animY, animR, animS]).then(() => {
      if (cancelled) return;
      if (stopLandingRef.current === stopAll) stopLandingRef.current = null;
      dragActiveRef.current = false;
      const pending = pendingReorder.current;
      pendingReorder.current = null;
      if (pending?.changed) {
        reorder.current(pending.keys);
      }
      setPicked(null);
      setPreview(null);
      setHeldSlot(null);
      setLanding(null);
      setSettling(false);
      clearSuppression();
    });

    return () => {
      // Only a genuine restart owns the landing now: `release` (a newer drop) or the motion mode.
      // `landing` is deliberately out of the dependency array — it is set once per release and read
      // here, so listing it would restart the springs the moment the layer switches spaces.
      // `onReorder` is out too, through the ref: an unrelated parent render must not interrupt a
      // landing in flight. `settling` is left alone for the effect that replaces this one; the
      // promise above is cancelled so a stopped animation cannot settle the state underneath it.
      if (stopLandingRef.current === stopAll) stopLandingRef.current = null;
      stopAll();
    };
  }, [release, full, fade]);

  // Soft compositor-only WAAPI re-entry pulse when the hatched drop slot moves to a new column/position.
  useEffect(() => {
    if (!full || swapTick <= 0 || !placeholderRef.current) return;
    if (typeof placeholderRef.current.animate !== "function") return;
    placeholderRef.current.animate(
      [{ opacity: 0.45, transform: "scale(0.984)" }, { opacity: 1, transform: "scale(1)" }],
      dragSlotPulse,
    );
  }, [swapTick, full]);

  // Keep document-space slots fresh after every masonry reorder so dragging differently-sized widgets
  // across columns always matches the real live slot geometry without stale dead-zones or oscillation.
  useLayoutEffect(() => {
    const held = hold.current;
    if (!held?.live || !preview) return;
    const allItems = [...root.current?.querySelectorAll<HTMLElement>("[data-sort-key]") ?? []];
    if (allItems.length !== held.preview.length) return;
    const sx = window.scrollX;
    const sy = window.scrollY;
    held.docSlots = allItems.map(item => {
      const b = item.getBoundingClientRect();
      return {
        left: b.left + sx,
        top: b.top + sy,
        width: b.width,
        height: b.height,
        cx: b.left + sx + b.width / 2,
        cy: b.top + sy + b.height / 2,
      };
    });
  }, [preview]);

  useEffect(() => () => {
    clearTimeout(timer.current);
    clearTimeout(suppressTimer.current);
    cancelAnimationFrame(tiltRaf.current);
    x.stop();
    y.stop();
    rotate.stop();
    scale.stop();
    document.body.classList.remove("is-sorting");
    const element = root.current;
    const pointer = hold.current?.pointer;
    if (element && pointer !== undefined && element.hasPointerCapture(pointer)) {
      element.releasePointerCapture(pointer);
    }
  }, [x, y, rotate, scale]);

  // After the drop commits and the real card is back in the tree, put focus back on it. This has to
  // be an effect rather than part of the landing branch above: there the placeholder is still
  // mounted, so the card being restored is not in the list yet.
  useEffect(() => {
    if (picked === null) restoreFocus();
  }, [picked]);

  useEffect(() => {
    if (hold.current && (hold.current.original.length !== items.length || hold.current.original.some(key => !byKey.has(key)))) {
      finish(true);
    }
  }, [items]);

  // Track pointermove/pointerup/pointercancel on `window` so `display: contents` on the list
  // root never drops pointer capture across column gutters, sidebars, or portalled drag layers.
  const abortImmediately = () => {
    clearTimeout(timer.current);
    cancelAnimationFrame(tiltRaf.current);
    tiltRaf.current = 0;
    const held = hold.current;
    hold.current = null;
    if (!dragActiveRef.current && !pendingReorder.current && !stopLandingRef.current) return;
    clearTimeout(suppressTimer.current);
    suppress.current = false;
    document.body.classList.remove("is-sorting");
    const stopLanding = stopLandingRef.current;
    stopLandingRef.current = null;
    stopLanding?.();
    const pending = pendingReorder.current;
    pendingReorder.current = null;
    dragActiveRef.current = false;
    thrown.current = { x: 0, y: 0 };
    tiltSmooth.current = 0;
    x.stop();
    y.stop();
    rotate.stop();
    scale.stop();
    x.set(0);
    y.set(0);
    rotate.set(0);
    scale.set(1);
    if (!held?.live && pending?.changed && !pending.cancel) {
      reorder.current(pending.keys);
    }
    setPicked(null);
    setPreview(null);
    setHeldSlot(null);
    setLanding(null);
    setLifted(false);
    setSettling(false);
  };

  const dragActionsRef = useRef({
    move: (_e: PointerEvent) => {},
    up: (_e: PointerEvent) => {},
    cancel: (_e: PointerEvent) => {},
    abort: () => {},
  });
  dragActionsRef.current.abort = abortImmediately;
  dragActionsRef.current.move = (event: PointerEvent) => {
    const held = hold.current;
    if (!held || held.pointer !== event.pointerId) return;

    held.dx = event.clientX - held.startX;
    held.dy = event.clientY - held.startY;

    if (!held.live) {
      const dist = Math.hypot(held.dx, held.dy);
      if (immediate || eager) {
        if (dist >= DRAG_SLOP) {
          clearTimeout(timer.current);
          startDrag(held);
        }
      } else if (dist > 6) {
        clearTimeout(timer.current);
        hold.current = null;
      }
      return;
    }

    event.preventDefault();
    const now = performance.now();
    track.current.x.add(event.clientX, now);
    track.current.y.add(event.clientY, now);

    x.set(held.dx);
    y.set(held.dy);

    const origin = held.slots[held.originalIndex] || held.initialRect;
    const floatingCenterX = origin.left + origin.width / 2 + held.dx + window.scrollX;
    const floatingCenterY = origin.top + origin.height / 2 + held.dy + window.scrollY;
    const activeSlots = held.docSlots.length ? held.docSlots : held.slots;

    const distances = activeSlots.map(slot => {
      const scx = slot.cx ?? (slot.left + slot.width / 2);
      const scy = slot.cy ?? (slot.top + slot.height / 2);
      return (floatingCenterX - scx) ** 2 + (floatingCenterY - scy) ** 2;
    });
    const to = distances.indexOf(Math.min(...distances));

    if (to !== -1) {
      const currentPos = held.preview.indexOf(held.key);
      if (to !== currentPos) {
        const curDist = currentPos >= 0 ? distances[currentPos] : Infinity;
        const targetSlot = activeSlots[to];
        const padX = targetSlot ? targetSlot.width * 0.12 : 0;
        const padY = targetSlot ? targetSlot.height * 0.12 : 0;
        const insideTarget = Boolean(
          targetSlot &&
          floatingCenterX >= targetSlot.left + padX &&
          floatingCenterX <= targetSlot.left + targetSlot.width - padX &&
          floatingCenterY >= targetSlot.top + padY &&
          floatingCenterY <= targetSlot.top + targetSlot.height - padY,
        );
        if ((insideTarget || distances[to] < curDist * 0.72) && now - held.lastSwapAt >= 48) {
          held.lastSwapAt = now;
          const next = held.preview.filter(k => k !== held.key);
          next.splice(to, 0, held.key);
          held.preview = next;
          setSwapTick(t => t + 1);
          setPreview([...next]);
        }
      }
    }
  };
  dragActionsRef.current.up = (event: PointerEvent) => {
    const held = hold.current;
    if (!held || held.pointer !== event.pointerId) return;
    finish(false);
  };
  dragActionsRef.current.cancel = (event: PointerEvent) => {
    const held = hold.current;
    if (!held || held.pointer !== event.pointerId) return;
    finish(true);
  };

  useEffect(() => {
    const onMove = (e: PointerEvent) => dragActionsRef.current.move(e);
    const onUp = (e: PointerEvent) => dragActionsRef.current.up(e);
    const onCancel = (e: PointerEvent) => dragActionsRef.current.cancel(e);
    const onAbort = () => dragActionsRef.current.abort();
    const onVisibility = () => { if (document.hidden) dragActionsRef.current.abort(); };
    window.addEventListener("pointermove", onMove, { passive: false });
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("ui-view-leave", onAbort);
    window.addEventListener("blur", onAbort);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("ui-view-leave", onAbort);
      window.removeEventListener("blur", onAbort);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !hold.current) return;
      event.preventDefault();
      finish(true);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  return (
    <div
      ref={root}
      role="list"
      aria-label={label}
      data-sortable=""
      data-picked={picked ?? ""}
      className="contents"
      onClickCapture={event => {
        if (suppress.current) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
      onPointerDown={event => {
        suppress.current = false;
        clearTimeout(suppressTimer.current);
        if (event.button !== 0) return;
        const target = event.target as Element;
        if (target.closest(INTERACTIVE)) return;
        const node = target.closest<HTMLElement>("[data-sort-key]");
        if (!node) return;
        const key = node.dataset.sortKey;
        if (!key) return;

        // Interruptible landing: if a previous widget is mid-settle, capture full committed key order
        // before flushing the settling state so zero widget keys are ever dropped from `original`.
        const committedOrder = settling
          ? (pendingReorder.current?.changed && !pendingReorder.current.cancel ? pendingReorder.current.keys : order)
          : nodes().map(item => item.dataset.sortKey!);
        const rect = node.getBoundingClientRect();
        if (settling) abortImmediately();

        clearTimeout(timer.current);
        const original = committedOrder.length === items.length ? committedOrder : items.map(item => item.key);
        const originalIndex = original.indexOf(key);
        if (originalIndex === -1) return;
        const held: Hold = {
          key,
          pointer: event.pointerId,
          startX: event.clientX,
          startY: event.clientY,
          startScrollX: window.scrollX,
          startScrollY: window.scrollY,
          dx: 0,
          dy: 0,
          live: false,
          original,
          preview: original,
          slots: [],
          docSlots: [],
          lastSwapAt: 0,
          originalIndex,
          initialRect: { left: rect.left, top: rect.top, width: rect.width, height: rect.height },
        };
        hold.current = held;

        if (immediate) {
          // In immediate mode, startDrag will trigger as soon as displacement reaches threshold
        } else {
          timer.current = setTimeout(() => {
            if (hold.current === held) startDrag(held);
          }, delay);
        }
      }}
      onKeyDown={event => {
        if (isComposing(event)) return;
        if (event.key === "Escape" && hold.current) {
          event.preventDefault();
          event.stopPropagation();
          finish(true);
          return;
        }
        if (!event.altKey || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
        const node = (event.target as Element).closest<HTMLElement>("[data-sort-key]");
        if (!node) return;
        event.preventDefault();
        event.stopPropagation();
        const index = order.indexOf(node.dataset.sortKey!);
        const to = Math.max(0, Math.min(order.length - 1, index + (["ArrowLeft", "ArrowUp"].includes(event.key) ? -1 : 1)));
        const next = order.slice();
        next.splice(index, 1);
        next.splice(to, 0, node.dataset.sortKey!);
        onReorder(next);
        node.focus({ preventScroll: true });
      }}
    >
      {order.map(key => {
        const item = byKey.get(key);
        if (!item) return null;
        if (picked === key) {
          return (
            <div
              key={key}
              ref={placeholderRef}
              data-sort-key={key}
              data-sort-placeholder=""
              data-settling={settling ? "true" : undefined}
              role="listitem"
              className="ff-drag-placeholder mb-4 flex min-w-0 break-inside-avoid flex-col"
              style={{
                width: heldSlot?.width ? `${heldSlot.width}px` : undefined,
                height: heldSlot?.height ? `${heldSlot.height}px` : undefined,
                minHeight: heldSlot?.height ? `${heldSlot.height}px` : undefined,
              }}
            />
          );
        }
        const nodeContent = settledKeysRef.current.has(key)
          ? <ForceSettled>{item.node}</ForceSettled>
          : item.node;
        return (
          <motion.div
            key={key}
            data-sort-key={key}
            role="listitem"
            tabIndex={focusable ? 0 : undefined}
            aria-label={item.label}
            aria-grabbed={picked === key || undefined}
            className="relative min-w-0 outline-none focus-visible:ring-1 focus-visible:ring-ring"
            layout={full ? "position" : false}
            transition={dragSettle}
          >
            {nodeContent}
          </motion.div>
        );
      })}

      {picked && heldSlot && byKey.has(picked) && typeof document !== "undefined"
        ? createPortal(
            <div data-ui-root="" data-ui-portal="" className="contents">
              <motion.div
                data-sort-flying=""
                data-settling={settling ? "true" : undefined}
                className={landing ? "pointer-events-none absolute" : "pointer-events-none fixed"}
                style={{
                  zIndex: 9999,
                  left: landing ? landing.left : heldSlot.left,
                  top: landing ? landing.top : heldSlot.top,
                  width: heldSlot.width,
                  height: heldSlot.height,
                  x,
                  y,
                  rotate,
                  scale,
                }}
              >
                <div className={"ff-drag-flying h-full w-full" + (lifted ? " is-lifted" : "")} data-settling={settling ? "true" : undefined}>
                  <ForceSettled>{byKey.get(picked)!.node}</ForceSettled>
                </div>
              </motion.div>
            </div>,
            document.body,
          )
        : null}
    </div>
  );
}
