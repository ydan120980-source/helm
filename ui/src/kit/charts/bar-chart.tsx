import { startTransition, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { animate, motion, useMotionValue, useTransform } from "motion/react";
import { data, hourlyActivity, spring } from "@ui/design/motion";
import { cancelShellDeferred, deferUntilShellSettled } from "../shell-transition";
import { compactTokens } from "../format";
import { usePlot, plotKeys, GeometryPath, useSharedChartTooltip, sharedTooltipId } from "./common";
import { barPath, dailyBarPath, clamp, niceStep } from "./geometry";
import { chartTone, type ChartTone } from "./tones";

type Bar = { key: string; value: number | null; state: "value" | "zero" | "unobserved" | "unpriced" | "future"; tone: ChartTone; mark?: "peak" | "today"; label: string };
type Month = { key: string; label: string; ariaLabel?: string; series: { key: string; lower: number | null; upper: number | null; tone: ChartTone }[]; projection?: { lower: number; upper: number } | null };
interface BarProps { variant: "columns" | "months"; height: "strip" | "hours" | "days" | "pair" | "months" | "fill"; bars?: Bar[]; groups?: Month[]; layout?: "grouped" | "stacked"; selected?: string | null; hidden?: string[]; ticks?: { value: number; label: string }[]; readout?: ReactNode; tooltip?: (key: string) => ReactNode; active?: string | null; onActiveChange?: (key: string | null) => void; onSelect?: (key: string) => void; dataKey?: string; "aria-label": string }
function useStripNarrow() { return useSyncExternalStore(listener => { const media = matchMedia("(max-width: 760px)"); media.addEventListener("change", listener); return () => media.removeEventListener("change", listener); }, () => matchMedia("(max-width: 760px)").matches); }

export function BarChart({ variant, height, bars = [], groups = [], layout = "stacked", selected = null, hidden = [], ticks = [], readout, tooltip, active = null, onActiveChange, onSelect, dataKey, "aria-label": label }: BarProps) {
  const tip = useSharedChartTooltip(Boolean(tooltip));
  const plot = usePlot(dataKey, height !== "pair", true), narrow = useStripNarrow(), id = useId(), width = height === "pair" ? 44 : Math.max(240, plot.width), hiddenKeys = new Set(hidden);
  const monthFrame = useRef<HTMLDivElement>(null), [monthHeight, setMonthHeight] = useState(160);
  const measuredHeight = useRef(160);
  const bandX = useMotionValue(0), bandWidth = useMotionValue(0), bandOpacity = useMotionValue(0);
  // A spring settling at zero may sample a tiny negative floating-point width.
  // Keep the follow spring intact and constrain only its SVG length domain.
  const paintedBandWidth = useTransform(bandWidth, value => Math.max(0, value));
  useLayoutEffect(() => {
    const element = monthFrame.current;
    // "months" and "fill" take the height their container leaves them ("fill": the summary card's last chart).
    if ((height !== "months" && height !== "fill") || !element) return;
    // This frame has no padding/border/scrollbar. Its native content height,
    // rounded to CSS pixels, is clientHeight without forcing layout during a
    // mount or Activity reconnect. Publish changed geometry before painting.
    let frame = 0;
    const observer = new ResizeObserver(entries => {
      const next = Math.max(height === "fill" ? 96 : 160, Math.round(entries[0]?.contentRect.height ?? 0));
      if (measuredHeight.current === next) return;
      measuredHeight.current = next;
      if (frame) cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        frame = 0;
        deferUntilShellSettled(element, () => startTransition(() => setMonthHeight(next)));
      });
    }); observer.observe(element);
    return () => { cancelAnimationFrame(frame); cancelShellDeferred(element); observer.disconnect(); };
  }, [height]);
  const h = height === "fill" ? monthHeight : height === "strip" ? narrow ? 88 : 116 : height === "hours" ? 178 : height === "days" ? 64 : height === "pair" ? 36 : monthHeight;
  const keys = variant === "months" ? groups.map(item => item.key) : bars.filter(item => item.state !== "future").map(item => item.key), focusKey = keys.includes(active ?? "") ? active : variant === "months" ? selected ?? keys.at(-1) : keys[0];
  useLayoutEffect(() => {
    if (tooltip) tip.refresh(key => tooltip(key!), key => key !== null && keys.includes(key));
  }, [variant, variant === "months" ? groups : bars, tooltip]);
  const interactive = (key: string, text: string, enabled = true) => enabled ? { role: "button", tabIndex: key === focusKey ? 0 : -1, "aria-pressed": variant === "months" ? key === selected : undefined, "data-chart-key": key, "aria-label": text, "aria-describedby": tip.open && tip.active === key ? sharedTooltipId : undefined, onFocus: (event: React.FocusEvent<SVGElement>) => { onActiveChange?.(key); if (tooltip) tip.show(key, tooltip(key), event.currentTarget, null, variant === "columns" ? "annotation" : "pointer"); }, onPointerEnter: () => onActiveChange?.(key), onClick: () => onSelect?.(key) } : { "aria-label": text };
  let content: ReactNode;
  // Native sizing keeps the same SVG box; avoid mounting an entire fake-width
  // geometry tree that would immediately be replaced before its first paint.
  let nextBand = { x: 0, y: 10, width: 0, height: 0 };
  if (variant === "columns") {
    const isHourly = height === "hours";
    const peak = Math.max(height === "days" ? .01 : height === "pair" ? 1e-9 : 1, ...bars.flatMap(item => item.value !== null && Number.isFinite(item.value) ? [item.value] : []));
    const hourlyStep = isHourly ? niceStep(peak / 2) : 0;
    const max = isHourly ? Math.max(hourlyStep * 2, peak) : peak;
    const isStrip = height === "strip", isDays = height === "days", isRefinedDaily = isStrip || isDays;
    const topPad = isHourly ? 14 : 0;
    const bottomPad = isHourly ? 8 : 0;
    const plotBottom = h - bottomPad;
    const plotH = Math.max(1, plotBottom - topPad);
    const rightAxis = isHourly ? 44 : 0;
    const innerWidth = Math.max(120, width - rightAxis);
    const inset = 0, slot = (isHourly ? innerWidth : width) / Math.max(1, bars.length);
    const barWidth = height === "pair" ? 14 : isStrip ? Math.max(4, Math.min(28, slot * .74)) : isDays ? Math.max(4, Math.min(22, slot * .66)) : isHourly ? clamp(slot * .62, 6, 18) : height === "fill" ? Math.max(4, Math.min(28, slot * .6)) : Math.max(1, slot - 3);
    const hourlyActiveIndex = isHourly ? bars.findIndex(item => item.key === active && item.state !== "future") : -1;
    if (isHourly && hourlyActiveIndex >= 0) {
      nextBand = { x: hourlyActiveIndex * slot + 1, y: topPad - 4, width: Math.max(2, slot - 2), height: plotH + 4 };
    }
    const anyHourlyHover = isHourly && hourlyActiveIndex >= 0;
    const hourlyGrid = isHourly ? [
      { value: max, y: topPad, label: compactTokens(max, { trimZeros: true }) },
      { value: hourlyStep, y: topPad + plotH * (1 - hourlyStep / max), label: compactTokens(hourlyStep, { trimZeros: true }) },
      { value: 0, y: plotBottom, label: "0" },
    ] : [];
    content = <div style={{ width }}><svg width={width} height={h} viewBox={`0 0 ${width} ${h}`}>
      {isHourly ? <>
        {hourlyGrid.map(grid => (
          <g key={grid.value} aria-hidden="true">
            <line
              x1={0}
              x2={innerWidth}
              y1={grid.y}
              y2={grid.y}
              strokeWidth={1}
              strokeDasharray={grid.value === 0 ? undefined : "2 3"}
              strokeOpacity={grid.value === 0 ? 0.85 : 0.55}
              className="stroke-border"
            />
            <text
              x={innerWidth + 8}
              y={grid.y}
              dy=".32em"
              textAnchor="start"
              className="fill-muted-foreground text-micro tabular-nums"
            >
              {grid.label}
            </text>
          </g>
        ))}
        {[6, 12, 18].map(markHour => (
          <line
            key={markHour}
            aria-hidden="true"
            x1={markHour * slot}
            x2={markHour * slot}
            y1={topPad}
            y2={plotBottom}
            strokeWidth={1}
            strokeDasharray="2 3"
            strokeOpacity={0.38}
            className="stroke-border"
          />
        ))}
        <motion.rect
          data-hourly-band
          aria-hidden="true"
          x={bandX}
          y={topPad - 4}
          width={paintedBandWidth}
          height={plotH + 4}
          rx={7}
          opacity={bandOpacity}
          className="kit-hourly-band"
        />
      </> : null}
      {(plot.width > 0 || height === "pair" ? bars : []).map((item, index) => {
        const known = item.value !== null && Number.isFinite(item.value), ratio = known ? clamp(item.value! / max) : null;
        const isZeroHourly = isHourly && (item.state === "zero" || (known && item.value === 0));
        const barHeight = item.state === "zero" || (known && item.value === 0)
          ? isRefinedDaily || isHourly ? 3 : height === "pair" ? 6 : 0
          : item.state === "unobserved"
            ? isRefinedDaily ? 3 : 4
            : item.state === "unpriced"
              ? isDays ? 14 : 20
              : item.state === "future"
                ? isHourly ? 0 : 6
                : ratio === null
                  ? 0
                  : height === "pair"
                    ? 6 + ratio * 26
                    : Math.max(isHourly ? 6 : 5, ratio * plotH);
        const x = height === "pair" ? index ? 26 : 4 : index * slot + (slot - barWidth) / 2, y = plotBottom - barHeight;
        const collapsed = dailyBarPath(x, plotBottom, barWidth, 0), target = dailyBarPath(x, y, barWidth, barHeight);
        const dot = !isRefinedDaily && !isHourly && height !== "pair" && item.state === "unobserved";
        const outline = item.state === "future" || item.state === "unpriced" || height === "pair" && item.state === "unobserved";
        const isSelected = selected !== null && selected === item.key;
        const hovered = active === item.key;
        const colour = item.state === "unpriced"
          ? "stroke-warn"
          : item.state === "future"
            ? isDays ? "stroke-cost-hairline" : "stroke-muted-foreground"
            : isZeroHourly
              ? "fill-muted-foreground"
              : dot
                ? "fill-muted-foreground"
                : outline
                  ? "stroke-muted-foreground"
                  : chartTone(item.mark === "today" || isSelected ? "accent" : item.tone).fill;
        let alpha = 1;
        if (dot) {
          alpha = .45;
        } else if (isHourly && !outline) {
          if (isZeroHourly) {
            alpha = hovered ? .46 : anyHourlyHover ? .10 : .18;
          } else if (anyHourlyHover) {
            alpha = hovered ? 1 : .40;
          } else {
            alpha = item.mark === "peak" ? .96 : .80;
          }
        } else if (isRefinedDaily && !outline) {
          if (item.state === "unobserved" || item.state === "zero") {
            alpha = hovered ? .36 : .15;
          } else if (item.mark === "today" || isSelected) {
            alpha = hovered ? 1 : .94;
          } else if (item.mark === "peak") {
            alpha = hovered ? 1 : .88;
          } else {
            const base = .20 + (ratio ?? 0) * .34;
            alpha = hovered ? Math.min(.72, base + .22) : base;
          }
        }
        // Daily and strip bars transition their smooth rounded-top path cleanly (4px top / 2px bottom corners).
        const shape = { d: `path("${plot.full && !plot.entered ? collapsed : target}")` } as React.CSSProperties;
        const hourlyRx = isZeroHourly ? 1.5 : Math.min(4.5, barWidth / 2);
        return <g key={item.key} data-bar-key={item.key} data-state={item.state} data-mark={item.mark} data-chart-value={known ? item.value : "unknown"}>
          {isHourly && item.state === "future" ? <rect data-bar-column aria-hidden="true" x={index * slot + 1} y={topPad} width={Math.max(1, slot - 2)} height={plotH} rx={6} strokeWidth={1}
            className="fill-transparent stroke-border" strokeOpacity={.45} strokeDasharray="2 3"/> : null}
          {isRefinedDaily && item.state !== "future" ? <rect data-daily-slot aria-hidden="true" x={index * slot + 1} y={0} width={Math.max(1, slot - 2)} height={h} rx={Math.min(6, slot / 2)}
            className="kit-daily-slot" data-active={hovered ? "true" : undefined}/> : null}
          {isHourly && item.state !== "future" ? <line data-bar-rule aria-hidden="true" x1={x + barWidth / 2} x2={x + barWidth / 2} y1={topPad - 2} y2={Math.max(topPad, y - 5)}
            strokeWidth={1} strokeDasharray="2 2" className="stroke-muted-foreground kit-bar-rule" opacity={hovered ? .5 : 0}/> : null}
          {isRefinedDaily ? (
            <path data-bar-shape style={{ ...shape, fillOpacity: alpha }} fill={outline ? "none" : undefined} strokeWidth={item.state === "unpriced" ? 1.5 : 1} className={colour + " kit-daily-bar"}/>
          ) : isHourly && plot.full ? (
            <motion.rect
              data-bar-shape
              x={x}
              width={barWidth}
              rx={hourlyRx}
              initial={{ y: plotBottom, height: 0, fillOpacity: 0 }}
              animate={{
                y: plot.entered ? y : plotBottom,
                height: plot.entered ? barHeight : 0,
                fillOpacity: plot.entered ? alpha : 0,
              }}
              transition={hourlyActivity.column(plot.initial, index)}
              fill={outline ? "none" : undefined}
              strokeDasharray={item.state === "unobserved" ? "2 2" : undefined}
              className={colour + (hovered && !isZeroHourly ? " kit-bar-active" : "")}
            />
          ) : (
            <rect
              data-bar-shape
              style={dot
                ? { x: x + barWidth / 2 - 2, y: plotBottom - 4, width: 4, height: 4, rx: 2, fillOpacity: alpha }
                : { x, y: plot.full && !plot.entered ? plotBottom : y, width: barWidth, height: plot.full && !plot.entered ? 0 : barHeight, rx: isHourly ? hourlyRx : height === "pair" ? 4 : barWidth / 2, fillOpacity: alpha }}
              fill={outline ? "none" : undefined}
              strokeDasharray={item.state === "unobserved" && !dot ? "2 2" : undefined}
              className={colour + " kit-column-bar" + (isHourly && hovered && !isZeroHourly ? " kit-bar-active" : "")}
            />
          )}
          {item.mark === "peak" && isHourly && barHeight > 0 ? (
            plot.full ? (
              <motion.circle
                aria-hidden="true"
                cx={x + barWidth / 2}
                r={2.5}
                initial={{ cy: plotBottom, opacity: 0 }}
                animate={{ cy: plot.entered ? Math.max(5, y - 6) : plotBottom, opacity: plot.entered ? (anyHourlyHover && !hovered ? .35 : .9) : 0 }}
                transition={hourlyActivity.peakDot(plot.initial, index)}
                className="fill-foreground"
              />
            ) : (
              <circle aria-hidden="true" cx={x + barWidth / 2} cy={Math.max(5, y - 6)} r={2.5} className="fill-foreground" opacity={anyHourlyHover && !hovered ? .35 : .9} />
            )
          ) : null}
          {item.mark === "peak" && !isHourly && !isRefinedDaily ? <circle cx={x + barWidth / 2} cy={Math.max(2, y - 4)} r={2} className="fill-muted-foreground"/> : null}
          <rect {...interactive(item.key, item.label, item.state !== "future")} x={index * slot} y={0} width={slot} height={h} fill="transparent" className={"outline-none focus-visible:stroke-ring " + (item.state === "future" ? "" : "cursor-pointer")}/>
        </g>;
      })}
    </svg>{ticks.length ? <div data-column-ticks aria-hidden="true" className="relative mt-2 h-4 text-micro tabular-nums text-muted-foreground">{ticks.map(tick => { const edge = !isHourly && (tick.value === 0 || tick.value === bars.length - 1); return <span key={tick.value} data-column-tick={tick.value} className="absolute top-0 whitespace-nowrap" style={{ left: edge ? tick.value === 0 ? 0 : width : inset + (tick.value + .5) * slot, transform: edge ? tick.value === 0 ? undefined : "translateX(-100%)" : "translateX(-50%)" }}>{tick.label}</span>; })}</div> : null}</div>;
  } else {
    const values = groups.map(group => { const visible = group.series.filter(item => !hiddenKeys.has(item.key) && item.lower !== null); return layout === "stacked" ? Math.max(visible.reduce((sum, item) => sum + item.lower!, 0), hidden.length ? 0 : group.projection?.upper ?? 0, hidden.length ? 0 : visible.reduce((sum, item) => sum + (item.upper ?? item.lower!), 0)) : Math.max(0, ...visible.map(item => item.lower!)); });
    const step = niceStep(Math.max(1e-9, ...values) / 4), yMax = ticks.length ? Math.max(...ticks.map(tick => tick.value)) || step * 4 : step * 4, grid = ticks.length ? ticks : [0, 1, 2, 3, 4].map(index => ({ value: index * step, label: "" }));
    const left = Math.ceil(Math.max(0, ...ticks.map(tick => tick.label.length)) * 6.6) + 12, top = 10, bottom = h - 26, right = 14, inner = Math.max(40, width - left - right), slot = inner / Math.max(1, groups.length), bw = clamp(slot * .62, 4, 52), y = (value: number) => bottom - value / yMax * (bottom - top), every = Math.max(1, Math.ceil((Math.max(1, ...groups.map(group => group.label.length)) * 12 + 12) / slot));
    nextBand = { x: left + Math.max(0, groups.findIndex(group => group.key === active)) * slot, y: top, width: slot, height: bottom - top };
    content = <svg className="absolute left-0 top-0" width={width} height={h} viewBox={`0 0 ${width} ${h}`}><defs><pattern id={id} patternUnits="userSpaceOnUse" width={6} height={6} patternTransform="rotate(45)"><rect width={2.5} height={6} className="fill-muted-foreground opacity-20"/></pattern></defs>
      {grid.map((tick, index) => <g key={index} className="text-micro tabular-nums text-muted-foreground"><line x1={left} x2={width - right} y1={y(tick.value)} y2={y(tick.value)} className="stroke-border"/><text x={left - 8} y={y(tick.value)} dy=".32em" textAnchor="end" fill="currentColor">{tick.label}</text></g>)}
      <motion.rect data-month-band x={bandX} y={top} width={paintedBandWidth} height={bottom - top}
          rx={8} opacity={bandOpacity} className="fill-cost-track" />
      {(plot.width > 0 ? groups : []).map((group, index) => { const centre = left + slot * (index + .5), collapsed = barPath(centre - bw / 2, bottom, bw, 0, 0), visible = group.series.filter(item => !hiddenKeys.has(item.key)), present = visible.filter(item => item.lower !== null && item.lower > 0), pCount = Math.max(1, present.length), barGap = pCount <= 1 ? 0 : slot / pCount >= 7 ? 2 : slot / pCount >= 3.5 ? 1 : 0, maxGroupW = Math.max(2, slot * .84), rawGbw = (maxGroupW - barGap * (pCount - 1)) / pCount, gbw = clamp(rawGbw, Math.min(2, maxGroupW / pCount), Math.min(26, slot * .58)), ggw = gbw * pCount + barGap * (pCount - 1), topKey = [...visible].reverse().find(item => item.lower !== null && item.lower > 0)?.key, known = visible.filter(item => item.lower !== null), lower = known.length ? known.reduce((sum, item) => sum + item.lower!, 0) : null, upper = known.length ? known.reduce((sum, item) => sum + (item.upper ?? item.lower!), 0) : null; let sum = 0;
        const showLabel = (groups.length - 1 - index) % every === 0;
        return <g key={group.key} data-month-key={group.key} data-chart-value={lower === null ? "unknown" : lower}>
          {layout === "stacked" && group.projection && !hidden.length ? <GeometryPath full={plot.full} data-month-projection d={barPath(centre - bw / 2, y(group.projection.upper), bw, bottom - y(group.projection.upper), Math.min(6, bw / 2))} fill="none" strokeDasharray="4 4" className="stroke-muted-foreground" opacity={plot.entered || !plot.full ? 1 : 0} transition={plot.transition(index)}/> : null}
          {group.series.map((item, seriesIndex) => { const shown = !hiddenKeys.has(item.key), value = item.lower, pi = present.findIndex(row => row.key === item.key); let target = collapsed;
            if (shown && value !== null && value > 0) { if (layout === "stacked") { const y1 = y(sum + value), y0 = y(sum); target = barPath(centre - bw / 2, y1, bw, Math.max(0, y0 - y1 - (sum > 0 && value > 0 ? 1.5 : 0)), item.key === topKey ? Math.min(6, bw / 2) : 0); sum += value; } else if (pi >= 0) target = barPath(centre - ggw / 2 + pi * (gbw + barGap), y(value), gbw, Math.max(2, bottom - y(value)), Math.min(5, gbw / 2)); }
            return <GeometryPath full={plot.full} key={item.key} data-month-series={item.key} data-chart-value={value === null ? "unknown" : value} d={plot.full && !plot.entered ? collapsed : target} className={chartTone(item.tone).fill} opacity={shown && value !== null && value > 0 ? 1 : 0} transition={plot.transition(index + seriesIndex)}/>;
          })}
          {layout === "stacked" && !hidden.length && lower !== null && upper !== null && upper > lower ? <GeometryPath full={plot.full} data-month-range d={barPath(centre - bw / 2, y(upper), bw, Math.max(0, y(lower) - y(upper) - 1.5), Math.min(6, bw / 2))} fill={`url(#${id})`} opacity={plot.entered || !plot.full ? 1 : 0} transition={plot.transition(index)}/> : null}
          {showLabel ? <text x={centre} y={h - 8} textAnchor={index === groups.length - 1 && centre + 22 > width ? "end" : "middle"} className={(group.key === selected ? "fill-foreground font-semibold" : "fill-muted-foreground") + " text-micro tabular-nums"}>{group.label}</text> : null}
          <rect {...interactive(group.key, group.ariaLabel ?? group.label)} x={left + index * slot} y={top} width={slot} height={bottom - top} fill="transparent" className="cursor-pointer outline-none focus-visible:stroke-ring"/>
        </g>;
      })}
    </svg>;
  }
  const visibleBand = (variant === "months" && groups.some(group => group.key === active))
    || (variant === "columns" && height === "hours" && bars.some(bar => bar.key === active && bar.state !== "future"));
  useLayoutEffect(() => {
    if (!plot.full) { bandX.set(nextBand.x); bandWidth.set(nextBand.width); bandOpacity.set(visibleBand ? 1 : 0); return; }
    const x = animate(bandX, nextBand.x, data.follow), w = animate(bandWidth, nextBand.width, data.follow);
    const opacity = animate(bandOpacity, visibleBand ? 1 : 0, spring.fast);
    return () => { x.stop(); w.stop(); opacity.stop(); };
  }, [nextBand.x, nextBand.width, visibleBand, plot.full, bandX, bandWidth, bandOpacity]);
  return <div ref={plot.ref} role="group" aria-label={label} tabIndex={0} data-chart="bar" data-variant={variant} data-height={height} data-layout={layout} data-ready={plot.ready} data-enter-count={plot.entries} data-active={active ?? ""} className={"flex min-w-0 flex-col gap-3 outline-none focus-visible:ring-1 focus-visible:ring-ring" + (variant === "months" ? " h-full min-h-0" : height === "fill" ? " min-h-0 flex-1" : "")} onPointerMove={event => { const element = (event.target as Element).closest("[data-chart-key]"); const key = element?.getAttribute("data-chart-key"); if (tooltip && element && key) tip.show(key, tooltip(key), element, { x: event.clientX, y: event.clientY }, variant === "columns" ? "annotation" : "pointer"); }} onPointerLeave={() => { tip.hide(); onActiveChange?.(null); }} onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) { tip.hide(); onActiveChange?.(null); } }} onKeyDown={event => { if (event.key === "Escape") tip.hide(); plotKeys(event, keys, variant === "months" ? focusKey : active, onActiveChange, onSelect); }}>{readout}<div ref={monthFrame} className={variant === "months" ? "relative min-h-40 min-w-0 flex-1" : height === "fill" ? "relative min-h-24 min-w-0 flex-1 overflow-hidden" : "min-w-0 overflow-hidden"}>{height === "fill" ? <div className="absolute left-0 top-0">{content}</div> : content}</div>{tip.layer}</div>;
}
