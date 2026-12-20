import { type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { animate, motion, useMotionValue, useTransform } from "motion/react";
import { IconChartBar, IconEye, IconEyeOff, IconLayoutGrid } from "@tabler/icons-react";
import { data, instant, reducedFade, spring, staggerDelay } from "@ui/design/motion";
import { SizeProvider } from "@/lib/size-context";
import { cn } from "@/lib/utils";
import { AgentMark } from "./agent-mark";
import { Segmented } from "./core-controls";
import { useKitMotion } from "./motion-mode";

export const MINI_SINGLE_WIDTH = 520;

const ODOMETER_STRIP = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9";

function MiniOdometerDigit({
  character,
  index,
}: {
  character: string;
  index: number;
}) {
  const target = Number(character) * 10;
  // Mount directly at target (no slot-machine spin from 0 on tab switch);
  // critically-damped spring (data.update, bounce: 0) animates strictly on in-place value updates,
  // and cleanup stops without jumping so rapid retargets stay seamlessly interruptible.
  const offset = useMotionValue(target);
  const mountedRef = useRef(false);
  const y = useTransform(offset, value => `${-value}%`);
  useEffect(() => {
    if (!mountedRef.current) {
      mountedRef.current = true;
      offset.set(target);
      return;
    }
    const controls = animate(offset, target, { ...data.update, delay: staggerDelay(index) });
    return () => {
      controls.stop();
    };
  }, [target, index, offset]);
  return (
    <span className="odometer-digit relative inline-flex overflow-hidden leading-none" aria-hidden="true">
      <span className="invisible">{character}</span>
      <motion.span data-digit-strip className="absolute left-0 top-0 whitespace-pre leading-none" style={{ y }}>
        {ODOMETER_STRIP}
      </motion.span>
    </span>
  );
}

/** Slim critically-damped Apple odometer figure for mini-window KPIs (zero main-app barrel overhead). */
export function MiniFigure({ text }: { text: string }) {
  const { mode, full } = useKitMotion();
  if (mode === "off") return <span className="tabular-nums whitespace-pre">{text}</span>;
  if (!full) {
    return (
      <motion.span
        key={text}
        className="tabular-nums whitespace-pre"
        initial={{ opacity: 0.72 }}
        animate={{ opacity: 1 }}
        transition={reducedFade}
      >
        {text}
      </motion.span>
    );
  }
  const chars = [...text];
  const totalDigits = chars.filter(ch => /\d/.test(ch)).length;
  let seen = 0;
  return (
    <span className="inline-flex items-baseline leading-none tabular-nums" aria-label={text}>
      {chars.map((ch, idx) => {
        if (/\d/.test(ch)) {
          const fromRight = totalDigits - 1 - seen++;
          return <MiniOdometerDigit key={"d-" + fromRight} character={ch} index={fromRight} />;
        }
        return (
          <span key={"s-" + (chars.length - 1 - idx)} className="whitespace-pre" aria-hidden="true">
            {ch}
          </span>
        );
      })}
    </span>
  );
}

/** Unified fixed-viewport mini-window root filling 100% of the native window without dynamic resize churn. */
export function MiniFrame({ children }: { children: ReactNode }) {
  return (
    <SizeProvider size="compact">
      <main
        id="card"
        className="mini-frame"
        data-mini-root=""
        aria-label="Helm 小窗"
      >
        {children}
      </main>
    </SizeProvider>
  );
}

/** Smooth critically-damped content swapper (never blanks to opacity 0 to avoid flash). */
export function MiniTabPanel({
  tabKey,
  children,
  className,
}: {
  tabKey: string;
  children: ReactNode;
  className?: string;
}) {
  const { mode, full } = useKitMotion();
  const off = mode === "off";
  const enter = off ? instant : full ? { type: "spring" as const, duration: 0.16, bounce: 0 } : reducedFade;
  return (
    <motion.div
      key={tabKey}
      className={cn("flex min-h-0 flex-1 flex-col gap-3", className)}
      data-mini-tab-panel={tabKey}
      initial={off ? false : full ? { opacity: 0.78, y: 3 } : { opacity: 0.85 }}
      animate={{ opacity: 1, y: 0 }}
      transition={enter}
    >
      {children}
    </motion.div>
  );
}

/** Tactile clickable row/card with instant Apple pointer-down response. */
export function MiniInteractiveRow({
  className,
  onClick,
  ariaLabel,
  children,
  "data-mini-row": tag,
}: {
  className?: string;
  onClick: () => void;
  ariaLabel?: string;
  children: ReactNode;
  "data-mini-row"?: string;
}) {
  const { full } = useKitMotion();
  return (
    <motion.div
      role="button"
      tabIndex={0}
      aria-label={ariaLabel}
      className={cn("mini-interactive-row", className)}
      data-mini-row={tag}
      whileTap={full ? { scale: 0.992 } : undefined}
      transition={spring.fast}
      onClick={onClick}
      onKeyDown={event => {
        if (event.target !== event.currentTarget) return;
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onClick();
        }
      }}
    >
      {children}
    </motion.div>
  );
}

