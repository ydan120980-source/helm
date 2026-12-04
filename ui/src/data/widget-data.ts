import { useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import type { SourceStatus, UsageRow } from "./types";
import { getAgeTick, subscribeAgeTick } from "./age-tick";
import { useQuotaHost } from "./quota-host";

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

/** The quota host and its grid, sharing one visibility-aware 30s timer. */
export function useWidgetQuota() {
  const host = useQuotaHost(), tick = useSyncExternalStore(subscribeAgeTick, getAgeTick), version = host.gridVersion();
  const grid = useMemo(() => host.model.gridView(), [host, version, tick]);
  return { host, grid };
}
