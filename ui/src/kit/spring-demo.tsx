import { motion } from "motion/react";
import { instant, reducedFade, spring } from "../design/motion";
import { useKitMotion } from "./motion-mode";

export type SpringDemoPreset = "micro" | "state" | "gesture" | "layout";

const DEMO_TRANSITIONS = {
  micro: spring.fast,
  state: spring.moderate,
  gesture: spring.momentum,
  layout: spring.slow,
} as const;

/** Interactive spring-physics track inside @ui/kit so pages never import motion/react or hardcode spring literals. */
export function SpringPhysicsTrack({
  preset,
  toggled,
}: {
  preset: SpringDemoPreset;
  toggled: boolean;
}) {
  const { full, fade } = useKitMotion();
  const transition = full ? DEMO_TRANSITIONS[preset] : fade ? reducedFade : instant;
  return (
    <div className="pj-mesh-spring-track" aria-hidden="true">
      <motion.span
        className="pj-mesh-spring-dot"
        animate={{ x: toggled ? 52 : 0 }}
        transition={transition}
      />
    </div>
  );
}
