import { useSyncExternalStore } from "react";
import { appShell } from "../app-store";
import { subscribeBodyClass } from "../kit/body-class";
import type { ViewName } from "./types";

export function useViewActive(view: ViewName): boolean {
  return useSyncExternalStore(appShell.subscribe, () => appShell.get().view === view);
}
/** Whether the shell docks the page's summary column (window-shell.js, UI-LAYOUT-SPEC-20261027.md). */
export function useSummaryDocked(): boolean {
  return useSyncExternalStore(subscribeBodyClass, () => document.body.classList.contains("summary-docked"));
}
export function useDarkTheme(): boolean {
  return useSyncExternalStore(subscribeBodyClass, () => document.body.classList.contains("dark"));
}
/** The view the legacy shell shows now, read once (not a subscription). */
export function currentView(): ViewName | null { return (document.getElementById("main")?.dataset.currentView as ViewName | undefined) ?? null; }
