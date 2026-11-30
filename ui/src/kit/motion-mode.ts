import { useSyncExternalStore } from "react";
import { useReducedMotion } from "motion/react";

export type MotionMode = "full" | "reduced" | "off";

const listeners = new Set<() => void>();
let observer: MutationObserver | undefined;
const read = (): MotionMode => {
  const mode = document.body.dataset.motion;
  return mode === "reduced" || mode === "off" ? mode : "full";
};
function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!observer) {
    observer = new MutationObserver(() => { for (const notify of listeners) notify(); });
    observer.observe(document.body, { attributes: true, attributeFilter: ["data-motion"] });
  }
  return () => { listeners.delete(listener); if (!listeners.size) { observer?.disconnect(); observer = undefined; } };
}
// One shared document.body[data-motion] observer for UiProviders and kit components;
// disconnects automatically when the last subscriber unmounts.
export function useMotionMode(): MotionMode {
  return useSyncExternalStore(subscribe, read);
}
export function useKitMotion() {
  const mode = useMotionMode(), reduced = useReducedMotion();
  // fade: reduced motion (the app setting or the system's) - no movement, changes cross-fade.
  return { mode, full: mode === "full" && !reduced, fade: mode === "reduced" || mode === "full" && Boolean(reduced) };
}
