import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { AnimatePresence, animate, motion, useAnimationControls, useMotionValue } from "motion/react";
import { instant, marquee, reducedFade, sidebarPopover, spring } from "@ui/design/motion";
import { useKitMotion } from "./motion-mode";

function MarqueeSlider({
  text,
  children,
  distance,
  sliding,
  onDone,
}: {
  text: string;
  children?: ReactNode;
  distance: number;
  sliding: boolean;
  onDone: () => void;
}) {
  const x = useMotionValue(0);
  useEffect(() => {
    if (!sliding) {
      if (x.get() === 0) {
        onDone();
        return;
      }
      const back = animate(x, 0, { ...spring.moderate, onComplete: onDone });
      return () => back.stop();
    }
    const run = animate(x, [0, -distance], {
      duration: distance / marquee.pixelsPerSecond,
      ease: "linear",
      repeat: Infinity,
      delay: marquee.pause,
    });
    return () => run.stop();
  }, [sliding, distance, x, onDone]);
  return (
    <motion.span className="ff-marquee-track" style={{ x }}>
      <span data-marquee-text>{children ?? text}</span>
      {sliding ? <span aria-hidden="true" className="pl-8">{text}</span> : null}
    </motion.span>
  );
}

/** Text on one line. Renders zero ResizeObservers or motion nodes at rest; on hover/focus
 * measures once and slides smoothly only if truncated and full motion is enabled. */
export function Marquee({ text, children, title, className }: { text: string; children?: ReactNode; title?: string; className?: string }) {
  const root = useRef<HTMLSpanElement>(null);
  const { full } = useKitMotion();
  const [hoverState, setHoverState] = useState<{ pointed: boolean; active: boolean; overflow: boolean; distance: number }>({
    pointed: false,
    active: false,
    overflow: false,
    distance: 0,
  });
  const handleEnter = () => {
    const box = root.current;
    if (!box) return;
    const inner = box.querySelector<HTMLElement>("[data-marquee-text]") ?? box;
    const textWidth = Math.round(inner.scrollWidth);
    const boxWidth = Math.round(box.clientWidth);
    const overflow = textWidth > boxWidth + 1;
    setHoverState({
      pointed: true,
      active: overflow && full,
      overflow,
      distance: overflow ? textWidth + marquee.gap : 0,
    });
  };
  const handleLeave = () => {
    setHoverState(prev => (prev.pointed ? { ...prev, pointed: false } : prev));
  };
  const sliding = hoverState.overflow && hoverState.pointed && full;
  return (
    <span
      ref={root}
      className={"ff-marquee" + (className ? " " + className : "")}
      title={title ?? (hoverState.overflow ? text : undefined)}
      data-overflow={hoverState.overflow || undefined}
      data-sliding={sliding || undefined}
      onPointerEnter={handleEnter}
      onPointerLeave={handleLeave}
      onFocus={handleEnter}
      onBlur={handleLeave}
    >
      {hoverState.active ? (
        <MarqueeSlider
          text={text}
          distance={hoverState.distance}
          sliding={sliding}
          onDone={() => setHoverState(prev => (prev.pointed ? prev : { pointed: false, active: false, overflow: false, distance: 0 }))}
        >
          {children}
        </MarqueeSlider>
      ) : (
        <span className="block truncate" data-marquee-text>{children ?? text}</span>
      )}
    </span>
  );
}

const offsets = { up: { y: -12 }, down: { y: 12 }, left: { x: -12 }, right: { x: 12 } };
/** Content that takes another's place: a quick fade, rising a little from the side it came from when it has one. */
export function Appear({ from, skip = false, className, children }: { from?: keyof typeof offsets; skip?: boolean; className?: string; children: ReactNode }) {
  const { full, fade } = useKitMotion(), initial = skip || !full && !fade ? false : { opacity: 0, x: 0, y: 0, ...(full && from ? offsets[from] : {}) };
  return <motion.div className={className} initial={initial} animate={{ opacity: 1, x: 0, y: 0 }} transition={full ? spring.moderate : reducedFade}>{children}</motion.div>;
}
/** Animate the visible viewport rather than the very tall scroll contents.
 * Replaying preserves the scroll element and its position. */
export function ViewportAppear({ replay, from, children }: { replay: string; from?: keyof typeof offsets; children: ReactNode }) {
  const { full, fade } = useKitMotion(), controls = useAnimationControls();
  useLayoutEffect(() => {
    const offset = full && from ? offsets[from] : null;
    controls.set({ opacity: full || fade ? 0 : 1, x: offset && "x" in offset ? offset.x : 0, y: offset && "y" in offset ? offset.y : 0 });
    return () => controls.stop();
  }, [replay, from, full, fade, controls]);
  useEffect(() => {
    if (full || fade) void controls.start({ opacity: 1, x: 0, y: 0, transition: full ? spring.moderate : reducedFade });
  }, [replay, from, full, fade, controls]);
  return <motion.div data-reader-reveal className="flex min-h-0 min-w-0 flex-1 overflow-hidden" initial={full || fade ? { opacity: 0 } : false} animate={controls}>{children}</motion.div>;
}
/** A view that replaces another in place, sliding in from one side (the reading view and the list it came from). */
export function SlideIn({ from, skip = false, children }: { from: "left" | "right"; skip?: boolean; children: ReactNode }) {
  const { full, fade } = useKitMotion();
  // The slide is fully opaque in full-motion mode. Supply the start value
  // so Motion never has to resolve it from the newly mounted page's style.
  const initial = skip ? false : full ? { x: from === "left" ? "-100%" : "100%", opacity: 1 } : fade ? { x: 0, opacity: 0 } : false;
  return <motion.div className="h-full min-w-0" initial={initial} animate={{ x: 0, opacity: 1 }} transition={full ? spring.slow : reducedFade}>{children}</motion.div>;
}
/** Cross-fading sub-tab body with subtle spring settle in full motion. */
export function TabPanel({ panelKey, className, children }: { panelKey: string; className?: string; children: ReactNode }) {
  const { full, fade } = useKitMotion();
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        key={panelKey}
        className={className}
        initial={full ? { opacity: 0, y: 4 } : fade ? { opacity: 0 } : false}
        animate={{ opacity: 1, y: 0 }}
        exit={full ? { opacity: 0, y: -2, transition: spring.fast.exit } : fade ? { opacity: 0, transition: reducedFade } : undefined}
        transition={full ? spring.fast : fade ? reducedFade : instant}
      >
        {children}
      </motion.div>
    </AnimatePresence>
  );
}
/** Anchored dropdown surface animated with critically damped sidebarPopover motion. */
export function DropdownPanel({
  open,
  role = "dialog",
  "aria-label": label,
  className,
  children,
}: {
  open: boolean;
  role?: string;
  "aria-label"?: string;
  className?: string;
  children: ReactNode;
}) {
  const { full, fade } = useKitMotion();
  return (
    <AnimatePresence>
      {open ? (
        <motion.div
          key="dropdown"
          role={role}
          aria-label={label}
          className={className}
          initial={full ? { opacity: 0, y: -4, scale: 0.985 } : fade ? { opacity: 0 } : false}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={full ? { opacity: 0, y: -3, scale: 0.985 } : fade ? { opacity: 0 } : undefined}
          transition={full ? sidebarPopover : fade ? reducedFade : instant}
        >
          {children}
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}
