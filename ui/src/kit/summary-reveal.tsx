import type { ReactNode } from "react";
import { motion } from "motion/react";
import { instant, reducedFade, spring } from "@ui/design/motion";
import { useKitMotion } from "./motion-mode";

/** Crisp GPU-only settle for summary-rail content when switching views or lenses.
 *  Avoids AnimatePresence mode="popLayout" synchronous layout measurements on every click. */
export function SummaryReveal({ viewKey, animate = true, children }: { viewKey: string; animate?: boolean; children: ReactNode }) {
  const { full, fade } = useKitMotion();
  const useAnim = animate && (full || fade);
  const initial = useAnim ? (full ? { opacity: 0, y: 4 } : { opacity: 0 }) : false;
  const transition = useAnim ? (full ? spring.fast : reducedFade) : instant;

  return (
    <motion.div
      key={viewKey}
      className="flex min-h-full w-full min-w-0 flex-1 flex-col"
      initial={initial}
      animate={{ opacity: 1, y: 0 }}
      transition={transition}
    >
      {children}
    </motion.div>
  );
}
