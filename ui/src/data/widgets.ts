import { useSyncExternalStore } from "react";

// The widget sidebar's saved layouts (design/desktop-reference/widget-layout-model.js). The model is
// pure; this store keeps the one parsed state for the window, writes it to local storage and tells
// every reader (the sidebar, the title bar readout, settings) through widget-layout-change.
export type WidgetType = "quota.windows" | "quota.wallets" | "quota.next" | "quota.upcoming" | "quota.status" |
  "projects.board" | "projects.governance" | "projects.github" | "projects.storage" |
  "perf.rate" |
  "cost.month" | "cost.daily" | "cost.where" | "cost.budgets" |
  "usage.today" | "usage.models" | "usage.heatmap" | "usage.week" | "usage.live" |
  "sessions.recent" | "sessions.window" |
  "agents.graph" | "agents.health";
export type WidgetSize = "s" | "m" | "l";
export type WidgetColor = "agent" | "mono" | "ink";
export type WidgetBackground = "plain" | "soft" | "tint" | "inv";
export type WidgetCategory = "quota" | "projects" | "perf" | "cost" | "usage" | "sessions" | "agents";
export interface WidgetConfig { key: string; type: WidgetType; size: WidgetSize; color: WidgetColor; background: WidgetBackground; agent: string; period: string | null; readout: boolean }
export interface WidgetLayout { id: string; name: string; widgets: WidgetConfig[] }
export interface WidgetState { active: string; layouts: WidgetLayout[] }
export interface WidgetTypeInfo { category: WidgetCategory; name: string; periods: string[]; readout?: boolean; agentScope?: boolean }
export interface WidgetPreset { id: string; name: string; description: string; widgets: [WidgetType, WidgetSize][] }
export interface WidgetLayoutModel {
  KEY: string; SIZES: WidgetSize[]; COLORS: WidgetColor[]; BACKGROUNDS: WidgetBackground[]; CATEGORIES: [WidgetCategory, string][];
  TYPES: Record<WidgetType, WidgetTypeInfo>; PRESETS?: readonly WidgetPreset[]; MAX_LAYOUTS: number; MAX_WIDGETS: number; NAME_MAX: number;
  defaults(): WidgetState; parse(raw: string | null): WidgetState; serialize(state: WidgetState): string; activeLayout(state: WidgetState): WidgetLayout;
  add(state: WidgetState, type: WidgetType): WidgetState; remove(state: WidgetState, key: string): WidgetState; reorder(state: WidgetState, keys: string[]): WidgetState;
  move(state: WidgetState, key: string, step: number): WidgetState; update(state: WidgetState, key: string, patch: Partial<Omit<WidgetConfig, "key" | "type">>): WidgetState;
  readout(state: WidgetState): WidgetConfig | null; addLayout(state: WidgetState, name: string): WidgetState; renameLayout(state: WidgetState, id: string, name: string): WidgetState;
  removeLayout(state: WidgetState, id: string): WidgetState; activate(state: WidgetState, id: string): WidgetState; reset(state: WidgetState): WidgetState;
  applyPreset?(state: WidgetState, presetId: string): WidgetState;
}
declare global { interface Window { widgetLayoutModel: WidgetLayoutModel } }

export const widgetModel = () => window.widgetLayoutModel;
const EVENT = "widget-layout-change";
let state: WidgetState | null = null;
function read(): WidgetState {
  if (state) return state;
  let raw: string | null = null;
  try { raw = localStorage.getItem(widgetModel().KEY); } catch { /* Storage unavailable: the default for this session. */ }
  state = widgetModel().parse(raw);
  return state;
}
function subscribe(listener: () => void) {
  window.addEventListener(EVENT, listener);
  return () => window.removeEventListener(EVENT, listener);
}
/** Applies one model operation, saves the result and tells every reader. A failed save keeps the change for this session. */
export function changeWidgets(change: (model: WidgetLayoutModel, current: WidgetState) => WidgetState) {
  const next = change(widgetModel(), read());
  if (next === state) return;
  state = next;
  try { localStorage.setItem(widgetModel().KEY, widgetModel().serialize(next)); } catch { /* Kept for this session. */ }
  window.dispatchEvent(new Event(EVENT));
}
/** Hydrates widget state from an external persistence source (e.g. Rust DesktopShell) without echoing a redundant save. */
export function hydrateWidgets(saved: WidgetState) {
  const model = widgetModel();
  const next = model.parse(model.serialize(saved));
  state = next;
  try { localStorage.setItem(model.KEY, model.serialize(next)); } catch { /* Kept for this session. */ }
  window.dispatchEvent(new CustomEvent(EVENT, { detail: { hydrated: true } }));
}
export function useWidgetState(): WidgetState { return useSyncExternalStore(subscribe, read); }
