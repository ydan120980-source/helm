import { useEffect, useMemo, useSyncExternalStore } from "react";
import { IconChevronDown, IconExternalLink } from "@tabler/icons-react";
import { Button, IconButton, Menu } from "./controls";

export interface OpenWithAppItem {
  id: string;
  label: string;
  category: "ide" | "editor" | "tool" | "system";
  supportsFile: boolean;
  supportsDir: boolean;
  supportsLine: boolean;
}

const PREF_KEY = "helm.openWith.preferred.v1";

const FALLBACK_APPS: OpenWithAppItem[] = [
  { id: "explorer", label: "资源管理器", category: "system", supportsFile: true, supportsDir: true, supportsLine: false },
  { id: "system", label: "系统默认程序", category: "system", supportsFile: true, supportsDir: true, supportsLine: false },
];

type StoreState = {
  apps: OpenWithAppItem[];
  loaded: boolean;
  loading: boolean;
  preferredId: string | null;
};

function readSavedPref(): string | null {
  try {
    const raw = localStorage.getItem(PREF_KEY);
    return raw && raw.trim() ? raw.trim() : null;
  } catch {
    return null;
  }
}

let state: StoreState = {
  apps: FALLBACK_APPS,
  loaded: false,
  loading: false,
  preferredId: readSavedPref(),
};

const listeners = new Set<() => void>();
function emit() {
  for (const fn of listeners) fn();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function getSnapshot(): StoreState {
  return state;
}

function ensureLoaded() {
  if (state.loaded || state.loading) return;
  const bridge = (window as unknown as { projectBridge?: { openWithApps?: () => Promise<{ ok: boolean; apps: OpenWithAppItem[] }> } }).projectBridge;
  if (!bridge?.openWithApps) {
    state = { ...state, loaded: true };
    emit();
    return;
  }
  state = { ...state, loading: true };
  void bridge.openWithApps().then(
    reply => {
      const apps = reply?.ok && Array.isArray(reply.apps) && reply.apps.length ? reply.apps : FALLBACK_APPS;
      state = { ...state, apps, loaded: true, loading: false };
      emit();
    },
    () => {
      state = { ...state, loaded: true, loading: false };
      emit();
    },
  );
}

export function setPreferredOpenWithApp(id: string) {
  if (!id || state.preferredId === id) return;
  state = { ...state, preferredId: id };
  try { localStorage.setItem(PREF_KEY, id); } catch { /* ignore */ }
  emit();
}

export function useOpenWithApps(targetKind: "file" | "dir" = "file") {
  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(() => { ensureLoaded(); }, []);

  const apps = useMemo(
    () => snap.apps.filter(app => (targetKind === "dir" ? app.supportsDir : app.supportsFile)),
    [snap.apps, targetKind],
  );

  const primary = useMemo(() => {
    if (!apps.length) return FALLBACK_APPS[0];
    if (snap.preferredId) {
      const saved = apps.find(a => a.id === snap.preferredId);
      if (saved) return saved;
    }
    return apps.find(a => a.category === "ide")
      ?? apps.find(a => a.category === "editor")
      ?? apps[0];
  }, [apps, snap.preferredId]);

  return {
    apps,
    primary,
    setPreferred: setPreferredOpenWithApp,
  };
}

/** Unified "Open With" launcher: either a split button (one-click primary editor + menu) or a compact icon menu. */
export function OpenWithMenu({
  targetKind = "file",
  onOpen,
  disabled = false,
  iconOnly = false,
  label,
  title,
}: {
  targetKind?: "file" | "dir";
  onOpen: (appId: string) => void | Promise<void>;
  disabled?: boolean;
  iconOnly?: boolean;
  label?: string;
  title?: string;
}) {
  const { apps, primary, setPreferred } = useOpenWithApps(targetKind);
  const triggerOpen = (appId: string) => {
    if (disabled) return;
    if (appId !== "explorer" && appId !== "system") {
      setPreferred(appId);
    }
    void onOpen(appId);
  };

  const menuItems = useMemo(
    () => apps.map(app => ({
      label: app.id === primary.id ? `${app.label}（默认）` : app.label,
      onSelect: () => triggerOpen(app.id),
    })),
    [apps, primary.id, disabled, onOpen],
  );

  if (iconOnly) {
    return (
      <span data-open-with="icon">
        <Menu
          trigger={
            <IconButton
              icon={IconExternalLink}
              size="compact"
              label={title ?? "打开方式"}
              disabled={disabled}
              onClick={() => {}}
            />
          }
          items={menuItems}
        />
      </span>
    );
  }

  return (
    <span className="ff-open-with-split" data-open-with="split">
      <Button
        variant="ghost"
        size="compact"
        leadingIcon={IconExternalLink}
        disabled={disabled}
        aria-label={title ?? `在 ${label ?? primary.label} 中打开`}
        onClick={() => triggerOpen(primary.id)}
      >
        <span className="ff-open-with-label">{label ?? primary.label}</span>
      </Button>
      <Menu
        trigger={
          <IconButton
            icon={IconChevronDown}
            size="compact"
            label="选择其他打开方式"
            disabled={disabled}
            onClick={() => {}}
          />
        }
        items={menuItems}
      />
    </span>
  );
}
