import { createContext, memo, startTransition, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";

type WatchApi = {
  watchVisible: (node: HTMLElement, changed: (near: boolean) => void) => () => void;
  watchHeight: (node: HTMLElement, changed: (height: number) => void) => () => void;
};
const WindowContext = createContext<WatchApi | null>(null);

// Velocity threshold (px/ms) above which mounting newly entered heavy turn bodies is briefly deferred
// until the fling decelerates (48ms settle), keeping 240–300Hz scroll frames pinned under 2ms.
const FLING_SPEED_PX_PER_MS = 2.0;
const FLING_JUMP_PX = 480;
const FLING_SETTLE_MS = 48;

// A window-local layout registry, not a transcript cache. One IntersectionObserver, one shared
// ResizeObserver, and one passive velocity tracker per pane; visibility batches flush concurrently
// via startTransition so scrolling never stalls on synchronous heavy turn mounts.
export function WindowedList({ root, enabled, children }: { root: RefObject<HTMLDivElement | null>; enabled: boolean; children: ReactNode }) {
  const registry = useMemo(() => ({
    observer: null as IntersectionObserver | null,
    entries: new Map<HTMLElement, (near: boolean) => void>(),
    resizeObserver: null as ResizeObserver | null,
    heightEntries: new Map<HTMLElement, (height: number) => void>(),
  }), []);
  const api = useMemo<WatchApi>(() => ({
    watchVisible: (node, changed) => {
      registry.entries.set(node, changed); registry.observer?.observe(node);
      return () => { registry.observer?.unobserve(node); registry.entries.delete(node); };
    },
    watchHeight: (node, changed) => {
      registry.heightEntries.set(node, changed); registry.resizeObserver?.observe(node);
      return () => { registry.resizeObserver?.unobserve(node); registry.heightEntries.delete(node); };
    },
  }), [registry]);

  useLayoutEffect(() => {
    if (!enabled) return;
    const scroller = root.current;
    const pending = new Map<HTMLElement, boolean>();
    let rafId = 0;
    let scrollRafId = 0;
    let settleTimer: ReturnType<typeof setTimeout> | undefined;
    let lastTop = scroller?.scrollTop ?? 0;
    let lastScrollAt = performance.now();
    let fastScrolling = false;

    const armSettle = () => {
      if (settleTimer !== undefined) clearTimeout(settleTimer);
      settleTimer = setTimeout(() => {
        settleTimer = undefined;
        fastScrolling = false;
        scheduleFlush();
      }, FLING_SETTLE_MS);
    };

    const flush = (allowMount: boolean) => {
      if (!pending.size) return;
      const batch: Array<[(near: boolean) => void, boolean]> = [];
      let deferred = false;
      for (const [node, near] of pending) {
        if (!allowMount && near) { deferred = true; continue; }
        pending.delete(node);
        const cb = registry.entries.get(node);
        if (cb) batch.push([cb, near]);
      }
      if (deferred && settleTimer === undefined) armSettle();
      if (!batch.length) return;
      startTransition(() => {
        for (const [cb, near] of batch) cb(near);
      });
    };

    const scheduleFlush = () => {
      // Read live fastScrolling inside RAF so a settle/deceleration occurring while a RAF is queued
      // never executes a stale flush(false) closure and strands visible items in pending.
      if (!rafId) {
        rafId = requestAnimationFrame(() => {
          rafId = 0;
          flush(!fastScrolling);
        });
      }
    };

    const sampleScroll = () => {
      scrollRafId = 0;
      if (!scroller) return;
      const now = performance.now();
      const top = scroller.scrollTop;
      const delta = Math.abs(top - lastTop);
      const dt = Math.max(1, now - lastScrollAt);
      const speed = delta / dt;
      lastTop = top;
      lastScrollAt = now;
      const isFast = delta >= FLING_JUMP_PX || speed > FLING_SPEED_PX_PER_MS;
      if (isFast) {
        fastScrolling = true;
        armSettle();
      } else if (fastScrolling && delta > 0) {
        // Active scroll decelerated below fling threshold: resume mounting immediately instead of staying blank.
        fastScrolling = false;
        if (settleTimer !== undefined) { clearTimeout(settleTimer); settleTimer = undefined; }
        scheduleFlush();
      }
    };

    const onScroll = () => {
      // Never read scroller.scrollTop synchronously inside scroll events; batch once per RAF.
      if (!scrollRafId) scrollRafId = requestAnimationFrame(sampleScroll);
    };

    const observer = new IntersectionObserver(entries => {
      // Detect large single-frame jumps before committing new mounts on frame 1.
      if (scroller && !fastScrolling) {
        const delta = Math.abs(scroller.scrollTop - lastTop);
        if (delta >= FLING_JUMP_PX) {
          fastScrolling = true;
          lastTop = scroller.scrollTop;
          lastScrollAt = performance.now();
          armSettle();
        }
      }
      for (const entry of entries) {
        pending.set(entry.target as HTMLElement, entry.isIntersecting);
      }
      scheduleFlush();
    }, { root: scroller, rootMargin: "560px 0px" });

    const resizeObserver = new ResizeObserver(entries => {
      for (const entry of entries) {
        const value = entry.contentRect.height;
        if (value > 0) registry.heightEntries.get(entry.target as HTMLElement)?.(value);
      }
    });

    registry.observer = observer;
    registry.resizeObserver = resizeObserver;
    scroller?.addEventListener("scroll", onScroll, { passive: true });
    for (const node of registry.entries.keys()) observer.observe(node);
    for (const node of registry.heightEntries.keys()) resizeObserver.observe(node);

    return () => {
      if (rafId) cancelAnimationFrame(rafId);
      if (scrollRafId) cancelAnimationFrame(scrollRafId);
      clearTimeout(settleTimer);
      scroller?.removeEventListener("scroll", onScroll);
      pending.clear();
      registry.observer = null; observer.disconnect();
      registry.resizeObserver = null; resizeObserver.disconnect();
    };
  }, [registry, root, enabled]);

  return <WindowContext.Provider value={enabled ? api : null}>{children}</WindowContext.Provider>;
}

export const WindowedItem = memo(function WindowedItem({ index, pinned, estimate = 560, attributes = {}, className = "", children }: { index: number; pinned: boolean; estimate?: number; attributes?: { [key: `data-${string}`]: string | number | boolean | undefined }; className?: string; children: ReactNode }) {
  const api = useContext(WindowContext), ref = useRef<HTMLDivElement>(null), height = useRef(estimate);
  const [near, setNear] = useState(index < 2), draw = !api || near || pinned;
  useLayoutEffect(() => {
    const node = ref.current; if (!node || !api) return;
    return api.watchVisible(node, visible => {
      // Do not take focused controls or a person's selection out from under them.
      if (!visible && (node.contains(document.activeElement) || window.getSelection()?.containsNode(node, true))) return;
      setNear(prev => (prev === visible ? prev : visible));
    });
  }, [api]);
  useLayoutEffect(() => {
    const node = ref.current; if (!node || !draw || !api) return;
    return api.watchHeight(node, value => {
      if (Math.abs(height.current - value) >= 1) height.current = value;
    });
  }, [draw, api]);
  return <div ref={ref} {...attributes} data-windowed-item={index} data-windowed-drawn={draw ? "true" : "false"} className={"flex flex-col " + className} style={draw ? undefined : { height: height.current }}>
    {draw ? children : null}
  </div>;
});
