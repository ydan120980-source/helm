import { useCallback, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";

const HANDLE_SIZE = 5;

function readStoredSize(key?: string): number | null {
  if (!key) return null;
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return null;
    const parsed = Number(raw);
    return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
  } catch {
    return null;
  }
}

function writeStoredSize(key: string | undefined, value: number) {
  if (!key) return;
  try {
    localStorage.setItem(key, String(Math.round(value * 1000) / 1000));
  } catch {
    /* ignore storage limits */
  }
}

export function SplitPane({
  direction,
  initialSize,
  minFirst = 160,
  minSecond = 200,
  collapseAt,
  storageKey,
  first,
  second,
  className = "",
  ariaLabel = "调整分栏大小",
}: {
  direction: "horizontal" | "vertical";
  initialSize: number;
  minFirst?: number;
  minSecond?: number;
  collapseAt?: number;
  storageKey?: string;
  first: ReactNode;
  second: ReactNode;
  className?: string;
  ariaLabel?: string;
}) {
  const isRatio = initialSize > 0 && initialSize <= 1;
  const [size, setSize] = useState<number>(() => readStoredSize(storageKey) ?? initialSize);
  const [collapsed, setCollapsed] = useState(false);
  const [dragging, setDragging] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const dragState = useRef<{ startCoord: number; startPx: number; totalPx: number } | null>(null);
  const latestSize = useRef(size);
  latestSize.current = size;
  const effectiveDirection = collapsed ? "vertical" : direction;
  const effMinFirst = collapsed ? Math.min(minFirst, 180) : minFirst;
  const effMinSecond = collapsed ? Math.min(minSecond, 200) : minSecond;

  useLayoutEffect(() => {
    if (direction !== "horizontal" || !collapseAt) {
      setCollapsed(false);
      return;
    }
    const el = rootRef.current;
    if (!el) return;
    const sync = (width: number) => {
      if (width > 0) setCollapsed(width < collapseAt);
    };
    sync(el.getBoundingClientRect().width);
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(entries => {
      const width = entries[0]?.contentRect.width ?? el.getBoundingClientRect().width;
      sync(width);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [direction, collapseAt]);

  const clampPx = useCallback((candidatePx: number, totalPx: number) => {
    const usable = Math.max(0, totalPx - HANDLE_SIZE);
    if (usable <= 0) return candidatePx;
    if (usable < effMinFirst + effMinSecond) {
      return Math.max(40, Math.min(usable - 40, candidatePx));
    }
    return Math.max(effMinFirst, Math.min(usable - effMinSecond, candidatePx));
  }, [effMinFirst, effMinSecond]);

  const measureTotal = useCallback(() => {
    const el = rootRef.current;
    if (!el) return 0;
    const rect = el.getBoundingClientRect();
    return effectiveDirection === "horizontal" ? rect.width : rect.height;
  }, [effectiveDirection]);

  const currentPx = useCallback((totalPx: number) => {
    const val = latestSize.current;
    if (val <= 1) return Math.round(totalPx * val);
    return val;
  }, []);

  const commitValue = useCallback((nextPx: number, totalPx: number) => {
    const clamped = clampPx(nextPx, totalPx);
    const nextStored = isRatio && totalPx > 0 ? Math.max(0.08, Math.min(0.92, clamped / totalPx)) : Math.round(clamped);
    setSize(nextStored);
    return nextStored;
  }, [clampPx, isRatio]);

  useEffect(() => {
    if (!dragging) return;
    const onMove = (e: PointerEvent) => {
      const ds = dragState.current;
      if (!ds) return;
      const coord = effectiveDirection === "horizontal" ? e.clientX : e.clientY;
      commitValue(ds.startPx + (coord - ds.startCoord), ds.totalPx);
    };
    const onEnd = () => {
      dragState.current = null;
      setDragging(false);
      if (!collapsed) writeStoredSize(storageKey, latestSize.current);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
    };
  }, [dragging, effectiveDirection, collapsed, commitValue, storageKey]);

  const onHandlePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const totalPx = measureTotal();
    if (!totalPx) return;
    const coord = effectiveDirection === "horizontal" ? e.clientX : e.clientY;
    dragState.current = { startCoord: coord, startPx: currentPx(totalPx), totalPx };
    try { e.currentTarget.setPointerCapture(e.pointerId); } catch { /* ok */ }
    setDragging(true);
  };

  const onHandleDoubleClick = () => {
    setSize(initialSize);
    if (!collapsed) writeStoredSize(storageKey, initialSize);
  };

  const onHandleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const dec = effectiveDirection === "horizontal" ? e.key === "ArrowLeft" : e.key === "ArrowUp";
    const inc = effectiveDirection === "horizontal" ? e.key === "ArrowRight" : e.key === "ArrowDown";
    if (!dec && !inc && e.key !== "Home") return;
    e.preventDefault();
    if (e.key === "Home") {
      onHandleDoubleClick();
      return;
    }
    const totalPx = measureTotal() || 1000;
    const step = e.shiftKey ? 48 : 16;
    const stored = commitValue(currentPx(totalPx) + (inc ? step : -step), totalPx);
    if (!collapsed) writeStoredSize(storageKey, stored);
  };

  const effectiveSize = collapsed && !isRatio ? 0.44 : size;
  const firstBasis = effectiveSize <= 1 ? `${(effectiveSize * 100).toFixed(3)}%` : `${Math.round(effectiveSize)}px`;
  const firstStyle: CSSProperties = effectiveDirection === "horizontal"
    ? { flex: `0 0 ${firstBasis}`, minWidth: `min(${effMinFirst}px, 45%)`, maxWidth: `calc(100% - min(${effMinSecond}px, 45%) - ${HANDLE_SIZE}px)` }
    : { flex: `0 0 ${firstBasis}`, minHeight: `min(${effMinFirst}px, 45%)`, maxHeight: `calc(100% - min(${effMinSecond}px, 45%) - ${HANDLE_SIZE}px)` };

  return (
    <div
      ref={rootRef}
      data-split-pane={effectiveDirection}
      data-dragging={dragging ? "true" : undefined}
      className={`pj-split-pane ${effectiveDirection === "horizontal" ? "pj-split-pane-h" : "pj-split-pane-v"} ${className}`.trim()}
    >
      <div className="pj-split-pane-first" style={firstStyle}>
        {first}
      </div>
      <div
        role="separator"
        tabIndex={0}
        aria-label={ariaLabel}
        aria-orientation={effectiveDirection === "horizontal" ? "vertical" : "horizontal"}
        className="pj-split-handle"
        onPointerDown={onHandlePointerDown}
        onDoubleClick={onHandleDoubleClick}
        onKeyDown={onHandleKeyDown}
      />
      <div className="pj-split-pane-second">
        {second}
      </div>
    </div>
  );
}
