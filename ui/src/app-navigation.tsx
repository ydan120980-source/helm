import { memo, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { shellGlide } from "@ui/design/motion";
import { useKitMotion } from "./kit/motion-mode";
import { isComposing } from "./kit/ime";
import { views, viewNames } from "./app-store";
import { useQuotaGrid } from "./pages/quota/shared";

const icons = { quota: "layout-grid", stats: "chart-line", projects: "folder", sessions: "history", sources: "database", settings: "settings" };
type View = typeof views[number];
const FLIP_TIMING: KeyframeAnimationOptions = { duration: shellGlide.durationMs, easing: shellGlide.easing };

function readRailPillWidth(): number {
  const rail = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--sidebar-rail"));
  return (Number.isFinite(rail) && rail > 0 ? rail : 60) - 16;
}

function SelectionIndicator({
  parent,
  selected,
  collapsed,
  variableWidth = false,
}: {
  parent: RefObject<HTMLElement | null>;
  selected: string;
  collapsed?: boolean;
  variableWidth?: boolean;
}) {
  type Rect = { x: number; y: number; width: number; height: number };
  const [rects, setRects] = useState(new Map<string, Rect>()), { full } = useKitMotion();
  const hasPlacedRef = useRef(false);
  const pillRef = useRef<HTMLSpanElement>(null);
  const prevRectRef = useRef<Rect | null>(null);
  const railWidthRef = useRef<number | null>(null);

  useEffect(() => {
    const root = parent.current; if (!root) return;
    let frame = 0;
    const measure = () => {
      frame = 0;
      if (!root.getClientRects().length) return;
      const next = new Map<string, Rect>();
      for (const child of root.children) if (child instanceof HTMLElement && child.tagName === "BUTTON") {
        const key = child.dataset.view ?? child.dataset.filter; if (!key) continue;
        if (child.offsetWidth === 0 && child.offsetHeight === 0) continue;
        next.set(key, { x: child.offsetLeft, y: child.offsetTop, width: child.offsetWidth, height: child.offsetHeight });
      }
      if (!next.size) return;
      // Coalesce geometry updates without synchronous flushSync layout thrashing.
      setRects(previous => previous.size === next.size && [...next].every(([key, value]) => {
        const old = previous.get(key);
        return old && old.x === value.x && old.y === value.y && old.width === value.width && old.height === value.height;
      }) ? previous : next);
    };
    const schedule = () => {
      if (frame) return;
      frame = requestAnimationFrame(measure);
    };
    // ResizeObserver runs naturally post-layout & pre-paint (zero forced reflow, same-frame placement).
    if (typeof ResizeObserver === "undefined") measure();
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(schedule) : null;
    if (observer) {
      observer.observe(root);
      for (const child of root.children) if (child.tagName === "BUTTON") observer.observe(child);
    }
    const children = new MutationObserver(() => {
      if (observer) for (const child of root.children) if (child.tagName === "BUTTON") observer.observe(child);
      schedule();
    });
    children.observe(root, { childList: true });
    window.addEventListener("ui-shell-layout", schedule);
    return () => {
      cancelAnimationFrame(frame);
      observer?.disconnect();
      children.disconnect();
      window.removeEventListener("ui-shell-layout", schedule);
    };
  }, [parent]);

  const rect = rects.get(selected);
  // Keep sidebar pill inside the 60px collapsed rail safe zone from frame 0 of collapse
  // so .topbar's GPU clip-path never clips its right rounded edge flat or snaps at t=240ms.
  const displayWidth = rect
    ? (collapsed ? (railWidthRef.current ??= readRailPillWidth()) : rect.width)
    : 0;

  useLayoutEffect(() => {
    if (!rect) return;
    const target = { x: rect.x, y: rect.y, width: displayWidth, height: rect.height };
    const prev = prevRectRef.current;
    prevRectRef.current = target;
    if (!variableWidth || !full || !prev) return;
    const el = pillRef.current;
    if (!el || typeof el.animate !== "function") return;
    if (prev.x === target.x && prev.y === target.y && prev.width === target.width) return;
    const scaleX = target.width > 0 ? prev.width / target.width : 1;
    for (const anim of el.getAnimations()) anim.cancel();
    el.animate(
      [
        { transform: `translate3d(${prev.x}px, ${prev.y}px, 0) scaleX(${scaleX})` },
        { transform: `translate3d(${target.x}px, ${target.y}px, 0) scaleX(1)` },
      ],
      FLIP_TIMING,
    );
  }, [rect, displayWidth, variableWidth, full]);

  useEffect(() => {
    if (rect) hasPlacedRef.current = true;
  }, [rect]);

  if (!rect) return null;
  const { x, y, height } = rect;
  return (
    <span
      ref={pillRef}
      aria-hidden="true"
      className="motion-indicator"
      data-animated={!variableWidth && full && hasPlacedRef.current ? "true" : undefined}
      style={{
        width: displayWidth,
        height,
        transformOrigin: variableWidth ? "left center" : undefined,
        transform: `translate3d(${x}px, ${y}px, 0)`,
      }}
    />
  );
}
export const Navigation = memo(function Navigation({ view, collapsed, badges, onNavigate, onPrefetch }: { view: View; collapsed: boolean; badges: Record<string, { count: number; title: string }>; onNavigate(view: View): void; onPrefetch?(view: View): void }) {
  const root = useRef<HTMLElement>(null);
  return <nav ref={root} aria-label="主导航" className="motion-group motion-ready">
    {views.map((name, index) => {
      const count = badges[name]?.count ?? 0, title = [collapsed ? viewNames[name] : "", count ? badges[name].title : ""].filter(Boolean).join(" · ");
      return <NavItem key={name} view={name} index={index} current={view === name} title={title} count={count} badgeTitle={count ? badges[name].title : undefined} onClick={() => onNavigate(name)} onPrefetch={onPrefetch ? () => onPrefetch(name) : undefined} />;
    })}
    <SelectionIndicator parent={root} selected={view} collapsed={collapsed} />
  </nav>;
});
function NavItem({ view, index, current, title, count, badgeTitle, onClick, onPrefetch }: { view: View; index: number; current: boolean; title: string; count: number; badgeTitle?: string; onClick(): void; onPrefetch?(): void }) {
  return <>
    {index === 0 || index === 4 ? <span className="nav-caption" aria-hidden="true">{index === 0 ? "工作" : "管理"}</span> : null}
    <button data-view={view} data-nav-index={index} aria-current={current ? "page" : undefined} title={title || undefined} data-badge-title={badgeTitle} data-shortcut={"Ctrl+" + (index + 1)} onClick={onClick} onPointerEnter={onPrefetch} onFocus={onPrefetch}>
      <img src={"assets/ui/" + icons[view] + ".svg"} alt="" /><span className="nav-label">{view === "sources" ? "Agent" : viewNames[view]}</span>
      {view === "quota" || view === "sources" ? <span className="nav-badge" aria-hidden="true" hidden={!count}>{count > 99 ? "99+" : count || ""}</span> : null}
    </button>
  </>;
}
export function QuotaFilters() {
  const { host, grid } = useQuotaGrid(), root = useRef<HTMLDivElement>(null), selected = host.get().prefs.filter;
  const items = Object.entries(host.model.FILTERS).map(([value, filter]) => ({ value, label: filter.label, count: value === "idle" ? grid.visibleIdle.length : grid.shown.filter(filter.match).length }));
  return <div id="quotaFilter" ref={root} className="range-tabs motion-group motion-ready" role="group" aria-label="筛选卡片" onKeyDown={event => {
    if (isComposing(event) || event.altKey || event.ctrlKey || event.metaKey || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button")], index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : (index + (event.key === "ArrowRight" ? 1 : -1) + buttons.length) % buttons.length;
    event.preventDefault(); buttons[next]?.focus(); buttons[next]?.click();
  }}>
    {items.map(item => <button key={item.value} type="button" data-filter={item.value} aria-pressed={selected === item.value} tabIndex={selected === item.value ? 0 : -1}
      onClick={() => host.setPreference("filter", item.value as typeof selected)}>{item.label}<em>{item.count}</em></button>)}
    <SelectionIndicator parent={root} selected={selected} variableWidth />
  </div>;
}
