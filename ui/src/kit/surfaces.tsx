import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { animate, useMotionValue } from "motion/react";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from "@/components/ui/dialog";
import { Badge as FluidBadge } from "@/components/ui/badge";
import { Banner as FluidBanner, bannerMotion } from "@/components/ui/banner";
import { Table, TableHeader, TableBody, TableRow, TableHead, TableCell } from "@/components/ui/table";
import { fontWeights } from "@/lib/font-weight";
import { ScrollArea as FluidScrollArea } from "@/components/ui/scroll-area";
import { instant, spring } from "@ui/design/motion";
import { isComposing } from "./ime";
import { subscribeBodyClass } from "./body-class";
import { useKitMotion } from "./motion-mode";
import { Disclosure, EmptyState } from "./core-surfaces";

export { Disclosure, EmptyState };

interface SheetProps {
  open: boolean; onOpenChange: (open: boolean) => void; title: string; description?: string; size?: "sm" | "lg" | "xl" | "reader"; autoHeight?: boolean; subHeader?: ReactNode; footer?: ReactNode; scrollable?: boolean; placement?: "center" | "left" | "right"; dismissDrag?: boolean; children: ReactNode;
  /** A side sheet that floats as a whole card, inset from the window edges (owner 2026-10-28). */
  floating?: boolean;
  /** Shown before the title in a tile, and a line under it (a floating detail card). */
  icon?: ReactNode; subtitle?: ReactNode;
  /** Fallback element to restore keyboard focus to when the opening trigger (e.g. a dropdown menu item) has unmounted. */
  returnFocusTo?: HTMLElement | null | (() => HTMLElement | null);
  /** Optional Escape-key interceptor (runs only when not IME-composing). Call event.preventDefault() to override closing. */
  onEscapeKeyDown?: (event: KeyboardEvent) => void;
}
// The widget column (window-shell.js) docks or floats on the right: body.summary-docked / summary-floating.
const widgetsOpen = () => !document.body.classList.contains("session-reading") && (document.body.classList.contains("summary-docked") || document.body.classList.contains("summary-floating"));
// Every sheet stays inside the window and scrolls its body (owner 2026-11-01: the price editor's 43 candidates
// pushed its tabs and save button off-screen); scrollable={false} is the opt-out for a sheet known to be short.
export function Sheet({ open, onOpenChange, title, description, size = "sm", autoHeight = false, subHeader, footer, scrollable = true,
  placement = "center", dismissDrag = false, floating = false, icon, subtitle, returnFocusTo, onEscapeKeyDown, children }: SheetProps) {
  const lastOpen = useRef(false), trigger = useRef<HTMLElement | null>(null);
  const presentation = useRef({ placement, size });
  const retained = useRef({ title, description, icon, subtitle, subHeader, footer, children });
  // A floating detail card on the right moves to the left while the widget column is open, so it never
  // covers the widgets; opening the column with the card shown moves it over (owner 2026-10-29).
  const widgets = useSyncExternalStore(subscribeBodyClass, widgetsOpen);
  if (open) {
    presentation.current = { placement: placement === "right" && floating && widgets ? "left" : placement, size };
    retained.current = { title, description, icon, subtitle, subHeader, footer, children };
  }
  const shownPlacement = presentation.current.placement, shownSize = presentation.current.size;
  const shown = open ? { title, description, icon, subtitle, subHeader, footer, children } : retained.current;
  const panel = useRef<HTMLDivElement>(null), shift = useMotionValue(0), { full } = useKitMotion(), [viewport, setViewport] = useState(innerWidth), dragging = useRef<{ id: number; start: number; previous: number; time: number; velocity: number } | null>(null), snap = useRef<ReturnType<typeof animate> | null>(null);
  const side = shownPlacement !== "center", isReader = shownSize === "reader", bounded = scrollable || side || isReader, integratedBar = typeof document !== "undefined" && document.body.classList.contains("integrated-titlebar"), width = Math.min(viewport - (floating && side ? 32 : 0), floating && side ? (shownSize === "sm" ? 360 : shownSize === "xl" || isReader ? Math.min(680, Math.max(460, viewport - 48)) : 460) : shownSize === "sm" ? 400 : shownSize === "lg" ? 540 : isReader ? Math.min(980, viewport - 32) : 880), direction = shownPlacement === "left" ? -1 : 1;
  useEffect(() => { const resize = () => setViewport(innerWidth); window.addEventListener("resize", resize); return () => window.removeEventListener("resize", resize); }, []);
  useLayoutEffect(() => {
    if (open) { snap.current?.stop(); shift.set(0); }
    if (!side) return;
    const write = (value: number) => { if (panel.current) panel.current.style.translate = value + "px 0"; };
    write(shift.get());
    return shift.on("change", write);
  }, [shift, open, side]);
  useEffect(() => {
    if (!full) { snap.current?.stop(); shift.set(0); dragging.current = null; }
    else if (!open) { snap.current?.stop(); dragging.current = null; }
  }, [open, full, shift]);
  useEffect(() => () => { snap.current?.stop(); const element = panel.current, id = dragging.current?.id; if (element && id !== undefined && element.hasPointerCapture(id)) element.releasePointerCapture(id); }, []);
  const endDrag = (event: React.PointerEvent<HTMLDivElement>) => { const held = dragging.current; if (!held || held.id !== event.pointerId) return; dragging.current = null; if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId); if (event.type === "pointerup" && (Math.abs(shift.get()) > width / 3 || held.velocity * direction > 500)) { onOpenChange(false); return; } snap.current?.stop(); if (full) snap.current = animate(shift, 0, spring.slow); else shift.set(0); };
  if (open && !lastOpen.current) {
    const activeEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    trigger.current = activeEl && !activeEl.closest('[role="menu"]') ? activeEl : null;
  }
  lastOpen.current = open;
  const sideStyle = side
    ? floating
      ? {
          width,
          maxWidth: width,
          height: integratedBar ? "calc(100dvh - 60px)" : "calc(100dvh - 32px)",
          top: integratedBar ? "calc(50% + 22px)" : "50%",
          left: shownPlacement === "left" ? 16 + width / 2 : "auto",
          right: shownPlacement === "right" ? 16 - width / 2 : undefined,
        }
      : {
          width,
          maxWidth: width,
          height: integratedBar ? "calc(100dvh - 44px)" : "100dvh",
          top: integratedBar ? "calc(50% + 22px)" : "50%",
          left: shownPlacement === "left" ? width / 2 : "auto",
          right: shownPlacement === "right" ? -width / 2 : undefined,
        }
    : undefined;
  return <Dialog open={open} onOpenChange={onOpenChange}>
    <DialogContent ref={panel} size={isReader ? "xl" : shownSize} slideFrom={side ? shownPlacement as "left" | "right" : undefined} edgeAttached={side && !floating} data-sheet-placement={shownPlacement} data-sheet-reader={isReader ? "true" : undefined} data-sheet-auto-height={isReader && autoHeight ? "true" : undefined} className={isReader ? "ff-sheet-reader flex flex-col overflow-hidden" : bounded ? (side ? floating ? "flex flex-col rounded-2xl overflow-hidden" : shownPlacement === "left" ? "flex flex-col rounded-none rounded-r-2xl overflow-hidden" : "flex flex-col rounded-none rounded-l-2xl overflow-hidden" : "ff-sheet-scrollable flex flex-col") : undefined} style={sideStyle} closeLabel="关闭" {...(shown.description ? {} : { "aria-describedby": undefined })}
      onPointerDown={event => { if (!side || !dismissDrag || event.button !== 0 || !(event.target as Element).closest("[data-sheet-drag]")) return; snap.current?.stop(); dragging.current = { id: event.pointerId, start: event.clientX, previous: event.clientX, time: performance.now(), velocity: 0 }; event.currentTarget.setPointerCapture(event.pointerId); }} onPointerMove={event => { const held = dragging.current; if (!held || held.id !== event.pointerId) return; const now = performance.now(); held.velocity = (event.clientX - held.previous) / Math.max(1, now - held.time) * 1000; held.previous = event.clientX; held.time = now; shift.set(direction * Math.max(0, (event.clientX - held.start) * direction)); }} onPointerUp={endDrag} onPointerCancel={endDrag} onLostPointerCapture={() => { if (dragging.current) { dragging.current = null; if (full) snap.current = animate(shift, 0, spring.slow); else shift.set(0); } }}
      // Escape that confirms or cancels an input-method candidate is not a request to close.
      onEscapeKeyDown={(event: KeyboardEvent) => { if (isComposing(event)) { event.preventDefault(); return; } onEscapeKeyDown?.(event); }}
      // Focus moves to the first text input when present, otherwise to the dialog panel itself so
      // opening a dialog does not paint a jarring focus ring on a secondary footer button.
      onOpenAutoFocus={(event: Event) => {
        const container = event.currentTarget as HTMLElement | null;
        if (!container) return;
        const textInput = container.querySelector<HTMLElement>('input:not([disabled]):not([type="hidden"]), textarea:not([disabled])');
        if (textInput) {
          event.preventDefault();
          textInput.focus({ preventScroll: true });
        } else {
          event.preventDefault();
          if (!container.hasAttribute("tabindex")) container.setAttribute("tabindex", "-1");
          container.focus({ preventScroll: true });
        }
      }}
      onCloseAutoFocus={event => {
        const fallback = typeof returnFocusTo === "function" ? returnFocusTo() : returnFocusTo;
        const target = trigger.current?.isConnected ? trigger.current : fallback;
        if (target?.isConnected) {
          event.preventDefault();
          target.focus({ preventScroll: true });
        }
      }}>
      <DialogHeader data-sheet-drag={side && dismissDrag ? "" : undefined} className={bounded ? "shrink-0" : undefined}>{shown.icon || shown.subtitle ? <div className="flex min-w-0 items-center gap-3 pr-10">
        {shown.icon ? <span className="grid size-11 shrink-0 place-items-center rounded-xl bg-muted">{shown.icon}</span> : null}
        <div className="flex min-w-0 flex-col gap-0.5"><DialogTitle title={shown.title} className="truncate">{shown.title}</DialogTitle>{shown.subtitle ? <span className="truncate text-caption text-muted-foreground">{shown.subtitle}</span> : null}</div>
      </div> : <DialogTitle title={shown.title} className="truncate pr-8">{shown.title}</DialogTitle>}{shown.description ? <DialogDescription>{shown.description}</DialogDescription> : null}</DialogHeader>
      {shown.subHeader ? <div data-sheet-subheader className="shrink-0">{shown.subHeader}</div> : null}
      <div data-sheet-body className={isReader ? "flex min-h-0 flex-1 flex-col overflow-hidden text-body text-foreground" : "flex flex-col gap-3 text-body text-foreground" + (bounded ? " -mx-2 min-h-0 overflow-y-auto overflow-x-hidden px-2 pb-6 ff-scrollbar-hidden" : "") + (side ? " flex-1" : "")}>{shown.children}</div>
      {shown.footer ? <DialogFooter data-sheet-footer className={bounded ? "shrink-0" : undefined}>{shown.footer}</DialogFooter> : null}
    </DialogContent>
  </Dialog>;
}