/** Scheme A1 top bar: fixed 「总览」「统计」 pills + horizontal wheel-scrollable Agent pills with shared spring thumb. */
export interface MiniAgentPillItem {
  id: string;
  label: string;
  isOverview?: boolean;
  isPinned?: boolean;
  icon?: "overview" | "stats";
  warn?: boolean;
}

export function MiniAgentPillBar({
  items,
  activeId,
  onChange,
}: {
  items: MiniAgentPillItem[];
  activeId: string;
  onChange: (id: string) => void;
}) {
  const { mode, full } = useKitMotion();
  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const [edges, setEdges] = useState<{ left: boolean; right: boolean }>({ left: false, right: false });
  const pinnedItems = useMemo(() => items.filter(i => i.isOverview || i.isPinned), [items]);
  const agentItems = useMemo(() => items.filter(i => !i.isOverview && !i.isPinned), [items]);
  const isPinnedActive = pinnedItems.some(i => i.id === activeId);
  const signature = agentItems.map(i => i.id).join(",");
  const thumbTransition = mode === "off" ? instant : full ? spring.moderate : reducedFade;

  useEffect(() => {
    const row = scrollerRef.current;
    if (!row) return;
    const syncEdges = () => {
      const left = row.scrollLeft > 3;
      const right = row.scrollLeft + row.clientWidth < row.scrollWidth - 3;
      setEdges(prev => (prev.left === left && prev.right === right ? prev : { left, right }));
    };
    const onWheel = (event: WheelEvent) => {
      if (row.scrollWidth <= row.clientWidth || Math.abs(event.deltaX) > Math.abs(event.deltaY)) return;
      const before = row.scrollLeft;
      row.scrollLeft += event.deltaY;
      if (row.scrollLeft !== before) event.preventDefault();
    };
    const ro = new ResizeObserver(syncEdges);
    ro.observe(row);
    row.addEventListener("scroll", syncEdges, { passive: true });
    row.addEventListener("wheel", onWheel, { passive: false });
    syncEdges();
    return () => {
      ro.disconnect();
      row.removeEventListener("scroll", syncEdges);
      row.removeEventListener("wheel", onWheel);
    };
  }, [signature]);

  useEffect(() => {
    const row = scrollerRef.current;
    if (!row) return;
    const syncEdges = () => {
      const left = row.scrollLeft > 3;
      const right = row.scrollLeft + row.clientWidth < row.scrollWidth - 3;
      setEdges(prev => (prev.left === left && prev.right === right ? prev : { left, right }));
    };
    // Returning to fixed 「总览」/「统计」 resets horizontal scroll to 0 so zero clipped pill fragment lingers at the left edge.
    if (isPinnedActive) {
      if (row.scrollLeft > 0) {
        row.scrollTo({ left: 0, behavior: full ? "smooth" : "auto" });
      }
      syncEdges();
      return;
    }
    const activeEl = row.querySelector<HTMLElement>('[aria-selected="true"]');
    if (!activeEl) return;
    const width = row.clientWidth;
    if (width <= 0) return;
    const rowRect = row.getBoundingClientRect();
    const activeRect = activeEl.getBoundingClientRect();
    const start = activeRect.left - rowRect.left + row.scrollLeft;
    const end = start + activeRect.width;
    let nextScroll = row.scrollLeft;
    if (start < nextScroll) {
      nextScroll = Math.max(0, start);
    } else if (end > nextScroll + width) {
      nextScroll = end - width + 10;
      // Snap cleanly past any partially-clipped pill on the left edge so no orphan tail/dot fragment lingers.
      const pills = [...row.querySelectorAll<HTMLElement>(".mini-pill")];
      for (const pill of pills) {
        const pr = pill.getBoundingClientRect();
        const pStart = pr.left - rowRect.left + row.scrollLeft;
        const pEnd = pStart + pr.width;
        if (pStart < nextScroll && pEnd > nextScroll) {
          const snapped = pEnd + 5;
          if (snapped <= start) nextScroll = snapped;
          break;
        }
      }
    }
    if (nextScroll !== row.scrollLeft) {
      row.scrollTo({ left: nextScroll, behavior: full ? "smooth" : "auto" });
    }
    syncEdges();
  }, [activeId, isPinnedActive, signature, full]);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const idx = items.findIndex(i => i.id === activeId);
    if (idx < 0) return;
    let next: number | undefined;
    if (event.key === "ArrowRight") next = (idx + 1) % items.length;
    else if (event.key === "ArrowLeft") next = (idx - 1 + items.length) % items.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    if (next !== undefined) {
      event.preventDefault();
      const targetId = items[next].id;
      onChange(targetId);
      const tablist = event.currentTarget;
      requestAnimationFrame(() => {
        tablist.querySelector<HTMLButtonElement>(`[role="tab"][data-mini-pill="${CSS.escape(targetId)}"]`)?.focus({ preventScroll: true });
      });
    }
  };

  const renderPill = (item: MiniAgentPillItem) => {
    const active = item.id === activeId;
    const pinned = Boolean(item.isOverview || item.isPinned);
    // Keep layoutId strictly inside its own group (never crossing the scrollable overflow/mask boundary),
    // and disable layoutId displacement under reduced/off motion.
    const sharedLayoutId = !full ? undefined : pinned ? "mini-a1-pinned-thumb" : "mini-a1-agent-thumb";
    const kindIcon = item.icon ?? (item.isOverview ? "overview" : undefined);
    return (
      <motion.button
        key={item.id}
        type="button"
        role="tab"
        aria-selected={active}
        tabIndex={active ? 0 : -1}
        data-mini-pill={item.id}
        data-active={active ? "true" : undefined}
        className={cn("mini-pill", pinned && "mini-pill-overview")}
        whileTap={full ? { scale: 0.965 } : undefined}
        transition={spring.fast}
        onClick={event => {
          onChange(item.id);
          // Avoid WebView2 leaving a sticky :focus-visible ring after mouse clicks while keeping keyboard focus intact.
          if (event.detail > 0) event.currentTarget.blur();
        }}
      >
        {active ? (
          <motion.span
            layoutId={sharedLayoutId}
            initial={sharedLayoutId || mode === "off" ? false : full ? { opacity: 0.55, scale: 0.96 } : { opacity: 0.72 }}
            animate={{ opacity: 1, scale: 1 }}
            className="mini-pill-bg"
            transition={thumbTransition}
            aria-hidden="true"
          />
        ) : null}
        <span className="mini-pill-content">
          {kindIcon === "overview" ? (
            <IconLayoutGrid size={13} stroke={1.85} aria-hidden="true" />
          ) : kindIcon === "stats" ? (
            <IconChartBar size={13} stroke={1.85} aria-hidden="true" />
          ) : (
            <AgentMark agent={item.id} variant="icon" size={14} />
          )}
          <span>{item.label}</span>
          {item.warn ? <i className="mini-pill-warn-dot" aria-hidden="true" /> : null}
        </span>
      </motion.button>
    );
  };

  return (
    <div
      className="mini-agent-bar"
      role="tablist"
      aria-label="小窗视角切换"
      data-mini-agent-bar=""
      onKeyDown={onKeyDown}
    >
      {pinnedItems.length > 0 ? (
        <div className="mini-pill-pinned-group">
          {pinnedItems.map(renderPill)}
        </div>
      ) : null}
      <div
        ref={scrollerRef}
        className="mini-agent-scroll"
        data-fade-left={edges.left ? "true" : undefined}
        data-fade-right={edges.right ? "true" : undefined}
      >
        <div className="mini-agent-track">
          {agentItems.map(renderPill)}
        </div>
      </div>
    </div>
  );
}

