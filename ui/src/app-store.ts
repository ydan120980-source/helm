import { useSyncExternalStore } from "react";
import type { Profile } from "./data/settings-host";
import type { ViewName } from "./data/types";

export const views = ["quota", "stats", "projects", "sessions", "sources", "settings"] as const;
export const viewNames = { quota: "概览", stats: "统计", projects: "项目", sessions: "会话", sources: "Agent 管理", settings: "设置" };
export type StatsTab = "usage" | "cost" | "logs";
const STATS_TAB_KEY = "agentusage.statsTab.v1";
function readStatsTab(): StatsTab {
  try {
    const saved = localStorage.getItem(STATS_TAB_KEY);
    return saved === "cost" || saved === "logs" ? saved : "usage";
  } catch { return "usage"; }
}
export interface Notice { text: string; hidden: boolean; title?: string; attention?: boolean; role?: "status" | "alert" }
interface ShellSnapshot {
  ready: boolean; view: ViewName; statsTab: StatsTab; dark: boolean; toast: string;
  visit: { readonly restoreTop: number };
  profile: Profile; historyStart: string; updated: string; collectionState: string;
  notice: Notice; badges: Record<string, { count: number; title: string }>;
}
let snapshot: ShellSnapshot = {
  ready: false, view: "stats", statsTab: readStatsTab(), dark: false, toast: "",
  visit: { restoreTop: 0 },
  profile: { name: "本机用户", bio: "", tone: "indigo", photo: null },
  historyStart: "", updated: "", collectionState: "",
  notice: { text: "界面预览", hidden: true }, badges: {},
};
const listeners = new Set<() => void>();
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
const read = () => snapshot;
export function patchShell(patch: Partial<ShellSnapshot>) {
  if (Object.entries(patch).every(([key, value]) => snapshot[key as keyof ShellSnapshot] === value)) return;
  snapshot = { ...snapshot, ...patch };
  for (const listener of listeners) listener();
}
export function useShell() { return useSyncExternalStore(subscribe, read); }
export function useShellSelector<T>(select: (state: ShellSnapshot) => T): T {
  return useSyncExternalStore(subscribe, () => select(snapshot));
}
export function showShellView(view: ViewName, restoreTop = 0) {
  if (snapshot.view !== view) patchShell({ view, visit: { restoreTop } });
}
let toastTimer: ReturnType<typeof setTimeout> | undefined;
let route: (name: ViewName) => void = showShellView;
export function ownNavigation(navigate: typeof route) { route = navigate; return () => { route = showShellView; }; }
export const appShell = Object.freeze({
  get: read, subscribe,
  start() { patchShell({ ready: true }); },
  setStatsTab(tab: StatsTab) {
    if (tab !== "usage" && tab !== "cost" && tab !== "logs") return;
    try { localStorage.setItem(STATS_TAB_KEY, tab); } catch { /* Session only. */ }
    if (snapshot.statsTab !== tab) {
      (window as unknown as { uiDetail?: { cancelScroll(): void } }).uiDetail?.cancelScroll();
      window.dispatchEvent(new Event("ui-view-leave"));
      patchShell({ statsTab: tab, visit: Object.freeze({ restoreTop: 0 }) });
      requestAnimationFrame(() => (window as unknown as { uiMotion?: { indicators(): void } }).uiMotion?.indicators());
    }
    window.dispatchEvent(new CustomEvent("stats-tab-change", { detail: tab }));
  },
  navigate(name: string) {
    if (name === "usage") { appShell.setStatsTab("usage"); name = "stats"; }
    else if (name === "cost") { appShell.setStatsTab("cost"); name = "stats"; }
    else if (name === "logs") { appShell.setStatsTab("logs"); name = "stats"; }
    else if (name === "workbench") name = "projects";
    if (views.includes(name as typeof views[number])) route(name as ViewName);
  },
  theme(dark: boolean) { patchShell({ dark }); document.body.classList.toggle("dark", dark); },
  profile(profile: Profile) { patchShell({ profile }); },
  facts(historyStart: string, updated: string) { patchShell({ historyStart, updated }); },
  collectionState(collectionState: string) { patchShell({ collectionState }); },
  notice(notice: Notice) { if (JSON.stringify(snapshot.notice) !== JSON.stringify(notice)) patchShell({ notice }); },
  badge(name: string, count: number, title: string) {
    const previous = snapshot.badges[name];
    if (previous?.count !== count || previous.title !== title) patchShell({ badges: { ...snapshot.badges, [name]: { count, title } } });
  },
  toast(message: string) {
    clearTimeout(toastTimer); patchShell({ toast: message });
    if (message) toastTimer = setTimeout(() => patchShell({ toast: "" }), 4500);
  },
  dismissToast() {
    clearTimeout(toastTimer);
    if (snapshot.toast) patchShell({ toast: "" });
  },
});
declare global { interface Window { appShell: typeof appShell } }
window.appShell = appShell;
