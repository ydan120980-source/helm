import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { SourceStatus, UsageRow } from "./types";
import { getAgeTick, subscribeAgeTick } from "./age-tick";
import { useQuotaHost } from "./quota-host";
import { getProjectBridge, projectNavigation, useProjectSelection, type ActionBoardSnapshot, type StorageScanResult } from "./project-host";
import type { ProjectGovernanceState } from "./governance-host";
import { useGithub } from "./github-host";
import type { InsightsHost } from "./insights-host";
import type { SourcesHost } from "./sources-host";

export { getAgeTick, subscribeAgeTick };

// What the widgets read: saved facts the legacy renderer already holds (preview.js usageData,
// sessions-ui.js sessionsUi, quota-host.js quotaHost). Reading never collects, queries a provider or
// writes; each hook re-renders on the renderer's own change event.
interface UsageReader {
  rows(): UsageRow[]; hourly(): UsageRow[]; today(): string | null; sources(): SourceStatus[] | null;
  collection(): { error: string | null; collecting: boolean; checkedAt: string | null; enabled: boolean };
}
export interface SessionDay extends Pick<UsageRow, "date" | "totalTokens" | "inputUncached" | "output" | "cacheRead" | "cacheWrite" | "estimatedCostUsd" | "estimatedCostUpperUsd" | "pricedTokens"> { }
export interface SessionEntry { key: string; agent: string; models: string[]; start: string; end: string; project: string; cwd: string; days: SessionDay[] }
const usage = () => (window as unknown as { usageData?: UsageReader }).usageData;