/** GPU-composited spring quota progress bar with restrained Apple tonal palette. */
export function MiniQuotaBar({
  percent,
  tone,
  size = "primary",
  hatched = false,
  ariaLabel,
}: {
  percent: number | null;
  tone: "ok" | "secondary" | "warn" | "neutral";
  size?: "primary" | "slim";
  hatched?: boolean;
  ariaLabel: string;
}) {
  const { full } = useKitMotion();
  const clamped = percent === null ? 0 : Math.max(0, Math.min(100, percent));
  const fraction = clamped === 0 ? 0 : Math.max(0.025, clamped / 100);
  // Snap bar geometry immediately under reduced/off motion (zero spatial slide).
  const transition = full ? data.update : instant;
  return (
    <div
      className="mini-qbar-track"
      data-size={size}
      data-hatched={hatched ? "true" : undefined}
      role="progressbar"
      aria-label={ariaLabel}
      aria-valuenow={percent === null ? undefined : Math.round(clamped)}
      aria-valuemin={0}
      aria-valuemax={100}
      data-mini-qbar=""
    >
      {!hatched && percent !== null ? (
        <motion.span
          className="mini-qbar-fill"
          data-tone={tone}
          initial={full ? { scaleX: 0 } : false}
          animate={{ scaleX: fraction }}
          transition={transition}
        />
      ) : null}
    </div>
  );
}

