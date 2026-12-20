import type { ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { IconCheck } from "@tabler/icons-react";
import { data, instant, reducedFade, spring } from "@ui/design/motion";
import { AgentMark } from "./agent-mark";
import { useKitMotion } from "./motion-mode";

export interface StepPillItem<T extends string = string> {
  id: T;
  label: string;
}

/** Compact multi-step progress pills with accessible current-step semantics. */
export function StepPills<T extends string>({
  steps,
  current,
  canSelect,
  onSelect,
  "aria-label": ariaLabel,
}: {
  steps: StepPillItem<T>[];
  current: T;
  canSelect?: (id: T) => boolean;
  onSelect?: (id: T) => void;
  "aria-label": string;
}) {
  const currentIdx = steps.findIndex(item => item.id === current);
  return (
    <nav className="flex items-center gap-2" aria-label={ariaLabel}>
      {steps.map((item, idx) => {
        const active = item.id === current;
        const passed = idx < currentIdx;
        const clickable = Boolean(canSelect?.(item.id) && onSelect);
        return (
          <button
            key={item.id}
            type="button"
            disabled={!clickable}
            aria-current={active ? "step" : undefined}
            onClick={() => { if (clickable) onSelect?.(item.id); }}
            className={
              "inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-caption font-medium transition-colors duration-160 " +
              (active
                ? "bg-foreground text-card"
                : passed
                  ? "cursor-pointer bg-surface-2 text-foreground hover:bg-hover"
                  : "bg-surface-2 text-muted-foreground")
            }
          >
            {passed ? <IconCheck size={12} aria-hidden="true" /> : null}
            <span>{item.label}</span>
          </button>
        );
      })}
    </nav>
  );
}

/** Single-container directional spring transition for multi-step guided flows. */
export function StepStage({
  stepKey,
  direction,
  className = "flex flex-col gap-5",
  children,
  "data-guide-done": dataGuideDone,
}: {
  stepKey: string;
  direction: 1 | -1;
  className?: string;
  children: ReactNode;
  "data-guide-done"?: boolean;
}) {
  const { full, fade } = useKitMotion();
  const variants = full
    ? {
        initial: (dir: number) => ({ opacity: 0, x: dir > 0 ? 22 : -22 }),
        animate: { opacity: 1, x: 0 },
        exit: (dir: number) => ({ opacity: 0, x: dir > 0 ? -22 : 22 }),
      }
    : fade
      ? { initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 } }
      : { initial: { opacity: 1 }, animate: { opacity: 1 }, exit: { opacity: 1 } };
  const transition = full ? spring.fast : fade ? reducedFade : instant;

  return (
    <AnimatePresence mode="wait" custom={direction} initial={false}>
      <motion.div
        key={stepKey}
        custom={direction}
        variants={variants}
        initial="initial"
        animate="animate"
        exit="exit"
        transition={transition}
        className={className}
        data-guide-done={dataGuideDone || undefined}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  );
}

/** Staggered local scan pulse tiles (CSS-driven so reduced/off motion disable automatically). */
export function ScanPulseRow({ agents }: { agents: readonly string[] }) {
  return (
    <div className="flex items-center gap-3" aria-hidden="true">
      {agents.map((id, i) => (
        <span
          key={id}
          className="ff-scan-pulse flex h-10 w-10 items-center justify-center rounded-xl bg-card shadow-card"
          style={{ ["--scan-idx" as string]: i }}
        >
          <AgentMark agent={id} variant="icon" size={20} />
        </span>
      ))}
    </div>
  );
}

/** GPU-composited accent progress bar using scaleX (zero layout width animation). */
export function AccentProgressBar({ percent }: { percent: number }) {
  const { full, fade } = useKitMotion();
  const ratio = Math.max(0.04, Math.min(1, percent / 100));
  return (
    <div className="h-1.5 w-full overflow-hidden rounded-full bg-track">
      <motion.div
        className="h-full w-full origin-left rounded-full bg-accent-text"
        initial={full ? { scaleX: 0 } : false}
        animate={{ scaleX: ratio }}
        transition={full ? data.enter : fade ? reducedFade : instant}
      />
    </div>
  );
}