export function Badge({ tone, children }: { tone: "neutral" | "warn"; children: ReactNode }) {
  return <FluidBadge color={tone === "warn" ? "amber" : "gray"}>{children}</FluidBadge>;
}
const bannerTransitions = {
  appear: { ...bannerMotion.appear, row: spring.moderate, banner: spring.moderate },
  dismiss: { ...bannerMotion.dismiss, row: spring.moderate.exit },
};
const bannerStaticTransitions = {
  appear: { ...bannerMotion.appear, row: instant, banner: instant, fromScale: 1 },
  dismiss: { ...bannerMotion.dismiss, row: instant, shrinkTo: 1 },
};
export function Banner({ tone, title, children, action, animate = true }: { tone: "info" | "warn" | "error"; title?: string; children: ReactNode; action?: ReactNode; animate?: boolean }) {
  return <FluidBanner status={tone === "warn" ? "warning" : tone} motion={animate ? bannerTransitions : bannerStaticTransitions}>
    <div className="flex w-full min-w-0 flex-wrap items-center justify-between gap-3"><div className="flex min-w-0 flex-1 flex-col gap-1.5">{title ? <span className="font-semibold text-body">{title}</span> : null}<div className="text-body">{children}</div></div>{action ? <div className="shrink-0">{action}</div> : null}</div>
  </FluidBanner>;
}