/** Monochrome rounded vertical bar sparkline for 30-day estimated cost (Scheme A1 middle band). */
export interface MiniCostBarPoint {
  key: string;
  label: string;
  value: number;
  detail: string;
}

export function MiniCostBars({
  bars,
  ariaLabel,
  onHoverChange,
}: {
  bars: MiniCostBarPoint[];
  ariaLabel: string;
  onHoverChange?: (detail: string | null) => void;
}) {
  const { full } = useKitMotion();
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);
  const max = useMemo(() => Math.max(...bars.map(b => b.value), 0), [bars]);
  const transition = full ? data.update : instant;

  return (
    <div
      className="mini-cost-bars"
      role="img"
      aria-label={ariaLabel}
      data-mini-cost-bars=""
      onMouseLeave={() => {
        setHoveredKey(null);
        onHoverChange?.(null);
      }}
    >
      {bars.map((bar, idx) => {
        const ratio = max > 0 ? bar.value / max : 0;
        const scale = ratio > 0 ? Math.max(0.11, Math.min(1, ratio)) : 0.06;
        const level = ratio <= 0 ? 0 : ratio > 0.72 ? 3 : ratio > 0.38 ? 2 : 1;
        const active = hoveredKey === bar.key;
        return (
          <div
            key={bar.key}
            className="mini-cost-bar-slot"
            data-active={active ? "true" : undefined}
            onMouseEnter={() => {
              setHoveredKey(bar.key);
              onHoverChange?.(bar.detail);
            }}
          >
            <motion.span
              className="mini-cost-bar-fill"
              data-level={level}
              initial={full ? { scaleY: 0 } : false}
              animate={{ scaleY: scale }}
              transition={full ? { ...transition, delay: staggerDelay(idx) / 4 } : transition}
            />
          </div>
        );
      })}
    </div>
  );
}

/** Token Activity Heatmap (Scheme A1 bottom band) — 7x30 true square tiles, left-edge ambient fade,
 *  silky 5-stop monochrome luminance ramp, real [每天 | 每周 | 累计] modes, and full spring motion. */
export type MiniHeatmapMode = "daily" | "weekly" | "cumulative";

interface HeatmapCellData {
  date: string;
  tokens: number;
  level: 0 | 1 | 2 | 3 | 4;
  future: boolean;
  label: string;
}

function parseUtcDate(iso: string): Date {
  const [y, m, d] = iso.split("-").map(Number);
  return new Date(Date.UTC(y || 2026, (m || 1) - 1, d || 1));
}

