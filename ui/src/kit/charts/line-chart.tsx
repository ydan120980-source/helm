import { useEffect, useId, useLayoutEffect, useMemo, useRef, type KeyboardEvent, type ReactNode } from "react";
import { AnimatePresence, animate, motion, useMotionValue, useTransform } from "motion/react";
import { data, instant } from "@ui/design/motion";
import { usePlot, CursorReadout, GeometryPath, useSharedChartTooltip, sharedTooltipId } from "./common";
import { clamp, costStackGeometry, curve, niceStep, runs } from "./geometry";
import { chartTone, type ChartTone } from "./tones";
import { isComposing } from "../ime";

interface X { key: string; label: string; partial?: boolean; missing?: boolean }
interface Series { key: string; label: string; tone: ChartTone; values: (number | null)[]; style?: "line" | "area" | "dashed"; axis?: "left" | "right" }
interface Tick { value: number; label: string }
type Range = [number, number];
interface LineProps { palette?: "default" | "cost"; variant: "trend" | "stack" | "detail" | "spark"; x: X[]; series: Series[]; stacked?: boolean; ticks?: { left: Tick[]; right?: Tick[]; x?: { index: number; label: string }[] }; active?: number | null; onActiveChange?: (index: number | null) => void; pinned?: number | null; onPinnedChange?: (index: number | null) => void; highlightIndex?: number | null; range?: Range | null; onRangeChange?: (range: Range | null) => void; onApplyRange?: (range: Range) => void; onSelect?: (index: number) => void; tooltip?: (index: number) => ReactNode; endLabel?: string; readout?: ReactNode; size?: "row" | "hero"; dataKey?: string; hidden?: readonly string[]; "aria-label": string }

// Shared single scroll/resize epoch across all mounted LineCharts (avoids N capture scroll listeners on window).
let lineChartViewportEpoch = 0;
let lineChartRefs = 0;
function bumpLineChartEpoch() { lineChartViewportEpoch++; }
function retainLineChartEpoch() {
  if (lineChartRefs++ === 0 && typeof window !== "undefined") {
    window.addEventListener("scroll", bumpLineChartEpoch, { capture: true, passive: true });
    window.addEventListener("resize", bumpLineChartEpoch, { passive: true });
  }
  return () => {
    if (--lineChartRefs === 0 && typeof window !== "undefined") {
      window.removeEventListener("scroll", bumpLineChartEpoch, true);
      window.removeEventListener("resize", bumpLineChartEpoch);
    }
  };
}

