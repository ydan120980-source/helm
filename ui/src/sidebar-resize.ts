// The outer menu's width is the person's: dragged or set with the arrow keys between two limits, a double click returns to
// the default (owner 2026-11-02, docs/m2/UI-SESSIONS-MULTI-20261102.md). Remembered in this window's own storage only.
const KEY = "agentusage.sidebar.width.v1", MIN = 148, MAX = 280, DEFAULT = 176, STEP = 8;
const FADE_START = 180, COLLAPSE_AT = 120, MIN_DRAG = 88;
const clamp = (value: number) => Math.min(MAX, Math.max(MIN, Math.round(value)));
function saved() { try { const value = Number(localStorage.getItem(KEY)); return value ? clamp(value) : null; } catch { return null; } }
function remember(value: number) { try { if (value === DEFAULT) localStorage.removeItem(KEY); else localStorage.setItem(KEY, String(value)); } catch { /* This visit only. */ } }

export function attachSidebarResize(options?: { onCollapse?: () => void; onDragEnd?: () => void }) {
  const bar = document.querySelector<HTMLElement>(".topbar"); if (!bar) return () => {};
  const root = document.documentElement, handle = document.createElement("div");
  let width = saved() ?? DEFAULT;
  const maxForViewport = () => window.innerWidth < 1320 ? Math.max(MIN, Math.min(MAX, Math.round(window.innerWidth * 0.18))) : MAX;
  const apply = (scrubbing = false) => {
    const effective = scrubbing ? width : Math.min(width, maxForViewport());
    if (!scrubbing && effective === DEFAULT) root.style.removeProperty("--sidebar-width"); else root.style.setProperty("--sidebar-width", effective + "px");
    if (scrubbing) {
      const progress = Math.max(0, Math.min(1, (width - COLLAPSE_AT) / (FADE_START - COLLAPSE_AT)));
      root.style.setProperty("--sidebar-label-progress", progress.toFixed(3));
    } else {
      root.style.removeProperty("--sidebar-label-progress");
    }
    handle.setAttribute("aria-valuenow", String(effective));
  };
  handle.className = "sidebar-resizer"; handle.tabIndex = 0;
  handle.setAttribute("role", "separator"); handle.setAttribute("aria-orientation", "vertical"); handle.setAttribute("aria-label", "调整菜单宽度");
  handle.setAttribute("aria-valuemin", String(MIN)); handle.setAttribute("aria-valuemax", String(MAX)); handle.title = "拖动调整宽度，双击恢复默认";
  const tip = document.createElement("span");
  tip.className = "sidebar-resizer-tip";
  tip.setAttribute("aria-hidden", "true");
  tip.textContent = "拖动调整侧边栏";
  handle.append(tip);
  let grab: { id: number; offset: number } | null = null;
  const down = (event: PointerEvent) => { if (event.button !== 0) return; event.preventDefault(); grab = { id: event.pointerId, offset: event.clientX - width }; handle.setPointerCapture(event.pointerId); handle.dataset.dragging = ""; document.body.classList.add("sidebar-resizing"); };
  const move = (event: PointerEvent) => {
    if (grab?.id !== event.pointerId) return;
    width = Math.min(MAX, Math.max(MIN_DRAG, Math.round(event.clientX - grab.offset)));
    apply(true);
  };
  const up = (event: PointerEvent) => {
    if (grab?.id !== event.pointerId) return;
    grab = null;
    delete handle.dataset.dragging;
    document.body.classList.remove("sidebar-resizing");
    if (width < COLLAPSE_AT && options?.onCollapse) {
      width = saved() ?? DEFAULT;
      apply(false);
      options.onCollapse();
      options.onDragEnd?.();
      return;
    }
    width = clamp(width);
    apply(false);
    remember(width);
    options?.onDragEnd?.();
  };
  const key = (event: KeyboardEvent) => {
    const next = event.key === "ArrowLeft" ? width - STEP : event.key === "ArrowRight" ? width + STEP : event.key === "Home" ? MIN : event.key === "End" ? MAX : null;
    if (next === null) return;
    event.preventDefault(); event.stopPropagation(); width = clamp(next); apply(false); remember(width);
  };
  const reset = () => { width = DEFAULT; apply(false); remember(width); };
  const onViewportResize = () => { if (!grab) apply(false); };
  window.addEventListener("resize", onViewportResize, { passive: true });
  handle.addEventListener("pointerdown", down); handle.addEventListener("pointermove", move); handle.addEventListener("pointerup", up); handle.addEventListener("pointercancel", up);
  handle.addEventListener("keydown", key); handle.addEventListener("dblclick", reset);
  bar.append(handle); apply(false);
  return () => {
    window.removeEventListener("resize", onViewportResize);
    const wasResizing = document.body.classList.contains("sidebar-resizing");
    handle.remove();
    root.style.removeProperty("--sidebar-width");
    root.style.removeProperty("--sidebar-label-progress");
    document.body.classList.remove("sidebar-resizing");
    if (wasResizing) options?.onDragEnd?.();
  };
}
