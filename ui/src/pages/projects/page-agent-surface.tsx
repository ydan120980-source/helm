import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";
import {
  getProjectBridge,
  projectNavigation,
  showView,
  type SurfacePageId,
  type WorkspaceItem,
} from "@ui/data";
import { AgentSurfaceSlot, filterWorkspaceItems } from "./agent-surface-slot";

interface StoreSnapshot {
  items: WorkspaceItem[];
  loaded: boolean;
}

const EMPTY_ITEMS: WorkspaceItem[] = [];
let snapshot: StoreSnapshot = { items: EMPTY_ITEMS, loaded: false };
let inflight: Promise<void> | null = null;
const listeners = new Set<() => void>();

function emit() {
  for (const fn of listeners) fn();
}

export function notifyGlobalMeshSurfaceChanged(origin = "external") {
  void refreshGlobalWorkspaceItems(true);
  if (typeof window !== "undefined") {
    window.dispatchEvent(
      new CustomEvent("helm-mesh-changed", { detail: { origin, globalRefreshed: true } }),
    );
  }
}

export async function refreshGlobalWorkspaceItems(force = false): Promise<void> {
  const bridge = getProjectBridge();
  if (!bridge?.meshWorkspaceList) return;
  if (inflight && !force) return inflight;
  const task = bridge
    .meshWorkspaceList({ includeClosed: false })
    .then(res => {
      if (res.ok) {
        snapshot = { items: res.items ?? [], loaded: true };
        emit();
      }
    })
    .catch(() => {})
    .finally(() => {
      if (inflight === task) inflight = null;
    });
  inflight = task;
  return task;
}

let eventHooked = false;
let lastGlobalRevision: string | null = null;
function ensureEventHook() {
  if (eventHooked || typeof window === "undefined") return;
  eventHooked = true;
  window.addEventListener("helm-mesh-changed", (event: Event) => {
    const detail = (event as CustomEvent<{ origin?: string; globalRefreshed?: boolean }>).detail;
    if (detail?.origin === "page-surface" || detail?.globalRefreshed) return;
    void refreshGlobalWorkspaceItems(true);
  });
  window.addEventListener("focus", () => {
    if (listeners.size === 0 || document.visibilityState !== "visible") return;
    const bridge = getProjectBridge();
    if (!bridge?.meshRevision) return;
    void bridge
      .meshRevision()
      .then(res => {
        if (!res?.ok) return;
        if (lastGlobalRevision === null || res.revision !== lastGlobalRevision) {
          lastGlobalRevision = res.revision;
          void refreshGlobalWorkspaceItems(true);
        }
      })
      .catch(() => {});
  });
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  ensureEventHook();
  if (!snapshot.loaded) {
    void refreshGlobalWorkspaceItems(false);
  }
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot() {
  return snapshot;
}

function navigateTargetPage(target: string) {
  if (target === "overview") { showView("quota"); return; }
  if (target === "stats") { showView("stats"); return; }
  if (target === "sessions") { showView("sessions"); return; }
  if (target === "sources") { showView("sources"); return; }
  if (target === "settings") { showView("settings"); return; }
  if (target === "projects.board") {
    (window as Window & { __helmPendingOpenBoard?: boolean }).__helmPendingOpenBoard = true;
    showView("projects");
    window.dispatchEvent(new Event("projects-open-board"));
    return;
  }
  if (target.startsWith("projects.")) {
    const sub = target.slice("projects.".length);
    const tab = sub === "budget" ? "sessions" : sub;
    if (
      tab === "overview" ||
      tab === "git" ||
      tab === "governance" ||
      tab === "storage" ||
      tab === "github" ||
      tab === "sessions"
    ) {
      projectNavigation.setTab(tab);
      showView("projects");
    }
  }
}

/**
 * Self-contained program-wide Agent extension slot for every page of Helm.
 * Renders zero DOM when no open Agent items target `page`.
 */
export function PageAgentSurface({
  page,
  projectId = null,
  items: providedItems,
  onChanged,
  className,
}: {
  page: SurfacePageId;
  projectId?: string | null;
  items?: WorkspaceItem[];
  onChanged?: () => Promise<void> | void;
  className?: string;
}) {
  const store = useSyncExternalStore(subscribe, getSnapshot);
  const items = providedItems ?? store.items;

  useEffect(() => {
    if (!providedItems && !store.loaded) {
      void refreshGlobalWorkspaceItems(false);
    }
  }, [providedItems, store.loaded]);

  const matching = useMemo(
    () =>
      filterWorkspaceItems(items, {
        page,
        projectId,
        showClosed: false,
        includeFallbackUnmounted: false,
      }),
    [items, page, projectId],
  );

  const handleChanged = useCallback(async () => {
    await refreshGlobalWorkspaceItems(true);
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent("helm-mesh-changed", { detail: { origin: "page-surface" } }));
    }
    await onChanged?.();
  }, [onChanged]);

  if (matching.length === 0) return null;

  return (
    <section
      className={className ?? "rounded-2xl border border-border/60 bg-card px-4 py-3"}
      data-page-agent-surface={page}
    >
      <AgentSurfaceSlot
        page={page}
        items={items}
        projectId={projectId}
        sectionTitle="Agent 协同扩展"
        onChanged={handleChanged}
        onNavigatePage={navigateTargetPage}
      />
    </section>
  );
}