export function LineChart({ variant, x, series, palette = "default", stacked = false, ticks, active = null, onActiveChange, pinned = null, onPinnedChange, highlightIndex = null, range = null, onRangeChange, onApplyRange, onSelect, tooltip, endLabel, readout, size = "row", dataKey, hidden, "aria-label": label }: LineProps) {
  const trendTip = variant === "trend";
  const windowTip = useSharedChartTooltip((variant === "spark" || trendTip) && Boolean(tooltip));
  useLayoutEffect(() => {
    if (tooltip && variant === "spark") windowTip.refresh(key => tooltip(Number(key)), key =>
      key !== null && Number.isInteger(Number(key)) && Number(key) >= 0 && Number(key) < x.length);
    if (trendTip) {
      if (!tooltip) windowTip.hide();
      else windowTip.refresh(key => tooltip(x.findIndex(point => point.key === key)), key => x.some(point => point.key === key));
    }
  }, [variant, x, series, tooltip]);
  useLayoutEffect(() => { if (trendTip) windowTip.hide(); }, [dataKey]);
  const plot = usePlot(dataKey, variant !== "spark", true), reveal = useMotionValue(plot.full && !plot.entered ? 0 : 1), swept = useRef<string | undefined | null>(null), id = useId(), svg = useRef<SVGSVGElement>(null), svgRect = useRef<DOMRect | null>(null), svgRectEpoch = useRef(-1), anchor = useRef<number | null>(null), suppressClick = useRef(false), drag = useRef<{ pointer: number; start: number; from: number; to: number; moved: boolean; before: Range | null } | null>(null);
  const spark = variant === "spark", width = spark ? size === "hero" ? 96 : 108 : Math.max(240, plot.width), height = spark ? size === "hero" ? 36 : 32 : variant === "detail" ? 176 : variant === "stack" ? 272 : 300;
  useLayoutEffect(() => { svgRect.current = null; svgRectEpoch.current = -1; }, [width, height]);
  useEffect(() => retainLineChartEpoch(), []);
  const leftGutter = Math.ceil(Math.max(0, ...(ticks?.left ?? []).map(tick => tick.label.length)) * 6.6) + 12;
  const left = spark ? 3 : Math.max(variant === "stack" ? (width < 560 ? 46 : 52) : 46, leftGutter), right = spark ? 3 : variant === "trend" && series.some(item => item.axis === "right") ? 56 : variant === "stack" ? width < 560 ? 14 : 20 : 14, top = spark ? 4 : variant === "detail" ? 26 : variant === "stack" ? 34 : 8, bottom = spark ? height - 4 : variant === "detail" ? 146 : variant === "stack" ? 240 : height - 34;
  // A new dataKey hides the plot at once and sweeps it in from the left edge (Apple's chart reveal); the geometry
  // under the clip jumps to the new shape instead of morphing, so nothing slides sideways or starts mid-plot.
  // A revisited page (plot already settled) shows the line in place, and an interrupted sweep under Activity
  // always resumes instead of getting stuck clipped at width 0.
  const inner = useMotionValue(Math.max(0, width - left - right)); inner.set(Math.max(0, width - left - right));
  const clipWidth = useTransform([reveal, inner], ([r, w]) => Math.max(0, (r as number) * (w as number)));
  useLayoutEffect(() => {
    if (!plot.full) { reveal.jump(1); return; }
    if (!plot.entered) { reveal.jump(0); return; }
    if (!spark && plot.width <= 0) return;
    if (!plot.initial) { swept.current = dataKey; reveal.jump(1); return; }
    if (swept.current === dataKey && reveal.get() >= 0.999) return;
    swept.current = dataKey;
    const control = animate(reveal, 1, data.sweep); return () => control.stop();
  }, [plot.full, plot.entered, plot.initial, plot.width, spark, dataKey]);
  const geometryTier = plot.full && !plot.entered ? instant : data.reshape;
  const sx = (index: number) => left + (x.length < 2 ? (width - left - right) / 2 : index * (width - left - right) / (x.length - 1));
  // A hidden series keeps its known points at zero: every path keeps the same structure whichever series are shown,
  // so turning one off or on morphs the whole stack (owner 2026-11-02) instead of cutting to a new drawing.
  const hiddenSet = useMemo(() => (hidden?.length ? new Set(hidden) : null), [hidden]);
  const isHidden = (key: string) => Boolean(hiddenSet?.has(key));
  const costStack = palette === "cost" && variant === "stack";
  const { values, bases, tops, costGeometry, maxima } = useMemo(() => {
    const biz = series.map(item => x.map((_, index) => { const value = item.values[index] ?? null; return value !== null && Boolean(hiddenSet?.has(item.key)) ? 0 : value; }));
    const nextBases: number[][] = [], nextTops: (number | null)[][] = [];
    let below = x.map(() => 0);
    const cg = costStack ? costStackGeometry(biz, x.map(point => Boolean(point.missing)), stacked) : null;
    if (cg) { nextBases.push(...cg.bases); nextTops.push(...cg.tops); }
    else biz.forEach(list => { nextBases.push([...below]); nextTops.push(list.map((value, index) => value === null ? null : value + (stacked ? below[index] : 0))); if (stacked) below = below.map((value, index) => value + (list[index] ?? 0)); });
    const maximum = (axis: "left" | "right") => {
      let peak = 0;
      for (let i = 0; i < nextTops.length; i++) {
        if ((series[i].axis ?? "left") !== axis) continue;
        for (const v of nextTops[i]) { if (v !== null && v > peak) peak = v; }
      }
      const supplied = axis === "right" ? ticks?.right : ticks?.left;
      const highest = supplied?.length ? Math.max(...supplied.map(tick => tick.value)) : 0;
      if (highest && peak <= highest) return highest;
      return niceStep(peak / 4) * 4;
    };
    return { values: biz, bases: nextBases, tops: nextTops, costGeometry: cg, maxima: { left: maximum("left"), right: maximum("right") } };
  }, [series, x, hiddenSet, costStack, stacked, ticks?.left, ticks?.right]);
  const sy = (value: number, axis: "left" | "right" = "left") => bottom - value / maxima[axis] * (bottom - top);
  const readSvgRect = () => {
    if (svgRect.current && svgRectEpoch.current === lineChartViewportEpoch) return svgRect.current;
    svgRectEpoch.current = lineChartViewportEpoch;
    return (svgRect.current = svg.current?.getBoundingClientRect() ?? null);
  };
  const showTrendTip = (index: number, node: Element, point?: { x: number; y: number }) => {
    if (!trendTip || !tooltip || !svg.current || !x[index]) return;
    const box = readSvgRect(); if (!box) return;
    const value = tops[0]?.[index];
    // Keyboard placement follows the old trendCanvas point, with its original missing-point fallback.
    const at = point ? { x: point.x - box.left, y: point.y - box.top } : { x: sx(index) * box.width / width,
      y: (value == null ? top + 40 : sy(value, series[0]?.axis ?? "left")) * box.height / height };
    windowTip.show(x[index].key, tooltip(index), node, at, "plot");
  };
  const picked = active ?? pinned;
  const indexAt = (clientX: number) => { const bounds = readSvgRect(); return Math.round(clamp(bounds ? ((clientX - bounds.left) / bounds.width * width - left) / (width - left - right) : 0) * Math.max(0, x.length - 1)); }, change = (value: number | null) => onActiveChange?.(value), clear = () => { change(null); windowTip.hide(); };
  const keyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (isComposing(event) || !x.length) return;
    const current = active ?? pinned ?? x.length - 1, directions: Record<string, number> = { ArrowLeft: current - 1, ArrowRight: current + 1, Home: 0, End: x.length - 1 };
    if (event.key in directions) {
      event.preventDefault(); event.stopPropagation();
      const index = Math.max(0, Math.min(x.length - 1, directions[event.key]));
      if (event.shiftKey) { anchor.current ??= range?.[0] ?? current; onRangeChange?.([Math.min(anchor.current, index), Math.max(anchor.current, index)]); }
      else { anchor.current = null; onRangeChange?.(null); }
      onPinnedChange?.(null); change(index);
      if (spark && tooltip && svg.current) windowTip.show(String(index), tooltip(index), svg.current, null, "left");
      if (trendTip && svg.current) showTrendTip(index, svg.current);
    }
    else if (event.key === "Enter") { event.preventDefault(); event.stopPropagation(); if (range) onApplyRange?.(range); else onSelect?.(current); }
    else if (event.key === " " && variant === "stack") { event.preventDefault(); event.stopPropagation(); onPinnedChange?.(pinned === current ? null : current); change(current); }
    else if (event.key === "Escape" && (active !== null || pinned !== null || range !== null)) { event.preventDefault(); event.stopPropagation(); anchor.current = null; clear(); onPinnedChange?.(null); onRangeChange?.(null); }
  };
  const axisText = palette === "cost" ? variant === "detail" ? "text-cost-caption" : "text-cost-muted" : "text-muted-foreground";
  const axisFill = palette === "cost" ? variant === "detail" ? "fill-cost-caption" : "fill-cost-muted" : "fill-muted-foreground";
  const axisStroke = palette === "cost" ? variant === "detail" ? "stroke-cost-grid" : "stroke-cost-hairline" : "stroke-border";
  const axis = (items: Tick[] | undefined, side: "left" | "right") => {
    // Grid lines travel with the rescaled axis; a line the new scale no longer has fades where it was.
    return <AnimatePresence initial={false}>{items?.map(tick =>
    <motion.g key={tick.value} className={"text-micro tabular-nums " + axisText} initial={plot.full ? { opacity: 0, y: sy(tick.value, side) } : false}
      animate={{ opacity: 1, y: sy(tick.value, side) }} exit={plot.full ? { opacity: 0 } : undefined} transition={plot.full ? geometryTier : instant}>
      {side === "left" ? <line x1={left} x2={width - right} y1={0} y2={0}
        className={axisStroke} /> : null}
      <text x={side === "left" ? left - 8 : width - right + 8} y={0}
        dy=".32em" textAnchor={side === "left" ? "end" : "start"}
        fill="currentColor">{tick.label}</text>
    </motion.g>)}</AnimatePresence>;
  };
  const maxDateTicks = Math.max(2, Math.min(variant === "stack" ? 6 : variant === "trend" ? 8 : 4, Math.floor(Math.max(80, width - left - right) / 72)));
  const dates = ticks?.x ?? (spark ? [] : Array.from({ length: Math.min(x.length, maxDateTicks) }, (_, index) => index).map((_, index, array) => { const point = Math.round(index * (x.length - 1) / Math.max(1, array.length - 1)); return { index: point, label: x[point]?.label ?? "" }; }));
  const endDrag = (event: React.PointerEvent<HTMLDivElement>) => { const state = drag.current; if (!state || state.pointer !== event.pointerId) return; drag.current = null; if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId); if (event.type === "pointerup" && state.moved) { suppressClick.current = true; onApplyRange?.([Math.min(state.from, state.to), Math.max(state.from, state.to)]); } else if (event.type !== "pointerup") { onRangeChange?.(state.before); suppressClick.current = state.moved; } };
  const seriesPaths = useMemo(() => series.map((item, si) => {
    const list = tops[si];
    const segments = costGeometry?.parts[si] ?? runs(list, (value, index) => value !== null && !x[index].missing);
    const y = (value: number) => sy(value, item.axis ?? "left");
    const bridges = segments.slice(1).flatMap((run, index) => {
      const a = segments[index].at(-1)!, b = run[0];
      return costStack || x.slice(a + 1, b).every(point => point.missing) ? [[a, b] as const] : [];
    });
    const runData = segments.map(run => {
      const points = run.map(index => ({ x: sx(index), y: y(list[index]!) }));
      const d = curve(points);
      const base = run.slice().reverse().map(index => ({ x: sx(index), y: y(costStack || stacked ? bases[si][index] : 0) }));
      const area = d + " " + curve(base).replace(/^M/, "L") + " Z";
      return { run, points, d, area };
    });
    const lastIdx = list.findLastIndex(value => value !== null);
    let minY = Infinity;
    for (const v of list) { if (v !== null) { const py = y(v); if (py < minY) minY = py; } }
    return { item, si, list, runData, bridges, lastIdx, minY };
  }), [series, tops, bases, costGeometry, costStack, stacked, x, width, height, left, right, top, bottom, maxima.left, maxima.right]);

  return <div ref={plot.ref} role="group" aria-label={label} aria-describedby={tooltip && picked !== null ? (spark || trendTip ? (windowTip.open ? sharedTooltipId : undefined) : id + "-tooltip") : undefined} tabIndex={0} data-chart="line" data-variant={variant} data-ready={plot.ready} data-enter-count={plot.entries} data-active={picked ?? ""} data-pinned={pinned ?? ""} data-range={range?.join(":") ?? ""} data-carousel-ignore={onRangeChange ? "" : undefined} className="flex min-w-0 flex-col gap-3 outline-none focus-visible:ring-1 focus-visible:ring-ring" onKeyDown={keyDown} onPointerEnter={() => { svgRect.current = svg.current?.getBoundingClientRect() ?? null; }} onPointerLeave={() => { svgRect.current = null; if (!drag.current) clear(); }} onFocus={() => { if (picked === null && x.length) { const idx = x.length - 1; change(idx); if (spark && tooltip && svg.current) windowTip.show(String(idx), tooltip(idx), svg.current, null, "left"); if (trendTip && svg.current) showTrendTip(idx, svg.current); } }} onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget) && !drag.current) clear(); }}
    onPointerDown={event => { if (event.button !== 0 || !onRangeChange || !svg.current?.contains(event.target as Node) || !x.length) return; svgRect.current = svg.current.getBoundingClientRect(); const index = indexAt(event.clientX); onPinnedChange?.(null); suppressClick.current = false; drag.current = { pointer: event.pointerId, start: event.clientX, from: index, to: index, moved: false, before: range }; event.currentTarget.setPointerCapture(event.pointerId); }}
    onPointerMove={event => { if (!svg.current?.contains(event.target as Node) && !drag.current || !x.length || pinned !== null && !drag.current) return; const index = indexAt(event.clientX); change(index); if (spark && tooltip && svg.current) windowTip.show(String(index), tooltip(index), svg.current, { x: event.clientX, y: event.clientY }, "left"); if (trendTip && svg.current) showTrendTip(index, svg.current, { x: event.clientX, y: event.clientY }); if (drag.current && Math.abs(event.clientX - drag.current.start) > 5) { drag.current.moved = true; drag.current.to = index; onRangeChange?.([Math.min(drag.current.from, index), Math.max(drag.current.from, index)]); } }} onPointerUp={endDrag} onPointerCancel={endDrag} onLostPointerCapture={event => { if (drag.current?.pointer === event.pointerId) { onRangeChange?.(drag.current.before); drag.current = null; } }}>
    {readout}<div className="relative min-w-0 overflow-hidden" style={spark ? { width, height } : undefined}>
      <svg ref={svg} width={width} height={height} viewBox={`0 0 ${width} ${height}`}>
        {/* Keep the SVG's layout box, and mount its real geometry once the width is known. */}
        {spark || plot.width > 0 ? <>
        <defs><clipPath id={id + "-clip"}><motion.rect x={left} y={0} height={height} width={clipWidth} /></clipPath><linearGradient id={id + "-fade"} x1="0" y1="0" x2="0" y2="1"><stop stopColor="currentColor" stopOpacity={1} className="text-foreground"/><stop offset="1" stopColor="currentColor" stopOpacity={0} className="text-foreground"/></linearGradient><mask id={id + "-mask"} maskUnits="userSpaceOnUse" x={0} y={top} width={width} height={bottom - top} style={{ maskType: "alpha" }}><rect x={0} y={top} width={width} height={bottom - top} fill={`url(#${id}-fade)`}/></mask>
        </defs>
        {!spark ? <>{axis(ticks?.left, "left")}{axis(ticks?.right, "right")}{dates.map(tick => <text key={tick.index} x={sx(tick.index)} y={variant === "stack" ? 262 : height - 10} textAnchor={x.length <= 1 ? "middle" : tick.index === 0 ? "start" : tick.index === x.length - 1 ? "end" : "middle"} className={"text-micro tabular-nums " + axisFill}>{tick.label}</text>)}{x.map((point, index) => point.partial ? <rect key={point.key} data-partial={point.key} x={sx(index) - 1} y={bottom + 3} width={2} height={5} rx={1} className={costStack ? "fill-cost-warn" : "fill-muted-foreground"} opacity={costStack ? .85 : undefined}/> : null)}</> : null}
        {range ? <rect data-line-brush x={sx(range[0])} y={top} width={Math.max(1, sx(range[1]) - sx(range[0]))} height={bottom - top} className="fill-selected"/> : null}
        <motion.g clipPath={`url(#${id}-clip)`} initial={false} animate={{ opacity: plot.mode === "reduced" && !plot.entered ? 0 : 1 }} transition={geometryTier}>
          {seriesPaths.map(({ item, si, list, runData, bridges, lastIdx, minY }) => { const y = (value: number) => sy(value, item.axis ?? "left"); return <motion.g key={item.key} data-line-series={isHidden(item.key) ? undefined : item.key} data-line-hidden={isHidden(item.key) ? item.key : undefined} initial={false} animate={{ opacity: isHidden(item.key) ? 0 : 1 }} transition={plot.full ? geometryTier : instant}>
            {runData.map(({ run, points, d, area }) => <g key={run[0]} data-line-run={run.join(":")}>
              {item.style === "area" ? <g mask={stacked ? undefined : `url(#${id}-mask)`}><GeometryPath full={plot.full} fill="currentColor"
                className={chartTone(item.tone).fill} opacity={stacked ? .26 : .32} d={area} transition={geometryTier} /></g> : null}
              <GeometryPath full={plot.full} fill="none" strokeWidth={item.style === "dashed" ? 2 : variant === "trend" ? 2.4 : 2} strokeDasharray={item.style === "dashed" ? "5 5" : undefined} strokeLinecap="round" strokeLinejoin="round" className={chartTone(item.tone).stroke} d={d} transition={geometryTier}/>{run.length === 1 ? <circle cx={points[0].x} cy={points[0].y} r={spark ? 2.5 : 4} className={chartTone(item.tone).fill}/> : null}
            </g>)}
            {bridges.map(([a, b]) => <g key={a + ":" + b}>
              {costStack && stacked && item.style === "area" ? <g>
                <GeometryPath data-missing-area full={plot.full}
                  d={`M${sx(a)} ${y(list[a]!)} L${sx(b)} ${y(list[b]!)} L${sx(b)} ${y(bases[si][b])} L${sx(a)} ${y(bases[si][a])} Z`}
                  fill="currentColor" className={chartTone(item.tone).fill} opacity={.26} transition={geometryTier}/>
              </g> : null}
              <motion.path data-missing-bridge d={`M${sx(a)} ${y(list[a]!)} L${sx(b)} ${y(list[b]!)}`} fill="none" strokeWidth={1.5} strokeDasharray="1 5" strokeLinecap="round" className={chartTone(item.tone).stroke} initial={false} animate={{ opacity: .6 }} transition={geometryTier}/>
            </g>)}
            {variant === "detail" && !endLabel && picked === null && lastIdx >= 0 ? <text x={sx(lastIdx)} y={Math.max(15, minY - 10)} textAnchor="end" className="fill-muted-foreground text-micro">{item.label}</text> : null}
            {spark && lastIdx >= 0 ? <circle cx={sx(lastIdx)} cy={y(list[lastIdx]!)} r={2.5} className={chartTone(item.tone).fill}/> : null}
          </motion.g>; })}
        </motion.g>
        {variant === "detail" && endLabel && series.length ? (() => {
          const points = values[0].flatMap((value, index) => value === null || x[index].missing ? [] : [{ index, value }]);
          const last = points.at(-1); if (!last) return null;
          const y = (value: number) => sy(value, series[0].axis ?? "left");
          const labelY = Math.max(15, Math.min(...points.map(point => y(point.value))) - 10);
          return <g data-detail-end className={chartTone(series[0].tone).fill}>
            {points.map(point => <circle key={point.index} cx={sx(point.index)} cy={y(point.value)} r={point === last ? 3.5 : 1.3}/>)}
            {picked === null ? <text data-detail-end-label x={sx(last.index)} y={labelY} textAnchor={sx(last.index) < width / 3 ? "start" : "end"} className="text-micro">{endLabel}</text> : null}
          </g>;
        })() : null}
        {highlightIndex !== null && highlightIndex >= 0 && highlightIndex < x.length && !spark ? <g data-line-highlight={highlightIndex}>
          <rect x={Math.max(left, sx(highlightIndex) - 10)} y={top} width={20} height={bottom - top} rx={4} className="fill-selected" opacity={.55} />
          <line x1={sx(highlightIndex)} x2={sx(highlightIndex)} y1={top} y2={bottom} strokeWidth={1.5} strokeDasharray="3 3" className="stroke-accent-text" opacity={.75} />
          {series.map((item, index) => tops[index][highlightIndex] !== null && !x[highlightIndex].missing && !isHidden(item.key) ? <circle key={item.key} cx={sx(highlightIndex)} cy={sy(tops[index][highlightIndex]!, item.axis ?? "left")} r={5.5} strokeWidth={2} className={"stroke-card " + chartTone(item.tone).fill} /> : null)}
        </g> : null}
        {picked !== null && x[picked] ? <g data-line-cursor><line x1={sx(picked)} x2={sx(picked)} y1={top} y2={bottom} strokeDasharray={costStack ? "3 3" : "3 4"} strokeOpacity={costStack ? .3 : undefined} className={costStack ? "stroke-cost-text" : "stroke-muted-foreground"}/>{series.map((item, index) => tops[index][picked] !== null && !x[picked].missing && !isHidden(item.key) ? <circle data-cursor-series={index} key={item.key} cx={sx(picked)} cy={sy(tops[index][picked]!, item.axis ?? "left")} r={variant === "trend" ? 5 : 4.5} className={chartTone(item.tone).fill}/> : null)}</g> : null}
        {x.length > 0 ? <rect data-line-hit x={left} y={top} width={Math.max(0, width - left - right)} height={Math.max(0, bottom - top)} fill="transparent" className="cursor-pointer" onClick={event => { if (suppressClick.current) { suppressClick.current = false; return; } onSelect?.(indexAt(event.clientX)); }} /> : null}
        </> : null}
      </svg>
      {!spark && !trendTip && picked !== null && tooltip ? <CursorReadout id={id + "-tooltip"} x={sx(picked)} width={width} top={top} detail={variant === "detail"}>{tooltip(picked)}</CursorReadout> : null}
    </div>{windowTip.layer}
  </div>;
}