function formatUtcIso(date: Date): string {
  const y = date.getUTCFullYear();
  const m = String(date.getUTCMonth() + 1).padStart(2, "0");
  const d = String(date.getUTCDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

function quantizeLevel(value: number, maxValue: number, linear = false): 0 | 1 | 2 | 3 | 4 {
  if (value <= 0 || maxValue <= 0) return 0;
  if (linear) {
    // Cumulative curves grow monotonically; linear quartiles prevent the right half from saturating solid black.
    const ratio = Math.max(0, value) / maxValue;
    if (ratio >= 0.90) return 4;
    if (ratio >= 0.65) return 3;
    if (ratio >= 0.38) return 2;
    return 1;
  }
  // Tight peak stop (norm >= 0.90 => value >= 81% of peak) so only genuine peak days hit stop 4
  // while mid-activity days spread silkily across stops 1..3 (zero QR-code overexposure).
  const norm = Math.sqrt(Math.max(0, value) / maxValue);
  if (norm >= 0.90) return 4;
  if (norm >= 0.66) return 3;
  if (norm >= 0.38) return 2;
  return 1;
}

export function MiniActivityHeatmap({
  daily,
  today,
  mode,
  onModeChange,
  weeks = 32,
  cumulativeBase = 0,
  title = "Token 活动",
  formatTokens,
}: {
  daily: { date: string; totalTokens: number }[];
  today: string;
  mode: MiniHeatmapMode;
  onModeChange: (next: MiniHeatmapMode) => void;
  weeks?: number;
  cumulativeBase?: number;
  title?: string;
  formatTokens: (n: number) => string;
}) {
  const [hovered, setHovered] = useState<string | null>(null);

  const gridModel = useMemo(() => {
    const byDate = new Map<string, number>();
    for (const row of daily) {
      if (!row.date) continue;
      byDate.set(row.date, (byDate.get(row.date) ?? 0) + Math.max(0, row.totalTokens));
    }

    const endDate = parseUtcDate(today);
    // Align end column to Sunday (Mon=0 .. Sun=6) so rows are consistently Mon..Sun.
    const jsDow = endDate.getUTCDay();
    const monBasedDow = (jsDow + 6) % 7;
    const gridEnd = new Date(endDate.getTime() + (6 - monBasedDow) * 86_400_000);
    const totalDays = weeks * 7;
    const gridStart = new Date(gridEnd.getTime() - (totalDays - 1) * 86_400_000);

    const rawDates: { iso: string; month: number; day: number; future: boolean; tokens: number }[] = [];
    for (let i = 0; i < totalDays; i += 1) {
      const cur = new Date(gridStart.getTime() + i * 86_400_000);
      const iso = formatUtcIso(cur);
      const future = iso > today;
      rawDates.push({
        iso,
        month: cur.getUTCMonth() + 1,
        day: cur.getUTCDate(),
        future,
        tokens: future ? 0 : (byDate.get(iso) ?? 0),
      });
    }

    const colorValues = new Array<number>(totalDays).fill(0);
    const displayValues = new Array<number>(totalDays).fill(0);
    const weekTotals = new Array<number>(weeks).fill(0);
    const weekRanges: string[] = [];
    for (let w = 0; w < weeks; w += 1) {
      let sum = 0;
      const first = rawDates[w * 7];
      let last = first;
      for (let r = 0; r < 7; r += 1) {
        const d = rawDates[w * 7 + r];
        sum += d.tokens;
        if (!d.future) last = d;
      }
      weekTotals[w] = sum;
      weekRanges.push(`${first.month}/${first.day}–${last.month}/${last.day}`);
    }

    const base = Math.max(0, cumulativeBase);
    if (mode === "daily") {
      for (let i = 0; i < totalDays; i += 1) {
        colorValues[i] = rawDates[i].tokens;
        displayValues[i] = rawDates[i].tokens;
      }
    } else if (mode === "weekly") {
      for (let w = 0; w < weeks; w += 1) {
        const wt = weekTotals[w];
        for (let r = 0; r < 7; r += 1) {
          const idx = w * 7 + r;
          const v = rawDates[idx].future ? 0 : wt;
          colorValues[idx] = v;
          displayValues[idx] = v;
        }
      }
    } else {
      let windowRunning = 0;
      for (let i = 0; i < totalDays; i += 1) {
        if (!rawDates[i].future) {
          windowRunning += rawDates[i].tokens;
          // Color scales smoothly by in-window accumulation; readout reflects full all-time cumulative total.
          colorValues[i] = windowRunning;
          displayValues[i] = base + windowRunning;
        }
      }
    }

    const maxColorVal = Math.max(...colorValues, 0);
    const linearRamp = mode === "cumulative";
    const cells: HeatmapCellData[] = rawDates.map((d, idx) => {
      const wIdx = Math.floor(idx / 7);
      const level = d.future ? 0 : quantizeLevel(colorValues[idx], maxColorVal, linearRamp);
      let label: string;
      if (d.future) {
        label = `${d.month} 月 ${d.day} 日`;
      } else if (mode === "weekly") {
        label = `${weekRanges[wIdx]} · ${formatTokens(weekTotals[wIdx])} Token`;
      } else if (mode === "cumulative") {
        label = `截至 ${d.month} 月 ${d.day} 日 · 累计 ${formatTokens(displayValues[idx])}`;
      } else {
        label = d.tokens > 0
          ? `${d.month} 月 ${d.day} 日 · ${formatTokens(d.tokens)} Token`
          : `${d.month} 月 ${d.day} 日 · 无记录`;
      }
      return { date: d.iso, tokens: displayValues[idx], level, future: d.future, label };
    });

    // Consecutive month axis: record every calendar month transition without skipping interior months.
    // Drop a partial 1–2 week leading stub at col 0 if the next month starts by col 2,
    // and drop a 1-col trailing stub at the right edge so labels never crowd or clip.
    const transitions: { key: string; label: string; col: number }[] = [];
    let lastMonth = -1;
    for (let w = 0; w < weeks; w += 1) {
      const firstCell = rawDates[w * 7];
      if (firstCell.month !== lastMonth) {
        transitions.push({ key: `${firstCell.iso}-${w}`, label: `${firstCell.month}月`, col: w });
        lastMonth = firstCell.month;
      }
    }
    if (transitions.length > 1 && transitions[1].col <= 2) {
      transitions.shift();
    }
    if (transitions.length > 1 && transitions[transitions.length - 1].col >= weeks - 1) {
      transitions.pop();
    }

    return { cells, months: transitions };
  }, [daily, today, mode, weeks, cumulativeBase, formatTokens]);

  return (
    <section className="mini-hm" data-mini-heatmap="" data-mode={mode} aria-label={title}>
      <div className="mini-hm-head">
        <div className="mini-hm-title-wrap">
          <span className="mini-hm-title">{title}</span>
          {hovered ? (
            <span className="mini-hm-readout" data-mini-hm-readout="">
              {hovered}
            </span>
          ) : null}
        </div>
        <div className="mini-seg-pill">
          <Segmented
            size="compact"
            value={mode}
            onChange={onModeChange}
            aria-label="热力图粒度"
            items={[
              { value: "daily", label: "每天" },
              { value: "weekly", label: "每周" },
              { value: "cumulative", label: "累计" },
            ]}
          />
        </div>
      </div>

      {/* Keep all 224 cells mounted across mode switches so tiles smoothly cross-dissolve color in place. */}
      <div className="mini-hm-viewport" onMouseLeave={() => setHovered(null)}>
        <div
          className="mini-hm-grid"
          style={{ gridTemplateColumns: `repeat(${weeks}, minmax(0, 1fr))` }}
          role="grid"
          aria-label={`${title} ${weeks} 周热力分布`}
        >
          {gridModel.cells.map(cell => (
            <span
              key={cell.date}
              className="mini-hm-cell"
              data-level={cell.level}
              data-future={cell.future ? "true" : undefined}
              title={cell.label}
              onMouseEnter={() => setHovered(cell.label)}
            />
          ))}
        </div>
      </div>

      <div
        className="mini-hm-months"
        style={{ gridTemplateColumns: `repeat(${weeks}, minmax(0, 1fr))` }}
        aria-hidden="true"
      >
        {gridModel.months.map(m => (
          <span key={m.key} className="mini-hm-month" style={{ gridColumnStart: m.col + 1 }}>
            {m.label}
          </span>
        ))}
      </div>
    </section>
  );
}

/** Per-window eye toggle for pinning up to 2 quota windows onto the Windows taskbar Dock bar. */
/** Per-window eye toggle for pinning up to 2 quota windows onto the Windows taskbar Dock bar.
 *  Renders its tooltip via a body portal so `.mini-body` overflow/mask never clips it and it stays
 *  clear of viewport edges and the adjacent Account Switcher card. */
export function MiniEyeToggle({
  pinned,
  label,
  tipAlign = "center",
  onClick,
}: {
  pinned: boolean;
  label: string;
  tipAlign?: "center" | "end";
  onClick: () => void;
}) {
  const { full } = useKitMotion();
  const btnRef = useRef<HTMLButtonElement | null>(null);
  const tipRef = useRef<HTMLSpanElement | null>(null);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing && event.keyCode !== 229) {
        event.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("scroll", close, true);
    window.addEventListener("blur", close);
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open) {
      setPos(null);
      return;
    }
    const btn = btnRef.current;
    const tip = tipRef.current;
    if (!btn || !tip) return;
    const br = btn.getBoundingClientRect();
    const tr = tip.getBoundingClientRect();
    const tipW = tr.width || 140;
    const tipH = tr.height || 24;
    const margin = 8;
    const gap = 6;

    // Prefer above the button; flip below only if above would clip past viewport top.
    const aboveTop = br.top - tipH - gap;
    const top = aboveTop >= margin
      ? aboveTop
      : Math.min(window.innerHeight - tipH - margin, br.bottom + gap);

    // Compute horizontal bounds; if button sits in left column beside [data-mini-account-card],
    // clamp right edge clear of the account card so the tooltip never overlaps account controls.
    let maxRight = window.innerWidth - margin;
    const acctCard = document.querySelector<HTMLElement>("[data-mini-account-card]");
    if (acctCard && !acctCard.contains(btn)) {
      const cr = acctCard.getBoundingClientRect();
      if (cr.width > 0 && br.right <= cr.left + 4) {
        maxRight = Math.min(maxRight, cr.left - 8);
      }
    }
    const rawLeft = tipAlign === "end"
      ? br.right - tipW
      : br.left + br.width / 2 - tipW / 2;
    const left = Math.max(margin, Math.min(maxRight - tipW, rawLeft));
    setPos({ left: Math.round(left), top: Math.round(top) });
  }, [open, label, tipAlign]);

  return (
    <>
      <motion.button
        ref={btnRef}
        type="button"
        className="mini-eye-btn"
        data-dock-eye=""
        data-active={pinned ? "true" : "false"}
        aria-label={label}
        aria-pressed={pinned}
        whileTap={full ? { scale: 0.9 } : undefined}
        transition={spring.fast}
        onMouseEnter={() => setOpen(true)}
        onMouseLeave={() => setOpen(false)}
        onFocus={event => {
          if (event.currentTarget.matches(":focus-visible")) setOpen(true);
        }}
        onBlur={() => setOpen(false)}
        onKeyDown={event => {
          if (event.key === "Enter" || event.key === " ") event.stopPropagation();
        }}
        onClick={event => {
          event.stopPropagation();
          setOpen(false);
          onClick();
          if (event.detail > 0) event.currentTarget.blur();
        }}
      >
        {pinned ? <IconEye size={14} aria-hidden="true" /> : <IconEyeOff size={14} aria-hidden="true" />}
      </motion.button>
      {open && typeof document !== "undefined"
        ? createPortal(
            <span
              ref={tipRef}
              role="tooltip"
              className="mini-eye-portal-tip"
              data-ready={pos ? "true" : undefined}
              style={pos ? { left: `${pos.left}px`, top: `${pos.top}px` } : { left: "-9999px", top: "-9999px" }}
            >
              {label}
            </span>,
            document.body,
          )
        : null}
    </>
  );
}