// title keeps a cell's existing native hover reading (spec section 7); it adds no hover card.
export interface Column<Row> {
  key: string; label: string; header?: ReactNode; render: (row: Row) => ReactNode;
  title?: (row: Row) => string | undefined; headerTitle?: string; align?: "left" | "right";
}
// onRowClick is a pointer convenience only: the keyboard path is a Button inside the row.
// variant "plain" draws no rules (Apple-style surfaces, owner 2026-10-29): a quiet header, rows apart by
// spacing only, and groupStart opens a little space above the first row of each group.
export function DataTable<Row>({ columns, rows, rowKey, onRowClick, size, rowEmphasis, variant = "ruled", groupStart }: { columns: Column<Row>[]; rows: Row[];
  rowKey: (row: Row) => string; onRowClick?: (row: Row) => void; size?: "default" | "compact";
  rowEmphasis?: (row: Row) => boolean; variant?: "ruled" | "plain"; groupStart?: (row: Row) => boolean }) {
  const plain = variant === "plain";
  return <div className="min-w-0 overflow-x-auto"><Table size={size}><TableHeader><TableRow className={plain ? "border-transparent" : undefined}>{columns.map(column => <TableHead key={column.key} title={column.headerTitle}
    className={"whitespace-nowrap" + (plain ? " pb-2 text-caption text-muted-foreground" : "") + (column.align === "right" ? " text-right" : "")}>{column.header ?? column.label}</TableHead>)}</TableRow></TableHeader>
    <TableBody>{rows.map((row, index) => <TableRow key={rowKey(row)} index={index} data-row-key={rowKey(row)}
      className={[onRowClick ? "cursor-pointer" : "", plain ? "border-transparent" : ""].join(" ").trim() || undefined}
      onClick={onRowClick ? event => { if (!(event.target as HTMLElement).closest("button, a, input, select, textarea")) onRowClick(row); } : undefined}>
      {columns.map(column => <TableCell key={column.key} title={column.title?.(row)}
        className={[rowEmphasis?.(row) ? "text-foreground" : "", index > 0 && groupStart?.(row) ? "pt-4" : "", column.align === "right" ? "text-right tabular-nums" : ""].join(" ").trim() || undefined}
        style={rowEmphasis?.(row) ? { fontVariationSettings: fontWeights.semibold } : undefined}>
        {column.render(row)}
      </TableCell>)}</TableRow>)}</TableBody>
  </Table></div>;
}

