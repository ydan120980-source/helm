import type { ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { instant, reducedFade, spring } from "@ui/design/motion";
import { useKitMotion } from "./motion-mode";

/** Cross-fades and softly settles summary-rail content when switching active views. */
export function SummaryReveal({ viewKey, children }: { viewKey: string; children: ReactNode }) {
  const { full, fade } = useKitMotion();
  const initial = full ? { opacity: 0, y: 6 } : fade ? { opacity: 0 } : false;
  const exit = full ? { opacity: 0, y: -4 } : fade ? { opacity: 0 } : undefined;
  const transition = full ? spring.moderate : fade ? reducedFade : instant;

  return (
    <AnimatePresence mode="popLayout" initial={false}>
      <motion.div
        key={viewKey}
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
