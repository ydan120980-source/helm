import { useEffect, useState, type ReactNode } from "react";
import { motion } from "motion/react";
import { instant, spring } from "@ui/design/motion";
import { chartTone, type ChartTone } from "./charts/tones";
import { TipCard, useHoverCard, type TipCardRow } from "./hover-card";
import { useKitMotion } from "./motion-mode";
import { isComposing } from "./ime";

export interface BreakdownPart {
  key: string; label: string; value: ReactNode; share: number | null; tone: ChartTone; hatched?: boolean; note?: string; sub?: ReactNode;
  /** Optional rich contextual insight shown in a floating TipCard on hover/focus without expanding layout height. */
  summary?: string;
  detail?: { label: string; value: ReactNode; share?: number | null }[];
}
const swatch = (part: { tone: ChartTone; hatched?: boolean }) => part.hatched ? "ff-widget-hatch" : chartTone(part.tone).background;
const softDim = 0.56;
const shareText = (share: number) => share <= 0 ? "0%" : share < 0.005 ? "<1%" : Math.round(share * 100) + "%";

function partTip(part: BreakdownPart): ReactNode | null {
  const hasDetail = Boolean((part.detail && part.detail.length > 0) || part.summary || part.note);
  if (!hasDetail) return null;
  const rows: TipCardRow[] = (part.detail ?? []).map(item => ({
    key: item.label,
    label: item.label,
    value: item.value,
  }));
  return <TipCard
    title={part.label}
    aside={part.share != null ? (part.share * 100).toFixed(1) + "%" : undefined}
    rows={rows}
    note={part.summary ?? part.note}
  />;
}

/**
 * Compact, Apple-quiet composition breakdown: one thin segmented bar over frameless single-line rows.
 * Hovering or focusing highlights the active segment/row smoothly and surfaces rich details in the
 * shared floating TipCard (zero layout jump, zero vertical bloat).
 */
