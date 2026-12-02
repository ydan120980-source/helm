import { useEffect, useRef, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { IconEye, IconEyeOff } from "@tabler/icons-react";
import { data, instant, reducedFade, spring, staggerDelay } from "@ui/design/motion";
import { SizeProvider } from "@/lib/size-context";
import { cn } from "@/lib/utils";
import { chartTone, type ChartTone } from "./charts/tones";
import { useKitMotion } from "./motion-mode";

export const MINI_SINGLE_WIDTH = 368;
export const MINI_DUAL_WIDTH = 672;

/** Outer two-layer mini-window root; keeps `#card` id and reports exact logical width/height to host. */
export function MiniFrame({
  drawerOpen,
  hostExpanded,
  nativeResize = false,
  onMeasure,
  children,
}: {
  drawerOpen: boolean;
  hostExpanded?: boolean;
  nativeResize?: boolean;
  onMeasure?: (size: { width: number; height: number; widthChanged: boolean }) => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const measureRef = useRef(onMeasure);
  measureRef.current = onMeasure;
  const lastSizeRef = useRef<{ width: number; height: number } | null>(null);
  const expanded = hostExpanded ?? drawerOpen;

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const width = expanded ? MINI_DUAL_WIDTH : MINI_SINGLE_WIDTH;
    let rafId = 0;
    let heightTimer = 0;
    const flush = (force = false) => {
      rafId = 0;
      const rect = el.getBoundingClientRect();
      const height = Math.ceil(rect.height || el.offsetHeight);
      if (height <= 0) return;
      const prev = lastSizeRef.current;
      const widthChanged = prev !== null && prev.width !== width;
      if (!force && prev && prev.width === width && Math.abs(prev.height - height) <= 1) return;
      lastSizeRef.current = { width, height };
      measureRef.current?.({ width, height, widthChanged });
    };
    const schedule = () => {
      if (heightTimer) window.clearTimeout(heightTimer);
      heightTimer = window.setTimeout(() => {
        heightTimer = 0;
        if (!rafId) rafId = window.requestAnimationFrame(() => flush(false));
      }, 24);
    };
    flush(true);
    const observer = new ResizeObserver(schedule);
    observer.observe(el);
    return () => {
      observer.disconnect();
      if (rafId) window.cancelAnimationFrame(rafId);
      if (heightTimer) window.clearTimeout(heightTimer);
    };
  }, [expanded]);

  return (
    <SizeProvider size="compact">
      <main
        id="card"
        ref={ref}
        className="mini-frame"
        data-mini-root=""
        data-drawer-open={drawerOpen ? "true" : "false"}
        data-native-resize={nativeResize ? "true" : "false"}
        aria-label="Helm 小窗"
      >
        {children}
      </main>
    </SizeProvider>
  );
}

/** Layer-1 inset rounded panel sitting cleanly on the Helm --bg window chrome. */
export function MiniPanel({
  className,
  children,
  "data-mini-panel": tag,
}: {
  className?: string;
  children: ReactNode;
  "data-mini-panel"?: string;
}) {
  return (
    <div className={cn("mini-panel", className)} data-mini-panel={tag ?? ""}>
      {children}
    </div>
  );
}

/** Layer-2 card sitting directly inside a Layer-1 inset panel (zero 3rd-layer card nesting). */
export function MiniSurface({
  className,
  children,
  "data-mini-card": tag,
}: {
  className?: string;
  children: ReactNode;
  "data-mini-card"?: string;
}) {
  return (
    <section className={cn("mini-surface", className)} data-mini-card={tag ?? ""}>
      {children}
    </section>
  );
}

