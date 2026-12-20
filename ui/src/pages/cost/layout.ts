import { useLayoutEffect, useRef, useState } from "react";

// Composition uses its measured width for the 400/600px chart layouts.
export function useCostWidth(enabled = true) {
  const ref = useRef<HTMLDivElement>(null), measuredWidth = useRef(0);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (!enabled) return;
    const element = ref.current; if (!element) return;
    let frame = 0;
    const observer = new ResizeObserver(entries => {
      const next = Math.round(entries[0]?.contentRect.width ?? 0);
      if (next <= 0 || measuredWidth.current === next) return;
      measuredWidth.current = next;
      if (frame) cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => { frame = 0; setWidth(next); });
    }); observer.observe(element);
    return () => { cancelAnimationFrame(frame); observer.disconnect(); };
  }, [enabled]);
  return { ref, width, narrow: width > 0 && width <= 760 };
}