export function Breakdown({ parts, columns = 1, compact = false, onActiveChange, "aria-label": label }: {
  parts: BreakdownPart[]; columns?: 1 | 2; compact?: boolean; onActiveChange?: (key: string | null) => void; "aria-label": string;
}) {
  const [active, setActive] = useState<string | null>(null);
  const { full } = useKitMotion();
  const hover = useHoverCard();
  const sum = parts.reduce((total, part) => total + Math.max(0, part.share ?? 0), 0);
  useEffect(() => { onActiveChange?.(active); }, [active]);
  const motionTier = full ? spring.fast : instant;
  const barAnim = (key: string) => ({
    opacity: active && active !== key ? 0.32 : 1,
    scaleY: active === key ? 1.35 : 1,
  });
  const rowAnim = (key: string) => ({
    opacity: active && active !== key ? softDim : 1,
  });

  return <div className={"flex flex-col " + (compact ? "gap-2" : "gap-2.5")} data-breakdown data-active={active ?? ""}
    onPointerLeave={() => setActive(null)}
    onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setActive(null); }}
    onKeyDown={event => { if (event.key === "Escape" && active && !isComposing(event)) { event.stopPropagation(); setActive(null); } }}>
    <div className="flex h-2 items-center gap-0.5" role="img" aria-label={label}>
      {parts.filter(part => (part.share ?? 0) > 0).map(part => {
        const tip = partTip(part);
        const tipBind = tip ? hover.bind("seg:" + part.key, tip, "above") : null;
        return <motion.span key={part.key} data-breakdown-segment={part.key}
          className={"h-1.5 cursor-pointer rounded-full " + swatch(part)} style={{ flexGrow: part.share!, flexBasis: 0 }}
          initial={false} animate={barAnim(part.key)} transition={motionTier}
          onPointerEnter={event => { setActive(part.key); tipBind?.onPointerEnter(event); }}
          onPointerMove={tipBind?.onPointerMove}
          onPointerLeave={() => { tipBind?.onPointerLeave(); }} />;
      })}
      {sum < 0.999 ? <span className="h-1.5 rounded-full bg-muted" style={{ flexGrow: 1 - sum, flexBasis: 0 }} /> : null}
    </div>
    <div className={"grid " + (columns === 2 && !compact ? "grid-cols-2 gap-x-3 gap-y-0.5" : "grid-cols-1 gap-0.5")}>
      {parts.map(part => {
        const focused = active === part.key;
        const tip = partTip(part);
        const tipBind = tip ? hover.bind("row:" + part.key, tip, compact ? "left" : "above") : null;
        return <motion.button key={part.key} type="button" data-breakdown-row={part.key}
          initial={false} animate={rowAnim(part.key)} transition={motionTier}
          className={"-mx-2 flex min-w-0 items-center justify-between gap-2 rounded-lg px-2 text-left outline-none transition-colors duration-160 focus-visible:ring-1 focus-visible:ring-ring " +
            (compact ? "min-h-7 py-0.5 " : "min-h-8 py-1 ") +
            (focused ? "bg-hover" : "bg-transparent hover:bg-hover/70")}
          onPointerEnter={event => { setActive(part.key); tipBind?.onPointerEnter(event); }}
          onPointerMove={tipBind?.onPointerMove}
          onPointerLeave={() => { tipBind?.onPointerLeave(); }}
          onFocus={event => {
            if (event.currentTarget.matches(":focus-visible")) {
              setActive(part.key);
              tipBind?.onFocus(event);
            }
          }}
          onBlur={() => { tipBind?.onBlur(); }}
          onKeyDown={tipBind?.onKeyDown}>
          <span className="flex min-w-0 items-center gap-2">
            <span className={"ff-widget-cell size-2 shrink-0 " + swatch(part)} />
            <span className="truncate text-caption text-foreground">{part.label}</span>
            {!compact && columns === 1 && part.note ? <span className="truncate text-micro text-muted-foreground">{part.note}</span> : null}
          </span>
          <span className="flex shrink-0 items-baseline gap-2 tabular-nums">
            {!compact && columns === 1 && part.sub != null ? <span className="text-micro text-muted-foreground">{part.sub}</span> : null}
            {part.share != null ? <span className="text-micro text-muted-foreground">{shareText(part.share)}</span> : null}
            <span className="text-caption font-semibold text-foreground">{part.value}</span>
          </span>
        </motion.button>;
      })}
    </div>
    {hover.layer}
  </div>;
}

/** A row of a breakdown's companion list: a mark, a name with an optional pill, a quiet aside and a value. */
export function LabelRow({ leading, title, tag, aside, value, share, tone = "cost:muted" }: {
  leading?: ReactNode; title: ReactNode; tag?: ReactNode; aside?: ReactNode; value?: ReactNode; share?: number | null; tone?: ChartTone;
}) {
  return <div className="-mx-2 flex min-h-9 items-center gap-3 rounded-lg px-2 py-1 text-body transition-colors duration-160 hover:bg-hover" data-label-row>
    {leading}
    <span className="flex min-w-0 flex-1 flex-col gap-1">
      <span className="flex min-w-0 items-center gap-2">
        <span className="truncate text-foreground">{title}</span>
        {tag != null ? <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-micro text-muted-foreground tabular-nums">{tag}</span> : null}
      </span>
      {share != null ? <span className="ff-bar-track h-1 w-full overflow-hidden rounded-full"><span className={"flex h-full rounded-full " + chartTone(tone).background} style={{ width: Math.max(1, Math.min(100, share * 100)) + "%" }} /></span> : null}
    </span>
    {aside != null ? <span className="shrink-0 text-caption text-muted-foreground tabular-nums">{aside}</span> : null}
    {value != null ? <span className="shrink-0 font-semibold text-foreground tabular-nums">{value}</span> : null}
  </div>;
}
