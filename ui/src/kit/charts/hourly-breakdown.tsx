import type { ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { hourlyActivity, reducedFade, spring } from "@ui/design/motion";
import { useKitMotion } from "../motion-mode";

export interface HourlyDayPart {
  key: string;
  label: string;
  range: string;
  startHour: number;
  endHour: number;
  tokens: string;
  share: string;
  fraction: number;
  isPeak: boolean;
}

export interface HourlyActiveReadout {
  key: string;
  label: string;
  valueText: string;
  note?: string | null;
  hourIndex: number;
}

export interface HourlyFactItem {
  label: string;
  value: string | null;
  title?: string;
}

/** Smoothly cross-transitions between week-hour heatmap and single-day hourly breakdown. */
export function ActivityStageSwitch({
  modeKey,
  children,
}: {
  modeKey: string;
  children: ReactNode;
}) {
  const { full, fade } = useKitMotion();
  if (!full && !fade) return <div className="min-w-0">{children}</div>;
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        key={modeKey}
        className="min-w-0"
        initial={full ? { opacity: 0, y: 6 } : { opacity: 0 }}
        animate={{ opacity: 1, y: 0 }}
        exit={full ? { opacity: 0, y: -4, transition: hourlyActivity.stageExit } : { opacity: 0, transition: hourlyActivity.stageReducedExit }}
        transition={full ? hourlyActivity.stage : reducedFade}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  );
}

/** Right-side summary, live hovered-hour readout, key facts, and 4-band day rhythm for single-day hourly view. */
export function HourlyBreakdown({
  date,
  total,
  price,
  records,
  facts,
  segments,
  activeHour,
}: {
  date: string;
  total?: string | null;
  price?: string | null;
  records?: string | null;
  facts: HourlyFactItem[];
  segments?: HourlyDayPart[];
  activeHour?: HourlyActiveReadout | null;
}) {
  const { full, fade } = useKitMotion();
  const readoutKey = activeHour ? `hour:${activeHour.key}` : `day:${date}`;

  return (
    <div className="flex min-w-0 flex-col gap-3.5" data-usage-hourly-breakdown>
      <div className="min-h-12 border-b border-border/50 pb-3">
        <AnimatePresence mode="wait" initial={false}>
          <motion.div
            key={readoutKey}
            className="flex min-w-0 flex-col gap-0.5"
            initial={full ? { opacity: 0, y: 3 } : fade ? { opacity: 0 } : false}
            animate={{ opacity: 1, y: 0 }}
            exit={full ? { opacity: 0, y: -2, transition: hourlyActivity.readoutExit } : fade ? { opacity: 0, transition: hourlyActivity.readoutReducedExit } : undefined}
            transition={full ? spring.fast : reducedFade}
          >
            <div className="flex items-center justify-between gap-2 text-micro text-muted-foreground tabular-nums">
              <span className="truncate">{activeHour ? activeHour.label : `${date} · 当日总计`}</span>
              {activeHour?.note ? (
                <span className="shrink-0 truncate">{activeHour.note}</span>
              ) : !activeHour && price ? (
                <span className="shrink-0">{"估算 " + price}</span>
              ) : null}
            </div>
            <div className="flex items-baseline justify-between gap-2 tabular-nums">
              <span className="truncate text-subtitle font-semibold text-foreground">
                {activeHour ? activeHour.valueText : total ? `${total} Token` : "暂无用量"}
              </span>
              {!activeHour && records ? (
                <span className="shrink-0 text-micro text-muted-foreground">{records + " 次调用"}</span>
              ) : null}
            </div>
          </motion.div>
        </AnimatePresence>
      </div>

      {facts.length > 0 ? (
        <div className="flex min-w-0 flex-col divide-y divide-border/40" data-usage-aside-facts>
          {facts.map(item => (
            <div key={item.label} className="flex min-h-8 items-center justify-between gap-3 py-1" title={item.title}>
              <span className="text-caption text-muted-foreground">{item.label}</span>
              <span className="text-right text-caption font-semibold text-foreground tabular-nums">
                {item.value ?? "—"}
              </span>
            </div>
          ))}
        </div>
      ) : null}

      {segments && segments.length > 0 ? (
        <div className="flex min-w-0 flex-col gap-1.5 border-t border-border/50 pt-3" data-usage-day-parts>
          <span className="text-micro font-medium text-muted-foreground">{"全天时段分布"}</span>
          <div className="flex min-w-0 flex-col gap-1.5">
            {segments.map((seg, index) => {
              const anyHovered = Boolean(activeHour);
              const highlighted = Boolean(
                activeHour && activeHour.hourIndex >= seg.startHour && activeHour.hourIndex < seg.endHour,
              );
              const emphasized = anyHovered ? highlighted : seg.isPeak;
              const barTone = emphasized
                ? "bg-foreground"
                : anyHovered
                  ? "bg-muted-foreground/45"
                  : "bg-muted-foreground/65";
              const clamped = Math.max(0, Math.min(1, seg.fraction));
              return (
                <div
                  key={seg.key}
                  className="kit-hourly-part-row flex items-center gap-2 rounded-lg px-1.5 py-0.5 text-micro tabular-nums"
                  data-highlighted={highlighted ? "true" : undefined}
                  title={`${seg.label} (${seg.range}) · ${seg.tokens} Token (${seg.share})`}
                >
                  <span className={"w-8 shrink-0 " + (emphasized ? "font-medium text-foreground" : "text-muted-foreground")}>
                    {seg.label}
                  </span>
                  <div className="ff-bar-track relative h-1.5 min-w-0 flex-1 overflow-hidden rounded-full">
                    {full ? (
                      <motion.div
                        className={"h-full w-full origin-left rounded-full " + barTone}
                        initial={{ scaleX: 0 }}
                        animate={{ scaleX: clamped }}
                        transition={hourlyActivity.partBar(index)}
                      />
                    ) : (
                      <div
                        className={"h-full w-full origin-left rounded-full " + barTone}
                        style={{ transform: `scaleX(${clamped})` }}
                      />
                    )}
                  </div>
                  <span className={"w-9 shrink-0 text-right " + (emphasized ? "font-medium text-foreground" : "text-muted-foreground")}>
                    {seg.share}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}
    </div>
  );
}