export function TreeBranch() {
  return <svg data-list-branch width={34} height={18} viewBox="0 0 34 18" aria-hidden="true"
    className="shrink-0 overflow-visible stroke-border" fill="none">
    <path d="M9 0V26 M9 0V4C9 7.2 11.2 9.5 14.5 9.5H28" />
  </svg>;
}
export function ListRow({ leading, title, meta, trailing, onClick, selected, multiline = false, level = 0 }: { leading?: ReactNode; title: ReactNode; meta?: ReactNode; trailing?: ReactNode; onClick?: () => void; selected?: boolean; multiline?: boolean; level?: 0 | 1 }) {
  const content = <>{level === 1 ? <TreeBranch /> : null}{leading}<span className="flex flex-1 items-center gap-2 text-left"><span className="text-subtitle">{title}</span>{meta ? <span className="text-caption text-muted-foreground">{meta}</span> : null}</span>{trailing}</>;
  const classes = "flex w-full items-center gap-2 border-b border-border/30 text-foreground " + (multiline ? "min-h-9 " : "h-9 ") + (selected ? "bg-selected" : "bg-transparent");
  return onClick ? <button type="button" className={classes} style={{ outlineColor: "var(--focus-ring)" }} aria-pressed={Boolean(selected)} onClick={onClick}>{content}</button> : <div className={classes}>{content}</div>;
}
/** A long document's outline: one line per part, the current one selected; choosing one jumps there.
 * It stays in view while the document beside it scrolls. */
