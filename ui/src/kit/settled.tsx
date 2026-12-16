import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { AnimatePresence } from "motion/react";

const SettledContext = createContext(false);
/** Whether this subtree is a page coming back into view: charts start settled instead of entering again. */
export function useSettled() { return useContext(SettledContext); }
/** Forces descendants (e.g. dragged/dropped Sortable cards) to skip initial entrance motion. */
export function ForceSettled({ children }: { children: ReactNode }) {
  return <SettledContext.Provider value={true}>{children}</SettledContext.Provider>;
}

/**
 * Mounts page content lazily on first visit and keeps it warm inside its hidden <section>
 * thereafter so revisiting a page is an instant zero-flash switch (zero remount, zero
 * ResizeObserver 0->W jump, zero replayed entry motion).
 */
export function ViewContent({ active, children }: { active: boolean; children: ReactNode }) {
  const [everActive, setEverActive] = useState(active);
  const [settled, setSettled] = useState(false);
  const shown = useRef(active);
  if (active && !everActive) setEverActive(true);
  useEffect(() => {
    if (active) shown.current = true;
    else if (shown.current) setSettled(true);
  }, [active]);
  if (!everActive) return null;
  return <SettledContext.Provider value={settled}>
    <AnimatePresence initial={!settled}><div key="view" className="contents">{children}</div></AnimatePresence>
  </SettledContext.Provider>;
}
