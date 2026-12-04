import type { ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { data, instant, reducedFade, spring } from "@ui/design/motion";
import { useKitMotion } from "./motion-mode";

/** Cross-fades and critically-damped settles summary-rail content when switching views or lenses.
 *  Pass animate={false} when opening from a closed panel so there is never an old-card popLayout ghost. */
export function SummaryReveal({ viewKey, animate = true, children }: { viewKey: string; animate?: boolean; children: ReactNode }) {
  const { full, fade } = useKitMotion();
  const useAnim = animate && (full || fade);
  const initial = useAnim ? (full ? { opacity: 0, y: 5 } : { opacity: 0 }) : false;
  const exit = useAnim
    ? (full ? { opacity: 0, y: -2, transition: spring.fast.exit } : { opacity: 0, transition: reducedFade })
    : { opacity: 0, transition: instant };
  const transition = useAnim ? (full ? data.update : reducedFade) : instant;

  return (
    <AnimatePresence mode="popLayout" initial={false}>
      <motion.div
        key={viewKey}
        className="flex min-h-full w-full min-w-0 flex-1 flex-col"
        initial={initial}
        animate={{ opacity: 1, y: 0 }}
        exit={exit}
        transition={transition}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  );
}