type OutlineEntry = { key: string; label: string; meta?: string; time?: string; flag?: string; before?: string; marked?: boolean; lead?: ReactNode };
const OutlineRow = memo(function OutlineRow({ item, selected, onSelect, mono }: { item: OutlineEntry; selected: boolean; onSelect: (key: string) => void; mono: boolean }) {
  return <Fragment>{item.before ? <span className="px-2 pt-2 text-micro text-muted-foreground" data-outline-gap>{item.before}</span> : null}<button type="button" onClick={() => onSelect(item.key)} aria-current={selected ? "true" : undefined} data-outline-item={item.key} data-marked={item.marked || undefined}
      className={"ff-outline-item relative flex min-w-0 flex-col rounded-lg px-2 py-1.5 text-left text-caption outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-ring " + (item.marked || selected ? "bg-selected text-foreground" : "text-muted-foreground")}>
      <span className={"relative flex min-w-0 gap-2 " + (item.lead ? "items-center" : "items-baseline")}>
        {item.lead ? <span className="flex shrink-0 items-center">{item.lead}</span> : null}
        {item.time ? <time className="shrink-0 text-micro tabular-nums text-muted-foreground">{item.time}</time> : null}
        <span className={"line-clamp-2 min-w-0 flex-1 break-words" + (mono ? " font-mono" : "")}>{item.label}</span>
        {item.flag ? <span className="size-1.5 shrink-0 self-center rounded-full bg-warning" title={item.flag} role="img" aria-label={item.flag} data-outline-flag /> : null}
      </span>
      {item.meta ? <span className="relative text-micro text-muted-foreground">{item.meta}</span> : null}
    </button></Fragment>;
});
const OUTLINE_FOLLOW_MS = 80;
export function OutlineNav({ items, active, onSelect, fill = true, mono = false, "aria-label": label }: { items: OutlineEntry[]; active: string | null; onSelect: (key: string) => void; fill?: boolean; mono?: boolean; "aria-label": string }) {
  const root = useRef<HTMLElement>(null);
  const latestSelect = useRef(onSelect);
  const lastFollowAt = useRef(0);
  useLayoutEffect(() => { latestSelect.current = onSelect; });
  const select = useCallback((key: string) => latestSelect.current(key), []);
  // Keep the active entry in view inside the outline via an 80ms leading+trailing throttle:
  // avoids per-frame synchronous offsetTop flushes during rapid 300Hz scrolling while staying responsive to held j/k.
  useEffect(() => {
    if (active === null) return;
    const sync = () => {
      lastFollowAt.current = performance.now();
      const nav = root.current, item = nav?.querySelector<HTMLElement>('[data-outline-item="' + CSS.escape(active) + '"]');
      if (!nav || !item) return;
      if (item.offsetTop < nav.scrollTop) nav.scrollTop = item.offsetTop;
      else if (item.offsetTop + item.offsetHeight > nav.scrollTop + nav.clientHeight) nav.scrollTop = item.offsetTop + item.offsetHeight - nav.clientHeight;
    };
    const elapsed = performance.now() - lastFollowAt.current;
    if (elapsed >= OUTLINE_FOLLOW_MS) {
      const frame = requestAnimationFrame(sync);
      return () => cancelAnimationFrame(frame);
    }
    const timer = setTimeout(sync, OUTLINE_FOLLOW_MS - elapsed);
    return () => clearTimeout(timer);
  }, [active]);
  return <nav ref={root} aria-label={label} className={(fill ? "ff-reader-outline " : "") + "flex flex-col gap-0.5"} data-outline>
    {items.map(item => <OutlineRow key={item.key} item={item} selected={item.key === active} onSelect={select} mono={mono} />)}
  </nav>;
}
/** A search result that opens what it found: a heading line (lead, title, meta, aside) over the matching
 * lines, each a label and the text around the match with the match marked. */