let usageVersion = 0, sessionVersion = 0;
const noopSubscribe = () => () => {};
function on(names: string[], bump: () => void) {
  const listeners = new Set<() => void>();
  let wired = false;
  const changed = () => { bump(); for (const listener of listeners) listener(); };
  const ensureWired = () => {
    if (wired) return;
    wired = true;
    for (const name of names) window.addEventListener(name, changed);
  };
  return {
    ensureWired,
    subscribe(listener: () => void) {
      ensureWired();
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
  };
}
const usageBus = on(["usage-data-change", "usage-collection"], () => { usageVersion++; });
const sessionBus = on(["sessions-change"], () => { sessionVersion++; });

/** Daily and hourly rows, today and the collection state; null until the renderer has data. */
export function useUsage(active = true) {
  usageBus.ensureWired();
  const frozen = useRef<number | null>(null);
  const version = useSyncExternalStore(
    active ? usageBus.subscribe : noopSubscribe,
    () => {
      if (active) {
        frozen.current = usageVersion;
        return usageVersion;
      }
      return frozen.current ?? (frozen.current = usageVersion);
    },
  );
  return useMemo(() => {
    const reader = usage();
    if (!reader) return null;
    return { rows: reader.rows(), hourly: reader.hourly(), today: reader.today(), sources: reader.sources(), collection: reader.collection(), version };
  }, [version]);
}

/** The saved session list; the first reader asks the sessions page to load it once. */
export function useSessions(active = true) {
  sessionBus.ensureWired();
  const frozen = useRef<number | null>(null);
  const version = useSyncExternalStore(
    active ? sessionBus.subscribe : noopSubscribe,
    () => {
      if (active) {
        frozen.current = sessionVersion;
        return sessionVersion;
      }
      return frozen.current ?? (frozen.current = sessionVersion);
    },
  );
  useEffect(() => { if (active) window.sessionsHost?.wantRecent(); }, [active, version]);
  return useMemo(() => window.sessionsHost?.recent() ?? null, [version]);
}

/** The quota host and its grid, sharing one visibility-aware 30s timer (paused when inactive). */
export function useWidgetQuota(active = true) {
  const host = useQuotaHost(active);
  const frozenTick = useRef<number | null>(null);
  const tick = useSyncExternalStore(
    active ? subscribeAgeTick : noopSubscribe,
    () => {
      if (active) {
        const next = getAgeTick();
        frozenTick.current = next;
        return next;
      }
      return frozenTick.current ?? (frozenTick.current = getAgeTick());
    },
  );
  const version = host.gridVersion();
  const grid = useMemo(() => host.model.gridView(), [host, version, tick]);
  return { host, grid };
}

// Shared module-level async caches with TTL + in-flight deduplication so gallery previews never fan out duplicate IPC calls.
interface CachedBox<T> { value: T | null; loading: boolean; error: string | null; updatedAt: number; errorAt: number; seq: number; promise: Promise<void> | null; listeners: Set<() => void> }
const ERROR_RETRY_BACKOFF_MS = 5_000;
function makeCache<T>(): CachedBox<T> {
  return { value: null, loading: false, error: null, updatedAt: 0, errorAt: 0, seq: 0, promise: null, listeners: new Set() };
}
function notifyCache<T>(box: CachedBox<T>) { for (const fn of box.listeners) fn(); }
function isCacheFresh<T>(box: CachedBox<T>, ttlMs: number): boolean {
  const now = Date.now();
  if (box.updatedAt > 0 && now - box.updatedAt < ttlMs) return true;
  if (box.errorAt > 0 && now - box.errorAt < ERROR_RETRY_BACKOFF_MS) return true;
  return false;
}

const boardCache = makeCache<ActionBoardSnapshot>();
const storageCache = makeCache<StorageScanResult>();
const govCaches = new Map<string, CachedBox<ProjectGovernanceState>>();
function getGovCache(projectId: string): CachedBox<ProjectGovernanceState> {
  let box = govCaches.get(projectId);
  if (!box) {
    box = makeCache<ProjectGovernanceState>();
    govCaches.set(projectId, box);
  }
  return box;
}

/** Projects list + Action Board snapshot (cached 30s, never blocks Overview render). */
export function useWidgetBoard(active = true) {
  const selection = useProjectSelection();
  const [, bump] = useState(0);
  useEffect(() => {
    if (!active) return;
    const fn = () => bump(n => n + 1);
    boardCache.listeners.add(fn);
    return () => { boardCache.listeners.delete(fn); };
  }, [active]);
  useEffect(() => {
    if (!active) return;
    const bridge = getProjectBridge();
    if (!bridge) return;
    void projectNavigation.ensureList(45_000);
    if (!bridge.boardSnapshot || boardCache.promise || isCacheFresh(boardCache, 30_000)) return;
    const reqSeq = ++boardCache.seq;
    boardCache.loading = true;
    notifyCache(boardCache);
    boardCache.promise = bridge.boardSnapshot(null)
      .then(reply => {
        if (boardCache.seq !== reqSeq) return;
        if (reply.ok) { boardCache.value = reply; boardCache.error = null; boardCache.updatedAt = Date.now(); boardCache.errorAt = 0; }
        else { boardCache.error = reply.error; boardCache.errorAt = Date.now(); }
      })
      .catch(() => {
        if (boardCache.seq !== reqSeq) return;
        boardCache.error = "BOARD_UNAVAILABLE";
        boardCache.errorAt = Date.now();
      })
      .finally(() => {
        if (boardCache.seq === reqSeq) {
          boardCache.loading = false;
          boardCache.promise = null;
          notifyCache(boardCache);
        }
      });
  }, [active, selection.projects.length]);
  return {
    projects: selection.projects,
    selectedId: selection.selectedId,
    board: boardCache.value,
    loading: selection.loading || (boardCache.loading && !boardCache.value),
    error: boardCache.error,
    available: Boolean(getProjectBridge()),
  };
}

/** Selected project's governance state (read-only cached state per project; never drops project switches). */
export function useWidgetGovernance(active = true) {
  const { projects, selectedId, board } = useWidgetBoard(active);
  const projectId = selectedId ?? projects[0]?.id ?? null;
  const [, bump] = useState(0);
  useEffect(() => {
    if (!active || !projectId) return;
    const box = getGovCache(projectId);
    const fn = () => bump(n => n + 1);
    box.listeners.add(fn);
    return () => { box.listeners.delete(fn); };
  }, [active, projectId]);
  useEffect(() => {
    if (!active || !projectId) return;
    const bridge = getProjectBridge();
    if (!bridge?.governanceState) return;
    const box = getGovCache(projectId);
    if (box.promise || isCacheFresh(box, 45_000)) return;
    const reqSeq = ++box.seq;
    box.loading = true;
    notifyCache(box);
    box.promise = bridge.governanceState(projectId, null)
      .then(reply => {
        if (box.seq !== reqSeq) return;
        if (reply.ok) { box.value = reply.state; box.error = null; box.updatedAt = Date.now(); box.errorAt = 0; }
        else { box.error = reply.error; box.errorAt = Date.now(); }
      })
      .catch(() => {
        if (box.seq !== reqSeq) return;
        box.error = "GOVERNANCE_UNAVAILABLE";
        box.errorAt = Date.now();
      })
      .finally(() => {
        if (box.seq === reqSeq) {
          box.loading = false;
          box.promise = null;
          notifyCache(box);
        }
      });
  }, [active, projectId]);
  const box = projectId ? getGovCache(projectId) : null;
  return {
    project: projects.find(p => p.id === projectId) ?? null,
    governance: box?.value ?? null,
    board,
    loading: Boolean(box?.loading && !box.value),
    error: box?.error ?? null,
  };
}

/** Cross-project build artifact & cache storage summary (cached 120s). */
export function useWidgetStorage(active = true) {
  const [, bump] = useState(0);
  useEffect(() => {
    if (!active) return;
    const fn = () => bump(n => n + 1);
    storageCache.listeners.add(fn);
    return () => { storageCache.listeners.delete(fn); };
  }, [active]);
  useEffect(() => {
    if (!active) return;
    const bridge = getProjectBridge();
    if (!bridge?.storageInspect) return;
    if (storageCache.promise || isCacheFresh(storageCache, 120_000)) return;
    const reqSeq = ++storageCache.seq;
    storageCache.loading = true;
    notifyCache(storageCache);
    storageCache.promise = bridge.storageInspect({ scope: "all" })
      .then(reply => {
        if (storageCache.seq !== reqSeq) return;
        if (reply.ok) { storageCache.value = reply.storage; storageCache.error = null; storageCache.updatedAt = Date.now(); storageCache.errorAt = 0; }
        else { storageCache.error = reply.error; storageCache.errorAt = Date.now(); }
      })
      .catch(() => {
        if (storageCache.seq !== reqSeq) return;
        storageCache.error = "STORAGE_UNAVAILABLE";
        storageCache.errorAt = Date.now();
      })
      .finally(() => {
        if (storageCache.seq === reqSeq) {
          storageCache.loading = false;
          storageCache.promise = null;
          notifyCache(storageCache);
        }
      });
  }, [active]);
  return {
    report: storageCache.value,
    loading: storageCache.loading && !storageCache.value,
    error: storageCache.error,
    available: Boolean(getProjectBridge()?.storageInspect),
  };
}

export function useWidgetGithub() {
  return useGithub();
}

const insightsBus = on(["insights-change"], () => {});
const sourcesBus = on(["sources-host-change", "installer-change", "connections-change", "insights-change", "source-catalog"], () => {});

export function useWidgetInsights(active = true): { host: InsightsHost | null; version: number } {
  insightsBus.ensureWired();
  const frozen = useRef<number>(0);
  const version = useSyncExternalStore(
    active ? insightsBus.subscribe : noopSubscribe,
    () => {
      if (!active) return frozen.current;
      const v = typeof window !== "undefined" && window.insightsHost ? window.insightsHost.version() : 0;
      frozen.current = v;
      return v;
    },
  );
  const host = typeof window !== "undefined" ? (window.insightsHost ?? null) : null;
  useEffect(() => {
    if (active && host?.available && !host.get().view && !host.get().busy) {
      void host.projects.load(false).catch(() => {});
    }
  }, [active, host]);
  return { host, version };
}

export function useWidgetSources(active = true): { host: SourcesHost | null; version: number } {
  sourcesBus.ensureWired();
  const [version, bump] = useState(0);
  useEffect(() => {
    if (!active) return;
    return sourcesBus.subscribe(() => bump(n => n + 1));
  }, [active]);
  const host = typeof window !== "undefined" ? (window.sourcesHost ?? null) : null;
  useEffect(() => {
    if (!active || !host?.available) return;
    if (!host.installers().snapshot && !host.installers().pending) {
      void host.loadInstallers().catch(() => {});
    }
  }, [active, host]);
  return { host, version };
}