/** Leftward expandable DIY widget drawer: syncs with native HWND glide on Tauri, or spring.edge in browser preview. */
export function MiniDrawerPanel({
  open,
  nativeResize = false,
  onExitComplete,
  children,
}: {
  open: boolean;
  nativeResize?: boolean;
  onExitComplete?: () => void;
  children: ReactNode;
}) {
  const { mode, full } = useKitMotion();
  const off = mode === "off";
  if (nativeResize) {
    const glide = off ? instant : reducedFade;
    return (
      <AnimatePresence initial={false} onExitComplete={onExitComplete}>
        {open ? (
          <motion.aside
            key="mini-drawer"
            className="mini-drawer-pane mini-drawer-native"
            aria-label="小组件空间"
            data-mini-drawer=""
            initial={off ? false : { opacity: 0.35 }}
            animate={{ opacity: 1 }}
            exit={off ? { opacity: 0 } : { opacity: 0.15, transition: glide }}
            transition={glide}
          >
            <div className="mini-drawer-inner">{children}</div>
          </motion.aside>
        ) : null}
      </AnimatePresence>
    );
  }
  const enter = off ? instant : full ? spring.edge : reducedFade;
  const exit = off ? instant : full ? spring.edge.exit : reducedFade;
  return (
    <AnimatePresence initial={false} onExitComplete={onExitComplete}>
      {open ? (
        <motion.aside
          key="mini-drawer"
          className="mini-drawer-pane"
          aria-label="小组件空间"
          data-mini-drawer=""
          initial={full ? { width: 0, opacity: 0 } : { opacity: 0 }}
          animate={full ? { width: 304, opacity: 1 } : { opacity: 1 }}
          exit={full ? { width: 0, opacity: 0, transition: exit } : { opacity: 0, transition: exit }}
          transition={enter}
        >
          <motion.div
            className="mini-drawer-inner"
            initial={full ? { x: 8 } : false}
            animate={full ? { x: 0 } : undefined}
            exit={full ? { x: 6, transition: exit } : undefined}
            transition={enter}
          >
            {children}
          </motion.div>
        </motion.aside>
      ) : null}
    </AnimatePresence>
  );
}

/** Snappy non-blocking tab content swapper using spring.fast (never blanks to opacity 0 to avoid flash). */
export function MiniTabPanel({
  tabKey,
  children,
}: {
  tabKey: string;
  children: ReactNode;
}) {
  const { mode, full } = useKitMotion();
  const off = mode === "off";
  const enter = off ? instant : full ? spring.fast : reducedFade;
  return (
    <motion.div
      key={tabKey}
      className="flex flex-col gap-3"
      data-mini-tab-panel={tabKey}
      initial={off ? false : full ? { opacity: 0.9, y: 2 } : { opacity: 0.92 }}
      animate={{ opacity: 1, y: 0 }}
      transition={enter}
    >
      {children}
    </motion.div>
  );
}

/** 2x2 flat --soft Bento metric tiles inside ONE Layer-2 card (zero 3rd-layer shadow/border). */
export interface MiniKpiCell {
  key: string;
  label: string;
  value: string;
  sub: string;
  unknown?: boolean;
}

export function MiniKpiGrid({ items }: { items: MiniKpiCell[] }) {
  return (
    <div className="mini-kpi-grid" data-mini-kpi-grid="">
      {items.map(item => (
        <div key={item.key} className="mini-kpi-cell" data-mini-kpi={item.key}>
          <span className="mini-kpi-label">{item.label}</span>
          <span className="mini-kpi-value" data-value={item.unknown ? "unknown" : undefined}>
            {item.value}
          </span>
          <span className="mini-kpi-sub">{item.sub}</span>
        </div>
      ))}
    </div>
  );
}

/** Subtle low-quota / exhausted highlight strip adhering to tokens.css --warn-soft. */
export function MiniWarnStrip({
  active,
  children,
}: {
  active: boolean;
  children: ReactNode;
}) {
  return <div className={active ? "mini-warn-strip" : undefined}>{children}</div>;
}