export function ResultRow({ lead, title, meta, aside, lines, onClick, "aria-label": label }: {
  lead?: ReactNode; title: string; meta?: string; aside?: string; lines: { key: string; label: string; before: string; match: string; after: string }[]; onClick: () => void; "aria-label": string;
}) {
  return <button type="button" onClick={onClick} aria-label={label} data-result-row
    className="flex w-full min-w-0 cursor-pointer flex-col gap-1 rounded-xl px-2 py-2 text-left outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-ring">
    <span className="flex w-full min-w-0 items-center gap-2 text-caption">
      {lead}<span className="min-w-0 truncate font-medium text-foreground">{title}</span>
      {meta ? <span className="shrink-0 text-muted-foreground">{meta}</span> : null}
      {aside ? <span className="ml-auto shrink-0 tabular-nums text-muted-foreground">{aside}</span> : null}
    </span>
    {lines.map(line => <span key={line.key} className="flex min-w-0 gap-2 pl-6 text-caption text-muted-foreground" data-result-line>
      <span className="w-10 shrink-0">{line.label}</span>
      <span className="min-w-0 truncate">{line.before}<mark className="rounded-lg bg-selected px-0.5 text-foreground">{line.match}</mark>{line.after}</span>
    </span>)}
  </button>;
}
// One setting: its name and an optional explanation on the left, its control on the right.
export function SettingRow({ title, description, control }: { title: ReactNode; description?: ReactNode; control?: ReactNode }) {
  return <div className="flex min-h-9 items-center justify-between gap-3 border-b border-border/30 py-3 last:border-b-0" data-setting-row>
    <div className="flex min-w-0 flex-col gap-1"><span className="text-body text-foreground">{title}</span>{description ? <span className="text-caption text-muted-foreground">{description}</span> : null}</div>
    {control ? <div className="flex shrink-0 items-center gap-3">{control}</div> : null}
  </div>;
}
// A card is lifted by a soft shadow when surface="card" (default: Overview and discrete entity cards),
// or sits directly on the matte workspace canvas when surface="plain" (Scheme M1 analytical/list/settings views).
// fill: takes its grid cell's full height; divider: adds a feathered top hairline above a plain section.
export function Card({ children, compact = false, title, meta, onClick, fill = false, surface = "card", divider = false }: {
  children: ReactNode; compact?: boolean; title?: string; meta?: ReactNode; onClick?: () => void; fill?: boolean;
  surface?: "card" | "plain"; divider?: boolean;
}) {
  const box = surface === "plain"
    ? "ff-plain-section flex min-w-0 flex-col gap-3" + (divider ? " ff-plain-divider pt-6" : "") + (fill ? " h-full" : "")
    : (compact ? "p-4" : "p-6") + " flex min-w-0 flex-col gap-3 rounded-2xl bg-card shadow-card" + (fill ? " h-full" : "");
  return <div className={box} data-card-surface={surface} onClick={onClick ? event => { if (!(event.target as Element).closest("button,a,input,select,textarea,summary,[role=button],[role=slider],[contenteditable]") && !String(window.getSelection?.() || "")) onClick(); } : undefined}>
    {title || meta ? <div className="flex items-center justify-between gap-3">{title ? <h3 className="text-subtitle font-semibold text-foreground">{title}</h3> : <span />}{meta ? <span className="text-caption tabular-nums text-muted-foreground">{meta}</span> : null}</div> : null}
    {children}
  </div>;
}
export function PageHeader({ title, description, actions, inlineActions }: {
  title: string; description?: string; actions?: ReactNode; inlineActions?: ReactNode;
}) {
  return <header className="flex flex-wrap items-center justify-between gap-3">
    <div className="flex min-w-0 flex-wrap items-center gap-4">
      <div className="flex min-w-0 flex-col gap-2"><h1 className="text-display font-semibold text-foreground">{title}</h1>{description ? <p className="text-caption text-muted-foreground">{description}</p> : null}</div>
      {inlineActions}
    </div>
    {actions}
  </header>;
}
export function SectionHeader({ title, description, actions }: { title: string; description?: string; actions?: ReactNode }) {
  return <div className="flex items-center justify-between gap-3"><div className="flex min-w-0 flex-col gap-2"><h2 className="text-title font-semibold text-foreground">{title}</h2>{description ? <p className="text-caption text-muted-foreground">{description}</p> : null}</div>{actions}</div>;
}
export type UnknownLabel = "未知" | "未定价" | "—" | "未报告" | "未计入" | "无法估算" | "没有记录";
export function Value({ value, unknown = "未知", className }: {
  value: string | null | undefined; unknown?: UnknownLabel; className?: string;
}) {
  return <span className={"tabular-nums " + (className ?? "")}
    data-value={value == null ? "unknown" : undefined}>{value ?? unknown}</span>;
}
// Read-only multi-line text (a JSON preview). Focusable so the keyboard can scroll it.
export function CodeBlock({ text, "aria-label": label }: { text: string; "aria-label": string }) {
  return <pre tabIndex={0} aria-label={label} className="max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-xl bg-surface-2 p-4 font-mono text-caption text-foreground">{text}</pre>;
}
// A bounded scrolling list. The edge fades show only where content continues, and drop while
// focus is inside so the focused row reads fully; at either end the wheel moves the page on.
const heights = { sm: "max-h-64", md: "max-h-96", lg: "max-h-128", fill: "h-full" };
// data-overflow marks a viewport that really scrolls: a scroll timeline can keep its last value after
// the content shrinks, so the fade applies only while there is something to scroll.
export function ScrollArea({ children, maxHeight, "aria-label": label }: { children: ReactNode; maxHeight: "sm" | "md" | "lg" | "fill"; "aria-label": string }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const viewport = root.current?.querySelector<HTMLElement>("[data-slot=scroll-area-viewport]");
    if (!viewport) return;
    // Reading scrollHeight forces a layout, so a page that streams content in would pay one layout per mutation
    // record. Both observers therefore only ask for one check on the next frame, and the frame is skipped when it
    // has already been scheduled — the attribute lands in the same frame the person would have seen it before.
    let queued = 0;
    const check = () => viewport.toggleAttribute("data-overflow", viewport.scrollHeight > viewport.clientHeight + 1);
    const schedule = () => { if (!queued) queued = requestAnimationFrame(() => { queued = 0; check(); }); };
    const resize = new ResizeObserver(schedule), content = new MutationObserver(schedule);
    resize.observe(viewport); for (const child of viewport.children) resize.observe(child);
    content.observe(viewport, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["style"] });
    check();
    return () => { if (queued) cancelAnimationFrame(queued); resize.disconnect(); content.disconnect(); };
  }, []);
  return <FluidScrollArea ref={root} aria-label={label} className={maxHeight === "fill" ? "min-h-0 flex-1" : undefined} viewportClassName={"ff-scroll-fade ff-scroll-focus " + heights[maxHeight]}>{children}</FluidScrollArea>;
}