const KNOWN_MINI_AGENTS = new Set([
  "codex", "claude", "cursor", "workbuddy", "antigravity", "deepseek", "gemini",
  "opencode", "zcode", "mimo", "copilot", "cline", "pi", "continue", "kilo", "qwen", "kimi", "qoder",
]);

function miniAgentToneVar(agent: string): string {
  return KNOWN_MINI_AGENTS.has(agent) ? `var(--agent-${agent})` : "var(--series-other)";
}

/** Restrained 4-segment Token composition bar + legend for Mini Stats view (Scheme A1 borderless). */
export interface MiniCompositionSegment {
  key: "input" | "output" | "cacheRead" | "cacheWrite";
  label: string;
  share: number;
  percentText: string;
  title: string;
}

export function MiniCompositionBar({
  segments,
  ariaLabel,
}: {
  segments: MiniCompositionSegment[];
  ariaLabel: string;
}) {
  const { full } = useKitMotion();
  const visibleBars = segments.filter(seg => seg.share > 0);
  return (
    <div className="mini-comp" data-mini-composition="">
      <div className="mini-comp-bar" role="img" aria-label={ariaLabel}>
        {visibleBars.map(seg => (
          <motion.span
            key={seg.key}
            className="mini-comp-seg"
            data-kind={seg.key}
            title={seg.title}
            style={{ flexGrow: Math.max(0.014, seg.share) }}
            initial={full ? { scaleX: 0.4, opacity: 0.6 } : false}
            animate={{ scaleX: 1, opacity: 1 }}
            transition={full ? data.update : instant}
          />
        ))}
      </div>
      <div className="mini-comp-legend">
        {segments.map(seg => (
          <span key={seg.key} className="mini-comp-item" title={seg.title}>
            <i className="mini-comp-dot" data-kind={seg.key} aria-hidden="true" />
            <span>{seg.label}</span>
            <strong className="mini-comp-pct">{seg.percentText}</strong>
          </span>
        ))}
      </div>
    </div>
  );
}