/** Per-window eye toggle for pinning up to 2 quota windows onto the Windows taskbar Dock bar. */
export function MiniEyeToggle({
  pinned,
  label,
  onClick,
}: {
  pinned: boolean;
  label: string;
  onClick: () => void;
}) {
  const { full } = useKitMotion();
  return (
    <motion.button
      type="button"
      className="mini-eye-btn"
      data-dock-eye=""
      data-active={pinned ? "true" : "false"}
      aria-label={label}
      aria-pressed={pinned}
      title={label}
      whileTap={full ? { scale: 0.92 } : undefined}
      transition={spring.fast}
      onClick={event => {
        event.stopPropagation();
        onClick();
      }}
    >
      {pinned ? <IconEye size={14} aria-hidden="true" /> : <IconEyeOff size={14} aria-hidden="true" />}
    </motion.button>
  );
}

/** Colored dot legend under StatsToken shares matching Helm Palette C ramp. */
export function MiniShareLegend({
  items,
}: {
  items: { key: string; label: string; pct: number; tone: ChartTone }[];
}) {
  return (
    <div className="mini-share-legend" data-mini-share-legend="">
      {items.map(item => (
        <span key={item.key} className="mini-share-legend-item">
          <i className={cn("mini-share-dot", chartTone(item.tone).background)} aria-hidden="true" />
          <span>
            {item.label} {item.pct}%
          </span>
        </span>
      ))}
    </div>
  );
}

/** Compact Palette-C stacked trend columns for the Stats tab (hourly or daily). */
export interface MiniTrendColumn {
  key: string;
  label: string;
  under?: boolean;
  segments: { key: string; value: number; tone: ChartTone }[];
}

export function MiniTrendColumns({
  columns,
  axis,
  "aria-label": ariaLabel,
}: {
  columns: MiniTrendColumn[];
  axis: string[];
  "aria-label": string;
}) {
  const { full } = useKitMotion();
  const totals = columns.map(col => col.segments.reduce((s, seg) => s + seg.value, 0));
  const max = Math.max(...totals, 0) || 1;
  return (
    <div className="flex flex-col gap-1" role="img" aria-label={ariaLabel} data-mini-trend="">
      <div
        className="mini-trend-cols"
        style={{ gridTemplateColumns: `repeat(${Math.max(1, columns.length)}, minmax(0, 1fr))` }}
      >
        {columns.map((col, idx) => {
          const sum = col.segments.reduce((s, seg) => s + seg.value, 0);
          const colPct = sum > 0 ? Math.max(6, Math.min(100, (sum / max) * 100)) : 0;
          const floored = col.segments.map(seg => (seg.value > 0 ? Math.max(3, (seg.value / sum) * colPct) : 0));
          const flooredSum = floored.reduce((a, b) => a + b, 0);
          const norm = flooredSum > 100 ? 100 / flooredSum : 1;
          return (
            <div key={col.key} className="mini-trend-col">
              <motion.div
                className="mini-trend-stack origin-bottom"
                initial={full ? { scaleY: 0 } : false}
                animate={{ scaleY: 1 }}
                transition={full ? { ...data.enter, delay: staggerDelay(idx) / 3 } : instant}
              >
                {col.segments.map((seg, segIdx) => {
                  const pct = Number((floored[segIdx] * norm).toFixed(2));
                  return seg.value > 0 ? (
                    <motion.i
                      key={seg.key}
                      className={cn("mini-trend-seg", chartTone(seg.tone).background)}
                      initial={false}
                      animate={{ height: `${pct}%` }}
                      transition={full ? data.update : instant}
                    />
                  ) : null;
                })}
              </motion.div>
              {col.under ? (
                <span
                  className="mini-trend-hatch"
                  title={col.label + " 含未计价 Token，费用为下限估算"}
                  aria-label={col.label + " 含未计价 Token"}
                />
              ) : null}
            </div>
          );
        })}
      </div>
      <div className="flex justify-between text-micro tabular-nums text-muted-foreground pt-2.5">
        {axis.map((tick, idx) => (
          <span key={idx}>{tick}</span>
        ))}
      </div>
    </div>
  );
}
