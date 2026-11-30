const listeners = new Set<() => void>();
let observer: MutationObserver | undefined;

// One shared document.body[class] observer for both shell state (dark theme / docked summary)
// and floating Sheet placement; disconnects automatically when the last subscriber unmounts.
export function subscribeBodyClass(listener: () => void) {
  listeners.add(listener);
  if (!observer) {
    observer = new MutationObserver(() => { for (const notify of listeners) notify(); });
    observer.observe(document.body, { attributes: true, attributeFilter: ["class"] });
  }
  return () => {
    listeners.delete(listener);
    if (!listeners.size) { observer?.disconnect(); observer = undefined; }
  };
}
