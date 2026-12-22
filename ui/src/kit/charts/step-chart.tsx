import { usePlot, plotKeys, GeometryPath } from "./common";
import { chartTone, type ChartTone } from "./tones";

interface Step { key: string; at: number; amount: number; packs: number; label: string }
export function StepChart({ steps, unlimited, start, end, tone, active = null, onActiveChange, ticks = [], axis = [], "aria-label": label }: { steps: Step[]; unlimited?: { amount: number; label: string } | null; start: number; end: number; tone: ChartTone; active?: string | null; onActiveChange?: (key: string | null) => void; ticks?: { value: number; label: string }[]; axis?: { at: number; label: string }[]; "aria-label": string }) {
  const plot = usePlot(), width = Math.max(240, plot.width), height = 150, left = Math.max(46, Math.ceil(Math.max(0, ...ticks.map(t => t.label.length)) * 6.6) + 12), right = 12, top = 10, bottom = 124, span = Math.max(1, end - start), first = steps.find(step => step.at === start), initial = first && Number.isFinite(first.amount) ? first.amount : null, maximum = Math.max(initial ?? 0, 1), sx = (at: number) => left + (at - start) / span * (width - left - right), sy = (amount: number) => bottom - amount / maximum * (bottom - top);
  const shownAxis = axis.filter((tick, index) => {
    if (index === 0 || index === axis.length - 1) return true;
    const minGap = 54;
    return sx(tick.at) - sx(axis[0].at) >= minGap && sx(axis[axis.length - 1].at) - sx(tick.at) >= minGap;
  });
  const groups: (Step & { until: number })[] = [];
  for (const step of [...steps].filter(step => step.at > start && step.at <= end && Number.isFinite(step.amount)).sort((a, b) => a.at - b.at)) { const last = groups.at(-1); if (last && step.at - last.at < span / 20) { last.until = step.at; last.amount = step.amount; last.packs += step.packs; last.label += "；" + step.label; } else groups.push({ ...step, until: step.at }); }
  let current = initial, path = initial === null ? "" : "M" + left + " " + sy(initial).toFixed(1);
  const drops = groups.map(step => { const before = current; if (before !== null) path += " H" + sx(step.at).toFixed(1) + " V" + sy(step.amount).toFixed(1); current = step.amount; return { ...step, before }; });
  if (path) path += " H" + (width - right);
  const collapsed = path ? "M" + left + " " + bottom + groups.map(step => " H" + sx(step.at).toFixed(1) + " V" + bottom).join("") + " H" + (width - right) : "", keys = drops.map(step => step.key), selected = active ?? keys[0];
  return <div ref={plot.ref} role="group" aria-label={label} tabIndex={0} data-chart="step" data-ready={plot.ready} data-enter-count={plot.entries} data-chart-value={initial === null ? "unknown" : initial} data-active={active ?? ""} className="min-w-0 overflow-x-auto outline-none focus-visible:ring-1 focus-visible:ring-ring" onKeyDown={event => plotKeys(event, keys, active, onActiveChange)} onPointerLeave={() => onActiveChange?.(null)} onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) onActiveChange?.(null); }}>
    <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`}>
      {[0, .5, 1].map(fraction => <line key={fraction} x1={left} x2={width - right} y1={sy(maximum * fraction)} y2={sy(maximum * fraction)} className="stroke-border"/>)}
      {ticks.map(tick => <text key={tick.value} x={left - 8} y={sy(tick.value) + 4} textAnchor="end" className="fill-muted-foreground text-micro tabular-nums">{tick.label}</text>)}
      {shownAxis.map((tick, index) => <text key={tick.at} x={sx(tick.at)} y={height - 4} textAnchor={index === 0 ? "start" : index === shownAxis.length - 1 ? "end" : "middle"} className="fill-muted-foreground text-micro">{tick.label}</text>)}
      {drops.map((step, index) => <rect key={step.key} x={index ? sx(drops[index - 1].at) : left} y={top} width={Math.max(0, sx(step.at) - (index ? sx(drops[index - 1].at) : left))} height={bottom - top} data-step-band={step.key} className="fill-hover" opacity={active === step.key ? 1 : 0} onPointerEnter={() => onActiveChange?.(step.key)}/>)}
      {path ? <><GeometryPath full={plot.full} pointerEvents="none" data-step-area fillOpacity={.22} className={chartTone(tone).fill} d={(plot.full && !plot.entered ? collapsed : path) + " V" + bottom + " H" + left + " Z"} transition={plot.tier}/><GeometryPath full={plot.full} pointerEvents="none" data-step-line fill="none" strokeWidth={2} strokeLinejoin="round" className={chartTone(tone).stroke} d={plot.full && !plot.entered ? collapsed : path} transition={plot.tier}/></> : null}
      {unlimited ? <line data-unlimited aria-label={unlimited.label} x1={left} x2={width - right} y1={sy(unlimited.amount)} y2={sy(unlimited.amount)} strokeDasharray="2 4" opacity={.6} className={chartTone(tone).stroke}/> : null}
      {drops.map(step => step.before === null ? null : <rect key={step.key} data-chart-key={step.key} data-step-at={step.at} data-step-until={step.until} data-packs={step.packs} role="button" tabIndex={step.key === selected ? 0 : -1} aria-label={step.label} x={sx(step.at) - 6} y={sy(step.before) - 6} width={12} height={12} rx={2.5} strokeWidth={3} transform={`rotate(45 ${sx(step.at)} ${sy(step.before)})`} className={chartTone(tone).fill + " stroke-background cursor-pointer outline-none focus-visible:stroke-ring"} onPointerEnter={() => onActiveChange?.(step.key)} onFocus={() => onActiveChange?.(step.key)} onClick={() => onActiveChange?.(step.key)}/>)}
    </svg>
  </div>;
}
