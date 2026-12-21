import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { appShell, ownNavigation, showShellView, views } from "./app-store";
import type { ViewName } from "./data/types";
import { attachSidebarResize } from "./sidebar-resize";
import { cancelShellTransition, flushShellDeferred, glideShellTransition, measureShellMain, playSurfaceReveal } from "./kit/shell-transition";
import { subscribeAgeTick } from "./data/age-tick";

// Current shared presentation policy. Source, account and credential capabilities
// remain with their data hosts.
type Presentation = {
  uiDetail: { cancelScroll(): void; scrollTo(top: number): void };
  uiMotion: { indicators(): void; setPreference(value: string): void };
  uiKeyboard: { guard(event: KeyboardEvent): boolean; isComposing(): boolean; editable(target: EventTarget | null): boolean };
  usageData?: { collection(): { enabled: boolean; collecting: boolean; error: string | null; checkedAt: string | null } };
};
export const presentation = window as unknown as Presentation;
function saved(key: string, fallback: boolean, yes: string) {
  try { const value = localStorage.getItem(key); return value === null ? fallback : value === yes; } catch { return fallback; }
}
function remember(key: string, value: string) { try { localStorage.setItem(key, value); } catch { /* Session only. */ } }
function useMedia(query: string) {
  const [matches, setMatches] = useState(() => matchMedia(query).matches);
  useEffect(() => { const media = matchMedia(query), changed = () => setMatches(media.matches); media.addEventListener("change", changed); changed(); return () => media.removeEventListener("change", changed); }, [query]);
  return matches;
}
export function useShellBehavior(view: ViewName, ready: boolean, dark: boolean) {
  const integrated = Boolean(window.windowBridge), narrow = useMedia("(max-width: 800px)"), compact = useMedia("(min-width: 801px) and (max-width: 1120px)"), wide = useMedia("(min-width: 1360px)");
  const [savedCollapsed, setCollapsed] = useState(() => saved("agentusage.sidebar.v1", false, "collapsed"));
  // While a conversation, Projects workbench, or compact split-screen window is active the menu folds to its rail; Ctrl+B opens it for this visit only.
  const [reading, setReading] = useState(false), [peek, setPeek] = useState(false);
  const effectiveReading = reading && view === "sessions";
  const autoRail = effectiveReading || view === "projects" || compact, collapsed = autoRail ? !peek : savedCollapsed;
  const [docked, setDocked] = useState(() => !saved("agentusage.summary.v1", false, "closed"));
  const [floating, setFloating] = useState(false), [inactive, setInactive] = useState(false), [attention, setAttention] = useState({ count: 0, label: "" });
  const history = useRef<ViewName[]>([view]), index = useRef(0), positions = useRef(new Map<ViewName, number>());
  const [historyIndex, setHistoryIndex] = useState(0), [historyLength, setHistoryLength] = useState(1);
  const pendingTop = useRef(0), departedTop = useRef<number | null>(null), previous = useRef<ViewName | null>(null), restoreFrame = useRef(0);
  const summaryOffered = view !== "settings" && view !== "projects" && !effectiveReading, dock = integrated && summaryOffered && wide && docked, float = integrated && summaryOffered && !wide && floating;
  const navigate = (next: ViewName, traveling = false) => {
    if (appShell.get().view === next) return;
    window.dispatchEvent(new Event("ui-view-leave"));
    presentation.uiDetail?.cancelScroll();
    departedTop.current = scrollY;
    positions.current.set(appShell.get().view, departedTop.current);
    if (!appShell.get().ready) { history.current = [next]; index.current = 0; pendingTop.current = 0; }
    else if (!traveling) { history.current.splice(index.current + 1); history.current.push(next); index.current++; pendingTop.current = 0; }
    setHistoryIndex(index.current); setHistoryLength(history.current.length);
    setFloating(false); setPeek(false); showShellView(next, pendingTop.current);
  };
  const travel = (delta: number) => {
    const next = index.current + delta;
    if (next < 0 || next >= history.current.length) return;
    index.current = next; pendingTop.current = positions.current.get(history.current[next]) ?? 0;
    navigate(history.current[next], true);
  };
  const toggleSidebar = () => autoRail ? setPeek(value => !value) : setCollapsed(value => { remember("agentusage.sidebar.v1", value ? "expanded" : "collapsed"); return !value; });
  const toggleSummary = () => {
    if (!summaryOffered) return;
    if (wide) setDocked(value => { remember("agentusage.summary.v1", value ? "closed" : "open"); return !value; });
    else setFloating(value => !value);
  };
  const setSummaryOpen = (open: boolean) => {
    if (!summaryOffered) return;
    if (wide) { remember("agentusage.summary.v1", open ? "open" : "closed"); setDocked(open); }
    else setFloating(open);
  };
  useLayoutEffect(() => ownNavigation(navigate));
  useLayoutEffect(() => {
    if (!ready || previous.current === view) return;
    const isRealSwitch = previous.current !== null;
    previous.current = view;
    window.dispatchEvent(new CustomEvent("ui-view-change", { detail: view }));
    if (isRealSwitch) {
      playSurfaceReveal(document.getElementById(view), "main");
    }
    cancelAnimationFrame(restoreFrame.current);
    const top = pendingTop.current;
    // A top-to-top switch has no scroll to restore. Reading scrollY again
    // after the new page mounts would synchronously lay out that page.
    // On page navigation, jump synchronously in layout so the newly visible view
    // never renders a single frame at the departed scroll offset or springs back.
    if (top !== 0 || departedTop.current !== 0) {
      presentation.uiDetail?.cancelScroll();
      const targetTop = top <= 0 ? 0 : Math.max(0, Math.min(document.documentElement.scrollHeight - innerHeight, top));
      window.scrollTo({ top: targetTop, behavior: "instant" });
      if (top > 0 && Math.abs(window.scrollY - top) > 2) {
        restoreFrame.current = requestAnimationFrame(() => {
          if (appShell.get().view === view) {
            const clamped = Math.max(0, Math.min(document.documentElement.scrollHeight - innerHeight, top));
            window.scrollTo({ top: clamped, behavior: "instant" });
          }
        });
      }
    }
    return () => cancelAnimationFrame(restoreFrame.current);
  }, [ready, view]);
  const prevGeometryRef = useRef<{ view: ViewName; collapsed: boolean; dock: boolean; projects: boolean; reading: boolean; compact: boolean; wide: boolean; narrow: boolean } | null>(null);
  useLayoutEffect(() => {
    const isProjects = view === "projects";
    const prev = prevGeometryRef.current;
    const viewChanged = prev !== null && prev.view !== view;
    const mediaChanged = prev !== null && (prev.compact !== compact || prev.wide !== wide || prev.narrow !== narrow);
    const sidebarChanged = prev !== null && prev.collapsed !== collapsed;
    const dockChanged = prev !== null && prev.dock !== dock;
    const geometryChanged = prev !== null && (sidebarChanged || dockChanged);
    const beforeRect = geometryChanged && !mediaChanged && integrated && prev
      ? measureShellMain({ collapsed: prev.collapsed, dock: prev.dock, projects: prev.projects, reading: prev.reading })
      : null;
    const nextGeom = { collapsed, dock, projects: isProjects, reading: effectiveReading };
    prevGeometryRef.current = { view, ...nextGeom, compact, wide, narrow };

    document.body.classList.toggle("session-reading", effectiveReading);
    document.body.classList.toggle("projects-workbench", isProjects);
    document.body.classList.toggle("integrated-titlebar", integrated);
    document.body.classList.toggle("sidebar-collapsed", integrated && collapsed);
    document.body.classList.toggle("summary-docked", dock);
    document.body.classList.toggle("summary-floating", float);
    document.body.classList.toggle("window-inactive", inactive);
    document.body.classList.toggle("dark", dark);
    presentation.uiDetail?.cancelScroll();

    if (geometryChanged && beforeRect) {
      glideShellTransition(beforeRect, sidebarChanged, { viewChanged, afterGeom: nextGeom });
    } else if (viewChanged || mediaChanged) {
      cancelShellTransition();
    }
  }, [integrated, collapsed, dock, float, inactive, dark, view, effectiveReading, compact, wide, narrow]);
  useEffect(() => { setFloating(false); }, [wide]);
  const collapseSidebarRef = useRef(() => {});
  collapseSidebarRef.current = () => {
    if (autoRail) setPeek(false);
    else { remember("agentusage.sidebar.v1", "collapsed"); setCollapsed(true); }
  };
  useEffect(() => attachSidebarResize({
    onCollapse: () => collapseSidebarRef.current(),
    onDragEnd: () => flushShellDeferred(),
  }), []);
  useEffect(() => {
    window.uiShell = Object.freeze({
      summaryAttention(count: number, label: string) { setAttention(previous => previous.count === count && previous.label === label ? previous : { count, label }); },
      reading(open: boolean) { setReading(open); setPeek(false); },
    });
    return () => { delete window.uiShell; };
  }, []);
  const handlersRef = useRef({ travel, navigate, toggleSummary, toggleSidebar, float });
  handlersRef.current = { travel, navigate, toggleSummary, toggleSidebar, float };
  useEffect(() => {
    const keyboard = (event: KeyboardEvent) => {
      if (presentation.uiKeyboard.guard(event)) return;
      const h = handlersRef.current;
      if (event.altKey && !event.ctrlKey && !event.metaKey && ["ArrowLeft", "ArrowRight"].includes(event.key)) { event.preventDefault(); h.travel(event.key === "ArrowLeft" ? -1 : 1); }
      if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && !presentation.uiKeyboard.editable(event.target)) {
        const n = Number(event.key); if (n >= 1 && n <= views.length) { event.preventDefault(); h.navigate(views[n - 1]); }
      }
      if (event.ctrlKey && event.shiftKey && !event.altKey && !event.metaKey && event.key.toLowerCase() === "b") { event.preventDefault(); h.toggleSummary(); }
      if (event.key === "Escape" && h.float && !document.querySelector('dialog[open], [data-ui-portal] [role="dialog"]')) { setFloating(false); document.getElementById("windowSummary")?.focus(); }
    };
    const outside = (event: PointerEvent) => {
      const target = event.target as Element;
      if (handlersRef.current.float && !target.closest('#summaryPanel, #windowSummary, .right-rail, [data-ui-portal]')) setFloating(false);
    };
    window.addEventListener("keydown", keyboard); document.addEventListener("pointerdown", outside);
    return () => { window.removeEventListener("keydown", keyboard); document.removeEventListener("pointerdown", outside); };
  }, []);
  useEffect(() => {
    const bridge = window.windowBridge; if (!bridge || !ready) return;
    const command = (action: string) => {
      if (presentation.uiKeyboard.isComposing()) return;
      const h = handlersRef.current;
      if (action === "back") h.travel(-1); if (action === "forward") h.travel(1); if (action === "sidebar") h.toggleSidebar(); if (action === "summary") h.toggleSummary();
      if (action === "theme") window.settingsHost?.theme.set(document.body.classList.contains("dark") ? "light" : "dark");
      if (action === "settings" || action === "show-settings") h.navigate("settings");
      if (action === "show-quota" || action === "show-connect" || action === "show-overview") h.navigate("quota");
      if (action === "show-connect") window.dispatchEvent(new Event("first-run-guide"));
      if (action === "show-usage") { appShell.setStatsTab("usage"); h.navigate("stats"); }
      if (action === "show-cost") { appShell.setStatsTab("cost"); h.navigate("stats"); }
      if (action === "show-sessions") h.navigate("sessions");
      if (action === "show-projects") h.navigate("projects");
      if (action.startsWith("motion-")) presentation.uiMotion.setPreference(action.slice(7));
      if (action.startsWith("theme-")) window.settingsHost?.theme.set(action.slice(6) as "system" | "light" | "dark");
      if (action === "export") { appShell.setStatsTab("usage"); h.navigate("stats"); window.settingsUi?.openExport(); }
      if (action === "refresh") {
        const current = appShell.get().view;
        if (current === "quota") { void window.quotaUi?.refreshAll(); return; }
        if (current === "sources") { void window.sourcesHost?.load(true); return; }
        if (current === "sessions") { void window.usageHost?.refresh(); void window.sessionsHost?.load(); return; }
        if (current === "settings") h.navigate("stats");
        void window.usageHost?.refresh();
      }
    };
    const stopCommand = bridge.onCommand(command), stopState = bridge.onState(state => setInactive(!state.focused));
    let alive = true; void bridge.state().then(state => { if (alive) setInactive(!state.focused); }).catch(() => {});
    return () => { alive = false; stopCommand(); stopState(); };
  }, [ready]);
  useEffect(() => { if (integrated) void window.windowBridge?.theme(dark ? "dark" : "light").catch(() => {}); }, [integrated, dark]);
  return { integrated, collapsed, narrow, wide, reading: effectiveReading, summaryOffered, dock, float, inactive, attention, historyIndex, historyLength, navigate, travel, toggleSidebar, toggleSummary, setSummaryOpen };
}
declare global { interface Window { uiShell?: { summaryAttention(count: number, label: string): void; reading(open: boolean): void } } }

/** The collection state the title bar's status reads; shares the visibility-aware 30s age clock. */
export function useCollection(ready: boolean) {
  const [revision, update] = useState(0);
  useEffect(() => {
    if (!ready) return;
    const changed = () => update(value => value + 1);
    window.addEventListener("usage-collection", changed);
    const stopAge = subscribeAgeTick(changed);
    return () => {
      window.removeEventListener("usage-collection", changed);
      stopAge();
    };
  }, [ready]);
  void revision;
  return ready && window.usageBridge ? presentation.usageData?.collection() : null;
}
export function ago(value: string) {
  const minutes = Math.floor((Date.now() - Date.parse(value)) / 60000);
  return !Number.isFinite(minutes) ? "" : minutes < 1 ? "刚刚" : minutes < 60 ? minutes + " 分钟前" : minutes < 1440 ? Math.floor(minutes / 60) + " 小时前" : new Date(value).toLocaleDateString(undefined, { month: "numeric", day: "numeric" });
}