/** Small Agent color indicator dot for Mini Stats Agent ranking rows (token-only, zero raw hex). */
export function MiniAgentDot({ agent }: { agent: string }) {
  return (
    <span
      className="mini-st-agent-dot"
      style={{ ["--mini-seg-tone" as string]: miniAgentToneVar(agent) }}
      aria-hidden="true"
    />
  );
}

/** Multi-Agent stacked vertical trend chart for Mini Stats view with critically-damped spring motion. */
export interface MiniStackedColumn {
  key: string;
  label: string;
  total: number;
  detail: string;
  segments: { agent: string; value: number }[];
}

export function MiniStackedBars({
  columns,
  axisLabels,
  ariaLabel,
  onHoverChange,
}: {
  columns: MiniStackedColumn[];
  axisLabels: [string, string, string];
  ariaLabel: string;
  onHoverChange?: (detail: string | null) => void;
}) {
  const { full } = useKitMotion();
  const [hoveredKey, setHoveredKey] = useState<string | null>(null);
  const max = useMemo(() => Math.max(...columns.map(c => c.total), 0), [columns]);
  const transition = full ? data.update : instant;

  return (
    <div className="mini-st-chart-wrap" data-mini-stacked-bars="">
      <div
        className="mini-st-bars"
        role="img"
        aria-label={ariaLabel}
        onMouseLeave={() => {
          setHoveredKey(null);
          onHoverChange?.(null);
        }}
      >
        {columns.map((col, idx) => {
          const ratio = max > 0 ? col.total / max : 0;
          const heightPct = ratio > 0 ? Math.max(8, Math.min(100, ratio * 100)) : 3.5;
          const active = hoveredKey === col.key;
          const segs = col.segments.filter(s => s.value > 0);
          return (
            <div
              key={col.key}
              className="mini-st-bar-slot"
              data-active={active ? "true" : undefined}
              onMouseEnter={() => {
                setHoveredKey(col.key);
                onHoverChange?.(col.detail);
              }}
            >
              <motion.div
                className="mini-st-bar-stack"
                data-empty={segs.length === 0 ? "true" : undefined}
                style={{ height: `${heightPct}%` }}
                initial={full ? { scaleY: 0 } : false}
                animate={{ scaleY: 1 }}
                transition={full ? { ...transition, delay: staggerDelay(idx) / 4 } : transition}
              >
                {segs.length === 0 ? (
                  <span className="mini-st-bar-zero" />
                ) : (
                  segs.map(seg => (
                    <span
                      key={seg.agent}
                      className="mini-st-bar-seg"
                      style={{
                        flexGrow: Math.max(0.05, seg.value / Math.max(col.total, 1e-9)),
                        ["--mini-seg-tone" as string]: miniAgentToneVar(seg.agent),
                      }}
                    />
                  ))
                )}
              </motion.div>
            </div>
          );
        })}
      </div>
      <div className="mini-st-axis" aria-hidden="true">
        <span>{axisLabels[0]}</span>
        <span>{axisLabels[1]}</span>
        <span>{axisLabels[2]}</span>
      </div>
    </div>
  );
}
