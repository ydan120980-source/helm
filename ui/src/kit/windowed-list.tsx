import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";

type WatchApi = {
  watchVisible: (node: HTMLElement, changed: (near: boolean) => void) => () => void;
  watchHeight: (node: HTMLElement, changed: (height: number) => void) => () => void;
};
const WindowContext = createContext<WatchApi | null>(null);

// A window-local layout registry, not a transcript cache. One IntersectionObserver and one
// shared ResizeObserver per pane; only nearby turn bodies mount.
export function WindowedList({ root, enabled, children }: { root: RefObject<HTMLDivElement | null>; enabled: boolean; children: ReactNode }) {
  const registry = useMemo(() => ({
    observer: null as IntersectionObserver | null,
    entries: new Map<HTMLElement, (near: boolean) => void>(),
    resizeObserver: null as ResizeObserver | null,
    heightEntries: new Map<HTMLElement, (height: number) => void>(),
  }), []);
  const api = useMemo<WatchApi>(() => ({
    watchVisible: (node, changed) => {
      registry.entries.set(node, changed); registry.observer?.observe(node);
      return () => { registry.observer?.unobserve(node); registry.entries.delete(node); };
    },
    watchHeight: (node, changed) => {
      registry.heightEntries.set(node, changed); registry.resizeObserver?.observe(node);
      return () => { registry.resizeObserver?.unobserve(node); registry.heightEntries.delete(node); };
    },
  }), [registry]);
  useLayoutEffect(() => {
    if (!enabled) return;
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) registry.entries.get(entry.target as HTMLElement)?.(entry.isIntersecting);
    }, { root: root.current, rootMargin: "1000px 0px" });
    const resizeObserver = new ResizeObserver(entries => {
      for (const entry of entries) {
        const value = entry.contentRect.height;
        if (value > 0) registry.heightEntries.get(entry.target as HTMLElement)?.(value);
      }
    });
    registry.observer = observer;
    registry.resizeObserver = resizeObserver;
    for (const node of registry.entries.keys()) observer.observe(node);
    for (const node of registry.heightEntries.keys()) resizeObserver.observe(node);
    return () => {
      registry.observer = null; observer.disconnect();
      registry.resizeObserver = null; resizeObserver.disconnect();
    };
  }, [registry, root, enabled]);
  return <WindowContext.Provider value={enabled ? api : null}>{children}</WindowContext.Provider>;
}

export function WindowedItem({ index, pinned, estimate = 560, attributes = {}, className = "", children }: { index: number; pinned: boolean; estimate?: number; attributes?: { [key: `data-${string}`]: string | number | boolean | undefined }; className?: string; children: ReactNode }) {
  const api = useContext(WindowContext), ref = useRef<HTMLDivElement>(null), height = useRef(estimate);
  const [near, setNear] = useState(index < 2), draw = !api || near || pinned;
  useLayoutEffect(() => {
    const node = ref.current; if (!node || !api) return;
    return api.watchVisible(node, visible => {
      // Do not take focused controls or a person's selection out from under them.
      if (!visible && (node.contains(document.activeElement) || window.getSelection()?.containsNode(node, true))) return;
      setNear(visible);
    });
  }, [api]);
  useLayoutEffect(() => {
    const node = ref.current; if (!node || !draw || !api) return;
    return api.watchHeight(node, value => { height.current = value; });
  }, [draw, api]);
  return <div ref={ref} {...attributes} data-windowed-item={index} data-windowed-drawn={draw ? "true" : "false"} className={"flex flex-col " + className} style={draw ? undefined : { height: height.current }}>
    {draw ? children : null}
  </div>;
}
