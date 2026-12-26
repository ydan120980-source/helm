import { Suspense, createElement, lazy, memo, useCallback, useEffect, useMemo, useRef, useState, type ComponentType, type ReactNode } from "react";
import { AnimatePresence, motion } from "motion/react";
import { IconBrandGithub, IconCloudUpload, IconDots, IconDownload, IconPencil, IconRefresh } from "@tabler/icons-react";
import { AgentConcentricSpinner, AgentShimmerText, applyGlobalStyleProfile, clearCodeTokenCache, clearMarkdownCache, Segmented } from "@ui/kit";
import { appShell, useShell, viewNames } from "./app-store";
import { Navigation, QuotaFilters } from "./app-navigation";
import { ago, useCollection, useShellBehavior } from "./app-shell";
import { reducedFade, sidebarPopover } from "./design/motion";
import { useKitMotion } from "./kit/motion-mode";
import { isComposing } from "./kit/ime";
import { startPricing, usePricing } from "./pages/settings/pricing/store";
import { PRODUCT_TOUR_EVENT } from "./pages/tour/trigger";
import { QuotaPage, QuotaAfter } from "./pages/quota";
import { FirstRunGuide } from "./pages/quota/guide";
import { TitleReadout } from "./pages/widgets";
import { PageSummary } from "./pages/summary";
import { githubActions, useGithub } from "./data/github-host";
import { getProjectBridge, projectNavigation, useProjectSelector } from "./data/project-host";
import { createUiFaultReporter, safeErrorString } from "./data/ui-fault-reporter";
import { updateActions, useUpdate } from "./data/update-host";
import { TitlebarUpdatePill } from "./shell-update-pill";
import {
  RightUtilityRail,
  SidebarWorkspace,
  defaultLensForView,
  type SummaryLens,
} from "./shell-extras";
import type { SourceReadStatus, SourcesState } from "./data/sources-host";
import type { ViewName } from "./data/types";

function preloadableLazy(loader: () => Promise<{ default: ComponentType }>) {
  let resolved: ComponentType | null = null;
  let pending: Promise<{ default: ComponentType }> | null = null;
  const load = () => (pending ??= loader().then(mod => { resolved = mod.default; return mod; }));
  const Lazy = lazy(load);
  const Component = memo(function PreloadableLazy() {
    return resolved ? createElement(resolved) : createElement(Lazy);
  });
  return Object.assign(Component, { preload: load });
}

const Quota = memo(QuotaPage), AfterQuota = memo(QuotaAfter), Readout = memo(TitleReadout), Summary = memo(PageSummary);
const Stats = preloadableLazy(() => import("./pages/stats").then(m => ({ default: m.StatsPage })));
const Projects = preloadableLazy(() => import("./pages/projects").then(m => ({ default: m.ProjectsPage })));
const Sessions = preloadableLazy(() => import("./pages/sessions").then(m => ({ default: m.SessionsPage })));
const Sources = preloadableLazy(() => import("./pages/sources").then(m => ({ default: m.SourcesPage })));
const Settings = preloadableLazy(() => import("./pages/settings").then(m => ({ default: m.SettingsPage })));
const QuickSwitch = preloadableLazy(() => import("./pages/sessions/quick-switch").then(m => ({ default: m.QuickSwitch })));
const PriceEditorSheet = preloadableLazy(() => import("./pages/settings/pricing/editor-sheet").then(m => ({ default: m.PriceEditorSheet })));
const QuickFixSheet = preloadableLazy(() => import("./pages/settings/pricing/quick-fix-sheet").then(m => ({ default: m.QuickFixSheet })));
const HelmProductTour = preloadableLazy(() => import("./pages/tour/helm-tour").then(m => ({ default: m.HelmProductTour })));

function drainWhenReady(queueRef: { current: (() => void)[] }, isReady: () => boolean): (() => void) | undefined {
  if (!queueRef.current.length) return undefined;
  let cancelled = false, frame = 0, attempts = 0;
  const tick = () => {
    if (cancelled) return;
    if (isReady()) {
      const queued = queueRef.current.splice(0);
      for (const run of queued) run();
      return;
    }
    if (++attempts < 180) frame = requestAnimationFrame(tick);
  };
  frame = requestAnimationFrame(tick);
  return () => { cancelled = true; cancelAnimationFrame(frame); };
}

const PricingOverlay = memo(function PricingOverlay() {
  const { editor, fixOpen } = usePricing();
  const [everOpened, setEverOpened] = useState(false);
  if ((editor.open || fixOpen) && !everOpened) setEverOpened(true);
  if (!everOpened) return null;
  return <div data-ui-root="" className="contents"><Suspense fallback={null}><PriceEditorSheet /><QuickFixSheet /></Suspense></div>;
});

const ProductTourOverlay = memo(function ProductTourOverlay() {
  const [everOpened, setEverOpened] = useState(false);
  useEffect(() => {
    const wake = () => setEverOpened(true);
    window.addEventListener(PRODUCT_TOUR_EVENT, wake);
    return () => window.removeEventListener(PRODUCT_TOUR_EVENT, wake);
  }, []);
  if (!everOpened) return null;
  return <div data-ui-root="" className="contents"><Suspense fallback={null}><HelmProductTour /></Suspense></div>;
});

const GlobalStyleSync = memo(function GlobalStyleSync() {
  useEffect(() => {
    let cancelled = false;
    const sync = () => {
      const bridge = getProjectBridge();
      if (!bridge?.meshStyleGet) return;
      void bridge.meshStyleGet().then(res => {
        if (!cancelled && res.ok && res.styleConfig) {
          applyGlobalStyleProfile(res.styleConfig.global);
        }
      }).catch(() => {});
    };
    sync();
    window.addEventListener("helm-style-changed", sync);

    // Hot-driven UI runtime fault reporter: PII-redacted, sliding-window rate-limited,
    // reentrancy-safe forwarding of uncaught JS errors and promise rejections into Helm's Health Signal Engine.
    const faultReporter = createUiFaultReporter(payload => {
      const bridge = getProjectBridge();
      if (!bridge?.meshReportUiFault) return;
      return bridge.meshReportUiFault(payload);
    });
    const onError = (ev: ErrorEvent) => {
      try {
        const loc = ev.filename ? `${ev.filename}:${ev.lineno}:${ev.colno}` : "";
        const stack = ev.error instanceof Error && ev.error.stack ? ev.error.stack : loc;
        faultReporter.report("error", ev.message || "ErrorEvent", stack || ev.message || "Uncaught UI error");
      } catch {
        /* Never rethrow from global fault hook */
      }
    };
    const onRejection = (ev: PromiseRejectionEvent) => {
      try {
        const reason = ev.reason;
        const msg = safeErrorString(reason, "Unhandled rejection");
        const stack = reason instanceof Error && reason.stack ? reason.stack : msg;
        faultReporter.report("rejection", msg, stack);
      } catch {
        /* Never rethrow from global fault hook */
      }
    };
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onRejection);
    return () => {
      cancelled = true;
      window.removeEventListener("helm-style-changed", sync);
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
    };
  }, []);
  return null;
});
function Image({ name }: { name: string }) { return <img src={"assets/ui/" + name + ".svg"} alt="" />; }

/** Quiet collection-only indicator in the titlebar. Quota connections & sync hub live inside the rightmost utility rail. */
const CollectionStatusButton = memo(function CollectionStatusButton({
  ready,
  noticeHidden,
  onOpenSources,
}: {
  ready: boolean;
  noticeHidden: boolean;
  onOpenSources: () => void;
}) {
  const collection = useCollection(ready);
  const status: ["busy" | "ok" | "paused" | "idle", string, string] | null = !collection
    ? null
    : !collection.enabled
      ? ["paused", "统计已暂停", "历史数据已保留；可在 Agent 管理或设置中恢复"]
      : collection.collecting
        ? ["busy", "正在采集…", "正在同步本机用量记录"]
        : collection.checkedAt
          ? ["ok", "已采集 · " + ago(collection.checkedAt), "上次更新于 " + new Date(collection.checkedAt).toLocaleString(undefined, { hour12: false })]
          : ["idle", "等待统计", "还没有读取到用量记录"];

  return (
    <button
      id="collectionStatus"
      type="button"
      hidden={!status || !noticeHidden}
      data-tone={status?.[0] ?? "idle"}
      aria-label={status ? "采集状态：" + status[1] : "采集状态"}
      title={status?.[2]}
      onClick={onOpenSources}
      className="titlebar-status"
    >
      {status?.[0] === "busy" ? (
        <>
          <AgentConcentricSpinner size={13} tone="accent" />
          <AgentShimmerText text={status[1]} active className="titlebar-status-text" />
        </>
      ) : (
        <>
          <i aria-hidden="true" />
          <span className="titlebar-status-text">{status?.[1] ?? ""}</span>
        </>
      )}
    </button>
  );
});

const RightUtilityRailWithCollection = memo(function RightUtilityRailWithCollection({
  ready,
  visible,
  currentView,
  summaryOffered,
  summaryOpen,
  summaryDocked,
  activeLens,
  attentionCount,
  sourcesBadge,
  onSelectLens,
  onNavigate,
  onRefresh,
  onExport,
}: {
  ready: boolean;
  visible: boolean;
  currentView: ViewName;
  summaryOffered: boolean;
  summaryOpen: boolean;
  summaryDocked: boolean;
  activeLens: SummaryLens;
  attentionCount: number;
  sourcesBadge: number;
  onSelectLens: (lens: SummaryLens, targetView: ViewName) => void;
  onNavigate: (next: ViewName) => void;
  onRefresh: () => void;
  onExport: () => void;
}) {
  const collection = useCollection(ready);
  return <RightUtilityRail
    visible={visible}
    currentView={currentView}
    summaryOffered={summaryOffered}
    summaryOpen={summaryOpen}
    summaryDocked={summaryDocked}
    activeLens={activeLens}
    attentionCount={attentionCount}
    sourcesBadge={sourcesBadge}
    collectionBusy={Boolean(collection?.collecting)}
    collectionCheckedAt={collection?.checkedAt ?? null}
    onSelectLens={onSelectLens}
    onNavigate={onNavigate}
    onRefresh={onRefresh}
    onExport={onExport}
  />;
});

const SummaryAside = memo(function SummaryAside({
  ready,
  summaryOpen,
  wide,
  summaryMounted,
  summaryView,
  summaryAnimateSwitch,
}: {
  ready: boolean;
  summaryOpen: boolean;
  wide: boolean;
  summaryMounted: boolean;
  summaryView: ViewName | SummaryLens;
  summaryAnimateSwitch: boolean;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const scrolledRef = useRef(false);
  const [scrolled, setScrolled] = useState(false);
  useEffect(() => {
    if (scrolledRef.current && scrollRef.current) {
      scrollRef.current.scrollTop = 0;
      scrolledRef.current = false;
      setScrolled(false);
    }
  }, [summaryView]);
  return <aside id="summaryPanel" className={"summary-panel" + (scrolled ? " is-scrolled" : "")} aria-label="概要" data-summary-views="quota stats sessions sources" data-open={summaryOpen ? "true" : "false"} data-summary-mode={wide ? "dock" : "float"} aria-hidden={!summaryOpen} inert={!summaryOpen}>
    <div ref={scrollRef} className="summary-panel-scroll" onScroll={event => { const next = event.currentTarget.scrollTop > 0; scrolledRef.current = next; setScrolled(prev => (prev === next ? prev : next)); }}>
      <div className="relative w-full min-w-0" data-ui-root="" data-page-root="widgets">{ready && summaryMounted ? <Summary view={summaryView} animateSwitch={summaryAnimateSwitch} /> : null}</div>
    </div>
  </aside>;
});

const SidebarAccountHub = memo(function SidebarAccountHub({
  ready,
  view,
  dark,
  integrated,
  rawProfile,
  historyStart,
  updated,
  badge,
  theme,
  onNavigate,
}: {
  ready: boolean;
  view: ViewName;
  dark: boolean;
  integrated: boolean;
  rawProfile: ReturnType<typeof useShell>["profile"];
  historyStart: string;
  updated: string;
  badge: ReactNode;
  theme: ReactNode;
  onNavigate: (next: ViewName) => void;
}) {
  const [accountMenuOpen, setAccountMenuOpen] = useState(false);
  useEffect(() => {
    setAccountMenuOpen(prev => (prev ? false : prev));
  }, [view]);
  const collection = useCollection(ready && accountMenuOpen);
  const githubState = useGithub().state;
  const github = githubState.connection, ghSync = githubState.sync;
  const bound = github.status === "connected" || github.status === "expired";
  const updateState = useUpdate().state;
  const hasCustomName = Boolean(rawProfile.name && rawProfile.name.trim() && rawProfile.name.trim() !== "本机用户");
  const profile = bound
    ? {
        ...rawProfile,
        name: hasCustomName ? rawProfile.name : (github.name || github.login || rawProfile.name),
        photo: rawProfile.photo ?? github.avatar ?? null,
      }
    : rawProfile;
  const { full, fade } = useKitMotion();
  const [pulse, setPulse] = useState<TodayPulse>(() => readTodayPulse());
  const [themePref, setThemePref] = useState<string>(() => window.settingsHost?.theme.get() ?? "system");
  const accountAnchorRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!accountMenuOpen) return;
    const syncPulse = () => setPulse(readTodayPulse());
    syncPulse();
    setThemePref(window.settingsHost?.theme.get() ?? (dark ? "dark" : "light"));
    window.addEventListener("usage-host-change", syncPulse);
    return () => window.removeEventListener("usage-host-change", syncPulse);
  }, [accountMenuOpen, dark]);
  useEffect(() => {
    if (!accountMenuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!accountAnchorRef.current?.contains(event.target as Node)) setAccountMenuOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isComposing(event)) {
        event.preventDefault();
        event.stopPropagation();
        setAccountMenuOpen(false);
        document.getElementById("profileAvatar")?.focus({ preventScroll: true });
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => { document.removeEventListener("pointerdown", onPointerDown, true); window.removeEventListener("keydown", onKeyDown, true); };
  }, [accountMenuOpen]);
  const editProfile = () => window.settingsUi?.openProfile();
  const openAccountSettings = () => { setAccountMenuOpen(false); window.settingsUi?.openSection("account"); };
  const openAboutSettings = () => { setAccountMenuOpen(false); window.settingsUi?.openSection("about"); };
  const setTheme = (next: "light" | "dark" | "system") => {
    window.settingsHost?.theme.set(next);
    setThemePref(next);
  };
  const updateHasNotice = updateState.status === "available" || updateState.status === "downloaded";
  const updateLabel = updateState.status === "downloaded"
    ? "重启并更新 " + (updateState.latest?.version ?? "")
    : updateState.status === "available"
      ? "发现新版本 " + (updateState.latest?.version ?? "")
      : updateState.status === "checking"
        ? "正在检查更新…"
        : updateState.status === "downloading"
          ? `下载更新 ${Math.round(updateState.progress?.percent ?? 0)}%`
          : updateState.status === "latest"
            ? "已是最新版本"
            : "检查应用更新";
  const sidebarSub = bound && github.login
    ? "@" + github.login + (github.status === "expired" ? " · 需重新授权" : "")
    : "本地账户";

  return <div className="top-actions" ref={accountAnchorRef}>
    <AnimatePresence>
      {accountMenuOpen ? <motion.div role="menu" aria-label="账户与快捷操作" className="sidebar-account-popover"
        initial={full ? { opacity: 0, y: 4 } : fade ? { opacity: 0 } : false}
        animate={{ opacity: 1, y: 0 }}
        exit={full ? { opacity: 0, y: 3 } : fade ? { opacity: 0 } : undefined}
        transition={full ? sidebarPopover : reducedFade}>
        <div className="sidebar-hub-header">
          <span className="profile-avatar sidebar-avatar" data-tone={profile.tone}>
            {profile.photo ? <img src={profile.photo} alt="" /> : <span>{window.profileModel?.initials(profile.name) ?? "本"}</span>}
          </span>
          <span className="sidebar-account-meta">
            <strong>{profile.name}</strong>
            <span data-warn={bound && github.status === "expired" ? "true" : undefined} title={sidebarSub}>
              {sidebarSub}
            </span>
          </span>
          <button type="button" className="sidebar-hub-link" onClick={openAccountSettings}>
            {bound ? "账号 ›" : "连接 ›"}
          </button>
        </div>
        <button type="button" className="sidebar-hub-summary" onClick={() => { setAccountMenuOpen(false); onNavigate("stats"); }}>
          <span className="sidebar-hub-metric">
            <span>今日 Token</span>
            <strong>{pulse.tokens}</strong>
          </span>
          <span className="sidebar-hub-sep" aria-hidden="true" />
          <span className="sidebar-hub-metric">
            <span>今日估算</span>
            <strong>{pulse.cost}</strong>
          </span>
        </button>
        <div className="sidebar-hub-actions">
          <button type="button" role="menuitem" className="sidebar-account-item" onClick={() => { setAccountMenuOpen(false); void window.usageHost?.refresh?.(); }}>
            <span className="sidebar-account-icon" aria-hidden="true"><IconRefresh size={15} stroke={1.75} /></span>
            <span className="sidebar-account-label">刷新数据</span>
            <span className="sidebar-account-count">{collection?.collecting ? "刷新中" : pulse.activeAgents > 0 ? pulse.activeAgents + " 活跃" : ""}</span>
          </button>
          {bound && ghSync.enabled && ghSync.repository ? (
            <button type="button" role="menuitem" className="sidebar-account-item" onClick={() => { void githubActions.syncNow(); }}>
              <span className="sidebar-account-icon" aria-hidden="true"><IconCloudUpload size={15} stroke={1.75} /></span>
              <span className="sidebar-account-label">{ghSync.status === "syncing" ? "正在同步…" : "同步到私有仓库"}</span>
              <span className="sidebar-account-count">{ghSync.status === "ok" ? "已同步" : ghSync.status === "error" ? "失败" : ""}</span>
            </button>
          ) : null}
          <button type="button" role="menuitem" className="sidebar-account-item" onClick={() => {
            setAccountMenuOpen(false);
            if (bound) {
              projectNavigation.setTab("github");
              onNavigate("projects");
            } else {
              openAccountSettings();
            }
          }}>
            <span className="sidebar-account-icon" aria-hidden="true"><IconBrandGithub size={15} stroke={1.75} /></span>
            <span className="sidebar-account-label">{bound ? "GitHub 仓库维护" : "连接 GitHub 账号"}</span>
            {bound && githubState.repoCatalog ? <span className="sidebar-account-count">{githubState.repoCatalog.length + " 仓库"}</span> : null}
          </button>
          <button type="button" role="menuitem" className="sidebar-account-item" onClick={() => {
            if (updateState.status === "downloaded") { setAccountMenuOpen(false); void updateActions.install(); }
            else if (updateState.status === "available") { openAboutSettings(); }
            else { openAboutSettings(); void updateActions.check(); }
          }}>
            <span className="sidebar-account-icon" aria-hidden="true"><IconDownload size={15} stroke={1.75} /></span>
            <span className="sidebar-account-label">{updateLabel}</span>
            {updateHasNotice ? <span className="sidebar-account-count" data-warn="true">新版本</span> : <span className="sidebar-account-shortcut">{updateState.current ?? ""}</span>}
          </button>
          <button type="button" role="menuitem" className="sidebar-account-item" onClick={() => { setAccountMenuOpen(false); editProfile(); }}>
            <span className="sidebar-account-icon" aria-hidden="true"><IconPencil size={15} stroke={1.75} /></span>
            <span className="sidebar-account-label">自定义资料</span>
          </button>
        </div>
        <div className="sidebar-account-divider" role="separator" />
        <div className="sidebar-hub-theme-wrap" data-ui-root="">
          <Segmented
            size="compact"
            value={themePref}
            onChange={next => setTheme(next as "light" | "dark" | "system")}
            aria-label="外观主题"
            items={[
              { value: "light", label: "浅色" },
              { value: "dark", label: "深色" },
              { value: "system", label: "自动" },
            ]}
          />
        </div>
      </motion.div> : null}
    </AnimatePresence>
    <div className="sidebar-profile" data-open={accountMenuOpen ? "true" : undefined} onClick={() => setAccountMenuOpen(open => !open)}>
      <button id="profileAvatar" className="profile-avatar sidebar-avatar" aria-label="账户与快捷中心" aria-expanded={accountMenuOpen} data-tone={profile.tone} onClick={event => { event.stopPropagation(); setAccountMenuOpen(open => !open); }}>
        {profile.photo ? <img src={profile.photo} alt="个人头像" /> : <span>{window.profileModel?.initials(profile.name) ?? "本"}</span>}
        {updateHasNotice ? <i className="sidebar-avatar-dot" aria-hidden="true" /> : null}
      </button>
      <div className="sidebar-identity">
        <strong id="profileName" title={profile.name}>{profile.name}</strong>
        <p id="profileBio" hidden>{profile.bio}</p>
        <p className="profile-meta" hidden>历史覆盖 <span id="historyStart">{historyStart}</span><span>·</span><span id="updated">{updated}</span></p>
      </div>
      <span className="sidebar-profile-dots" aria-hidden="true"><IconDots size={15} stroke={1.75} /></span>
      <button id="editProfile" className="icon-button profile-edit" aria-label="编辑资料" title="自定义资料" onClick={event => { event.stopPropagation(); setAccountMenuOpen(false); editProfile(); }}><Image name="pencil" /></button>
    </div>
    {!integrated ? <>{badge}{theme}</> : null}
    <span className="local-badge" hidden><Image name="shield-lock" />仅本地</span>
  </div>;
});

type TodayPulse = { tokens: string; cost: string; activeAgents: number };
function readTodayPulse(): TodayPulse {
  try {
    const view = window.usageHost?.get()?.view;
    if (!view) return { tokens: "—", cost: "—", activeAgents: 0 };
    return {
      tokens: view.today.tokens ?? "—",
      cost: view.today.price?.lower ?? "—",
      activeAgents: view.today.clients?.length ?? 0,
    };
  } catch {
    return { tokens: "—", cost: "—", activeAgents: 0 };
  }
}

function Brand() {
  return <a href="#" className="brand" aria-label="Helm">
    <span className="brand-wordmark" aria-hidden="true">
      <span className="brand-glyph-h">H</span><span className="brand-glyph-rest">elm</span>
      <span className="brand-rule" />
    </span>
  </a>;
}
/** One production root. Existing data hosts publish facts; React owns the shell
 * and directly composes the pages. data-ui-root below is a CSS scope only. */
export function App() {
  const state = useShell(), shell = useShellBehavior(state.view, state.ready, state.dark);
  const activeProjectName = useProjectSelector(sel => sel.projects.find(p => p.id === sel.selectedId)?.name ?? null);
  // Lazy-mount each top-level view on first visit (or cross-page modal proxy wake) and keep it warm
  // inside its CSS-hidden <section> so menu switches never tear down DOM, flash empty frames, or replay charts.
  // Idle LRU eviction (45s) and hidden-window parking (15s) reclaim DOM/heap memory for inactive heavy views
  // while keeping the active view, home (quota), open session reader, and most recent background view warm.
  const [visitedViews, setVisitedViews] = useState<Partial<Record<ViewName, boolean>>>(() => (state.ready ? { [state.view]: true } : {}));
  const lastVisitedAtRef = useRef<Partial<Record<ViewName, number>>>({});
  if (state.ready) {
    lastVisitedAtRef.current[state.view] = Date.now();
  }
  if (state.ready && !visitedViews[state.view]) {
    setVisitedViews(prev => (prev[state.view] ? prev : { ...prev, [state.view]: true }));
  }
  const activeViewRef = useRef(state.view);
  activeViewRef.current = state.view;
  const visitedViewsRef = useRef(visitedViews);
  visitedViewsRef.current = visitedViews;
  useEffect(() => {
    if (!state.ready) return;
    const IDLE_VIEW_EVICT_MS = 45_000;
    const HIDDEN_PARK_MS = 15_000;
    const EVICTABLE: ViewName[] = ["stats", "projects", "sessions", "sources", "settings"];
    const trimCaches = () => {
      clearMarkdownCache();
      clearCodeTokenCache();
      window.usageHost?.trimMemory?.();
      window.costHost?.trimMemory?.();
      window.sessionsHost?.trimMemory?.();
      window.dispatchEvent(new Event("helm-trim-caches"));
    };
    const evictViews = (aggressive: boolean) => {
      const current = activeViewRef.current;
      const now = Date.now();
      const readerOpen = Boolean(window.sessionsHost?.get?.().reading);
      const snapshot = visitedViewsRef.current;
      const bgCandidates = EVICTABLE.filter(v => snapshot[v] && v !== current && !(v === "sessions" && readerOpen));
      let toDrop: ViewName[] = [];
      if (bgCandidates.length) {
        if (aggressive) {
          toDrop = bgCandidates;
        } else {
          // Keep the 1 most-recently-visited secondary view warm for instant back-and-forth toggling;
          // evict older background views once idle past IDLE_VIEW_EVICT_MS.
          const sorted = [...bgCandidates].sort((a, b) => (lastVisitedAtRef.current[b] ?? 0) - (lastVisitedAtRef.current[a] ?? 0));
          toDrop = sorted.slice(1).filter(v => now - (lastVisitedAtRef.current[v] ?? 0) >= IDLE_VIEW_EVICT_MS);
        }
      }
      const evictedAny = toDrop.length > 0;
      if (evictedAny) {
        const dropSet = new Set<ViewName>(toDrop);
        const optimistic: Partial<Record<ViewName, boolean>> = { ...snapshot };
        for (const v of dropSet) delete optimistic[v];
        visitedViewsRef.current = optimistic;
        setVisitedViews(prev => {
          let changed = false;
          const next = { ...prev };
          for (const v of dropSet) {
            if (next[v] && v !== activeViewRef.current) {
              delete next[v];
              changed = true;
            }
          }
          return changed ? next : prev;
        });
      }
      if (aggressive || evictedAny) {
        trimCaches();
      } else if (current !== "sessions") {
        clearMarkdownCache();
        clearCodeTokenCache();
        window.sessionsHost?.trimMemory?.();
      }
    };
    let hiddenTimer: ReturnType<typeof setTimeout> | undefined;
    const idleInterval = setInterval(() => {
      if (!document.hidden) evictViews(false);
    }, 30_000);
    const syncWindowHidden = () => {
      document.body.classList.toggle("window-hidden", document.hidden);
    };
    syncWindowHidden();
    const onVisibility = () => {
      syncWindowHidden();
      clearTimeout(hiddenTimer);
      if (document.hidden) {
        hiddenTimer = setTimeout(() => evictViews(true), HIDDEN_PARK_MS);
      }
    };
    const onManualTrim = () => evictViews(true);
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("helm-trim-memory", onManualTrim);
    return () => {
      clearInterval(idleInterval);
      clearTimeout(hiddenTimer);
      document.body.classList.remove("window-hidden");
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("helm-trim-memory", onManualTrim);
    };
  }, [state.ready]);
  const isMounted = (view: ViewName) => state.view === view || Boolean(visitedViews[view]);
  const mountedSettings = isMounted("settings");
  const mountedSources = isMounted("sources");
  const mountedStats = isMounted("stats");
  const prefetchView = useCallback((view: ViewName) => {
    if (view === "stats") void Stats.preload();
    else if (view === "projects") void Projects.preload();
    else if (view === "sessions") void Sessions.preload();
    else if (view === "sources") void Sources.preload();
    else if (view === "settings") void Settings.preload();
  }, []);
  useEffect(() => {
    if (state.ready) startPricing();
    if (!state.ready) return;
    // Warm route chunks only after cold boot settles so startup network/parse stays completely unobstructed,
    // while hover prefetch + delayed idle warm keeps subsequent tab switches synchronous.
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const warm = () => {
      if (cancelled) return;
      void Stats.preload();
      void Sources.preload();
      void Sessions.preload();
      void Settings.preload();
      void Projects.preload();
      void QuickSwitch.preload();
    };
    const schedule = () => {
      if (cancelled) return;
      timer = setTimeout(warm, 180);
    };
    if (document.readyState === "complete") {
      schedule();
    } else {
      window.addEventListener("load", schedule, { once: true });
    }
    return () => {
      cancelled = true;
      window.removeEventListener("load", schedule);
      if (timer !== null) clearTimeout(timer);
    };
  }, [state.ready]);
  const [summaryLens, setSummaryLens] = useState<SummaryLens | null>(null);
  const navigateRef = useRef(shell.navigate);
  navigateRef.current = shell.navigate;
  const navigateAndReset = useCallback((next: ViewName) => {
    setSummaryLens(null);
    navigateRef.current(next);
  }, []);
  const openSources = useCallback(() => navigateRef.current("sources"), []);
  useEffect(() => {
    setSummaryLens(prev => (prev === null ? prev : null));
  }, [state.view]);
  const lastSummaryView = useRef(state.view);
  if (state.view !== "settings" && state.view !== "projects") lastSummaryView.current = state.view;
  const baseSummaryView = (state.view === "settings" || state.view === "projects") ? lastSummaryView.current : state.view;
  const activeSummaryView = summaryLens ?? baseSummaryView;
  const summaryOpen = shell.dock || shell.float;
  const [summaryMounted, setSummaryMounted] = useState(summaryOpen);
  if (summaryOpen && !summaryMounted) setSummaryMounted(true);
  useEffect(() => {
    if (summaryOpen) return;
    if (document.body.dataset.motion === "off") {
      setSummaryMounted(false);
      return;
    }
    const timer = setTimeout(() => setSummaryMounted(false), 260);
    return () => clearTimeout(timer);
  }, [summaryOpen]);
  const wasSummaryOpen = useRef(summaryOpen);
  const summaryView = activeSummaryView;
  const summaryAnimateSwitch = wasSummaryOpen.current && summaryOpen;
  useEffect(() => { wasSummaryOpen.current = summaryOpen; }, [summaryOpen]);
  const activeRailLens = summaryLens ?? defaultLensForView(state.view);

  // Lazy global UI proxies keep window.settingsUi, window.sourcesUi, window.costUi,
  // window.costPage, and window.usageUi callable whenever the target page is not mounted or loading.
  const pendingSettings = useRef<(() => void)[]>([]);
  const pendingSources = useRef<(() => void)[]>([]);
  const pendingStats = useRef<(() => void)[]>([]);
  const settingsProxyRef = useRef<unknown>(null);
  const sourcesProxyRef = useRef<unknown>(null);
  const statsProxyRef = useRef<{ cost: unknown; usage: unknown }>({ cost: null, usage: null });
  useEffect(() => {
    if (!state.ready) return;
    if (mountedSettings) {
      return drainWhenReady(pendingSettings, () => Boolean(window.settingsUi && window.settingsUi !== settingsProxyRef.current));
    }
    if (window.settingsUi) return;
    const wake = (fn: () => void) => {
      pendingSettings.current.push(fn);
      setVisitedViews(prev => (prev.settings ? prev : { ...prev, settings: true }));
    };
    const proxy = Object.freeze({
      openProfile: () => wake(() => window.settingsUi?.openProfile()),
      openExport: () => wake(() => window.settingsUi?.openExport()),
      openSection: (section: Parameters<NonNullable<Window["settingsUi"]>["openSection"]>[0]) => {
        appShell.navigate("settings");
        wake(() => window.settingsUi?.openSection(section));
      },
    });
    settingsProxyRef.current = proxy;
    window.settingsUi = proxy;
    return () => {
      if (window.settingsUi === proxy) delete window.settingsUi;
    };
  }, [state.ready, mountedSettings]);

  useEffect(() => {
    if (!state.ready) return;
    if (mountedSources) {
      return drainWhenReady(pendingSources, () => Boolean(window.sourcesUi && window.sourcesUi !== sourcesProxyRef.current));
    }
    if (window.sourcesUi) return;
    const wake = (fn: () => void) => {
      pendingSources.current.push(fn);
      setVisitedViews(prev => (prev.sources ? prev : { ...prev, sources: true }));
    };
    const sourcesProxy = Object.freeze({
      focus: (agent: string) => wake(() => window.sourcesUi?.focus(agent)),
      refresh: () => { void window.sourcesHost?.load(true); },
      reload: (collect?: boolean) => window.sourcesHost?.load(collect) ?? Promise.resolve(),
      render: (statuses?: SourceReadStatus[]) => {
        if (statuses !== undefined) window.sourcesHost?.update(statuses);
        else window.sourcesHost?.update();
      },
      collection: (value: SourcesState["collection"]) => {
        window.sourcesHost?.collection(value);
      },
      notice: (value: string) => { window.sourcesHost?.notice(value); },
      openAttention: (kind?: string) => wake(() => window.sourcesUi?.openAttention?.(kind)),
      openSetup: (agent: string) => wake(() => window.sourcesUi?.openSetup?.(agent)),
    });
    const connProxy = Object.freeze({
      reload: () => window.sourcesHost?.loadConnections() ?? Promise.resolve(),
    });
    const setupProxy = Object.freeze({
      open: (agent: string) => wake(() => window.agentSetupUi?.open(agent)),
    });
    sourcesProxyRef.current = sourcesProxy;
    window.sourcesUi = sourcesProxy;
    if (!window.sourceConnectionsUi) window.sourceConnectionsUi = connProxy;
    if (!window.agentSetupUi) window.agentSetupUi = setupProxy;
    return () => {
      if (window.sourcesUi === sourcesProxy) delete window.sourcesUi;
      if (window.sourceConnectionsUi === connProxy) delete window.sourceConnectionsUi;
      if (window.agentSetupUi === setupProxy) delete window.agentSetupUi;
    };
  }, [state.ready, mountedSources]);

  useEffect(() => {
    if (!state.ready) return;
    if (mountedStats) {
      return drainWhenReady(pendingStats, () => Boolean(
        (window.costUi && window.costUi !== statsProxyRef.current.cost) ||
        (window.usageUi && window.usageUi !== statsProxyRef.current.usage),
      ));
    }
    const wake = (fn: () => void) => {
      pendingStats.current.push(fn);
      setVisitedViews(prev => (prev.stats ? prev : { ...prev, stats: true }));
    };
    const costProxy = Object.freeze({
      render: () => window.costHost?.invalidate(),
      state: () => window.costHost?.state(),
      projects: () => appShell.navigate("projects"),
      analysis: () => appShell.navigate("cost"),
      locate: (target: "month" | "composition" | "coverage" | "analysis") => wake(() => window.costUi?.locate(target)),
      agent: (id: string) => wake(() => window.costUi?.agent(id)),
    });
    const costPageProxy = Object.freeze({ render: costProxy.render, state: costProxy.state });
    const usageProxy = Object.freeze({
      filters: () => window.usageHost?.filters() ?? { period: "all", agent: "all", source: "all", model: "all" },
      render: () => window.usageHost?.invalidate(),
      locate: (target: "day" | "calendar" | "trend") => wake(() => window.usageUi?.locate(target)),
    });
    statsProxyRef.current = { cost: costProxy, usage: usageProxy };
    if (!window.costUi) window.costUi = costProxy;
    if (!window.costPage) window.costPage = costPageProxy;
    if (!window.usageUi) window.usageUi = usageProxy;
    return () => {
      if (window.costUi === costProxy) delete window.costUi;
      if (window.costPage === costPageProxy) delete window.costPage;
      if (window.usageUi === usageProxy) delete window.usageUi;
    };
  }, [state.ready, mountedStats]);

  const railStateRef = useRef({
    view: state.view,
    summaryOffered: shell.summaryOffered,
    summaryOpen,
    activeRailLens,
    setSummaryOpen: shell.setSummaryOpen,
    navigate: navigateAndReset,
  });
  railStateRef.current = {
    view: state.view,
    summaryOffered: shell.summaryOffered,
    summaryOpen,
    activeRailLens,
    setSummaryOpen: shell.setSummaryOpen,
    navigate: navigateAndReset,
  };
  const handleSelectLens = useCallback((lens: SummaryLens, targetView: ViewName) => {
    const cur = railStateRef.current;
    if (!cur.summaryOffered) {
      cur.navigate(targetView);
      return;
    }
    const pageDefault = defaultLensForView(cur.view);
    if (!cur.summaryOpen) {
      setSummaryLens(lens === pageDefault ? null : lens);
      cur.setSummaryOpen(true);
      return;
    }
    if (cur.activeRailLens === lens) {
      cur.setSummaryOpen(false);
      return;
    }
    setSummaryLens(lens === pageDefault ? null : lens);
  }, []);
  const handleQuickRefresh = useCallback(() => {
    const view = railStateRef.current.view;
    if (view === "quota") { void window.quotaUi?.refreshAll(); return; }
    if (view === "sources") { void window.sourcesHost?.load(true); void window.usageHost?.refresh?.(); return; }
    if (view === "sessions") { void window.usageHost?.refresh?.(); void window.sessionsHost?.load(); return; }
    if (view === "projects") { void projectNavigation.refreshList(); window.dispatchEvent(new Event("projects-refresh-request")); return; }
    void window.usageHost?.refresh?.();
  }, []);
  const handleQuickExport = useCallback(() => {
    if (window.settingsUi?.openExport) { window.settingsUi.openExport(); return; }
    railStateRef.current.navigate("settings");
  }, []);
  useEffect(() => {
    if (shell.float && shell.summaryOffered && summaryView === activeSummaryView) {
      document.querySelector<HTMLElement>('#summaryPanel button, #summaryPanel [href], #summaryPanel [tabindex]:not([tabindex="-1"])')?.focus();
    }
  }, [shell.float, shell.summaryOffered, summaryView, activeSummaryView]);

  const theme = <button id="theme" className={shell.integrated ? "icon-button window-icon" : "icon-button"} aria-label={state.dark ? "切换浅色外观" : "切换深色外观"}
    onClick={() => window.settingsHost?.theme.set(state.dark ? "light" : "dark")}><Image name={state.dark ? "moon" : "sun"} /></button>;
  const badge = <span id="dataBadge" className="preview-badge" hidden={state.notice.hidden} role={state.notice.role ?? "status"} title={state.notice.title}
    data-message={state.notice.attention ? state.notice.text : undefined}>{state.notice.attention ? <><span>{state.notice.text}</span><button type="button" className="text-button" data-attention-open="sources" onClick={event => { event.stopPropagation(); window.sourcesUi?.openAttention?.("sources"); }}>查看原因</button></> : state.notice.text}</span>;
  return <>
    <a className="skip" href="#main">跳至内容</a>
    {state.ready ? <Suspense fallback={null}><QuickSwitch /></Suspense> : null}
    <header id="appTitlebar" className="app-titlebar" hidden={!shell.integrated} aria-label="应用工具栏"><div className="app-titlebar-inner">
      <button id="windowSidebar" className="window-icon" aria-label="显示或隐藏侧栏" aria-expanded={!shell.collapsed}
        title={shell.collapsed ? "展开侧栏 (Ctrl+B)" : "收起侧栏 (Ctrl+B)"} onClick={shell.toggleSidebar}><Image name="layout-sidebar" /></button>
      <button id="windowBack" className="window-icon" aria-label="后退" title="后退 (Alt+←)" disabled={shell.historyIndex === 0} onClick={() => shell.travel(-1)}><Image name="arrow-left" /></button>
      <button id="windowForward" className="window-icon" aria-label="前进" title="前进 (Alt+→)" disabled={shell.historyIndex === shell.historyLength - 1} onClick={() => shell.travel(1)}><Image name="arrow-right" /></button>
      <span className="window-title shell-crumb"><span className="shell-crumb-app">Helm</span><span aria-hidden="true" className="shell-crumb-sep">/</span><span id="windowPage">{state.view === "stats" ? "统计 · " + (state.statsTab === "cost" ? "费用" : state.statsTab === "logs" ? "请求日志" : "用量") : state.view === "projects" && activeProjectName ? "项目 · " + activeProjectName : viewNames[state.view]}</span></span>
      <span id="titlebarPageStart" className="titlebar-page" data-ui-root="" />
      <div className="titlebar-tools">
        <span className="titlebar-readout" data-ui-root="" data-page-root="title-readout">{state.ready ? <Readout /> : null}</span>
        {shell.integrated ? badge : null}
        <CollectionStatusButton ready={state.ready} noticeHidden={state.notice.hidden} onOpenSources={openSources} />
        <TitlebarUpdatePill ready={state.ready} />
        {shell.integrated ? theme : null}
        <button id="windowQuick" className="window-icon" aria-label="快速切换" title="快速切换 (Ctrl+K)" onClick={() => window.dispatchEvent(new Event("quick-switch"))}><Image name="search" /></button>
        <button id="windowMenu" className="window-icon" aria-label="更多操作" title="更多操作" onClick={() => { void window.windowBridge?.menu("app").catch(() => {}); }}><Image name="dots" /></button>
        <span id="titlebarPageEnd" className="titlebar-page" data-ui-root="" />
        <button id="windowSummary" className="window-icon window-summary" aria-label={shell.attention.count ? "概要 · " + shell.attention.label : "概要"} aria-pressed={shell.dock || shell.float} aria-keyshortcuts="Control+Shift+B"
          aria-controls="summaryPanel" title={(shell.dock || shell.float ? "隐藏概要" : "显示概要") + " (Ctrl+Shift+B)"} hidden={!shell.integrated || !shell.summaryOffered} onClick={() => { if (!summaryOpen) setSummaryLens(null); shell.toggleSummary(); }}>
          <svg viewBox="0 0 16 16" width="16" height="16" fill="none" aria-hidden="true"><rect x="1.75" y="2.75" width="12.5" height="10.5" rx="2.5" stroke="currentColor" strokeWidth="1.5" /><path className="window-summary-pane" d="M9.5 3.5h2.25A1.75 1.75 0 0 1 13.5 5.25v5.5a1.75 1.75 0 0 1-1.75 1.75H9.5z" fill="currentColor" /></svg>
          <span className="window-summary-label">概要</span><span className="window-badge" hidden={!shell.attention.count} /></button>
      </div>
    </div></header>
    <header className="topbar" inert={shell.integrated && shell.collapsed && shell.narrow}><div className="topbar-inner">
      <Brand />
      <Navigation view={state.view} collapsed={shell.integrated && shell.collapsed} badges={state.badges} onNavigate={navigateAndReset} onPrefetch={prefetchView} />
      {state.ready && shell.integrated ? <SidebarWorkspace currentView={state.view} collapsed={shell.collapsed} onNavigate={navigateAndReset} /> : null}
      <SidebarAccountHub
        ready={state.ready}
        view={state.view}
        dark={state.dark}
        integrated={shell.integrated}
        rawProfile={state.profile}
        historyStart={state.historyStart}
        updated={state.updated}
        badge={badge}
        theme={theme}
        onNavigate={navigateAndReset}
      />
    </div></header>
    <main id="main" tabIndex={-1} data-current-view={state.view}>
      <section id="quota" hidden={state.view !== "quota"} data-motion-surface="page">
        <div data-ui-root="" data-page-root="quota">{state.ready ? <Quota /> : null}</div>
        <div id="quotaCardsBar" className="quota-cards-bar" hidden>{state.ready ? <QuotaFilters /> : null}</div>
        <div id="quotaCards" className="quota-grid" aria-label="已连接的额度" />
        <p id="quotaHiddenLine" className="quota-hidden-line" hidden />
        <div data-ui-root="" data-page-root="quota-after">{state.ready ? <AfterQuota /> : null}</div>
      </section>
      <section id="stats" hidden={state.view !== "stats"} data-motion-surface="page"><div data-ui-root="" data-page-root="stats">{state.ready && mountedStats ? <Suspense fallback={null}><Stats /></Suspense> : null}</div></section>
      <section id="projects" hidden={state.view !== "projects"} data-motion-surface="page"><div data-ui-root="" data-page-root="projects">{state.ready && isMounted("projects") ? <Suspense fallback={null}><Projects /></Suspense> : null}</div></section>
      <section id="sessions" hidden={state.view !== "sessions"} data-motion-surface="page"><div data-ui-root="" data-page-root="sessions">{state.ready && isMounted("sessions") ? <Suspense fallback={null}><Sessions /></Suspense> : null}</div></section>
      <section id="sources" hidden={state.view !== "sources"} data-motion-surface="page"><div data-ui-root="" data-page-root="sources">{state.ready && mountedSources ? <Suspense fallback={null}><Sources /></Suspense> : null}</div></section>
      <section id="settings" hidden={state.view !== "settings"} data-motion-surface="page"><div data-ui-root="" data-page-root="settings">{state.ready && mountedSettings ? <Suspense fallback={null}><Settings /></Suspense> : null}</div></section>
      <footer hidden><span>Helm</span><span id="collectionState">{state.collectionState}</span></footer>
    </main>
    <div id="panelFrame" className="panel-frame" aria-hidden="true" />
    <SummaryAside
      ready={state.ready}
      summaryOpen={summaryOpen}
      wide={shell.wide}
      summaryMounted={summaryMounted}
      summaryView={summaryView}
      summaryAnimateSwitch={summaryAnimateSwitch}
    />
    {state.ready ? <RightUtilityRailWithCollection ready={state.ready} visible={shell.integrated} currentView={state.view} summaryOffered={shell.summaryOffered} summaryOpen={summaryOpen} summaryDocked={shell.dock} activeLens={activeRailLens} attentionCount={shell.attention.count} sourcesBadge={state.badges.sources?.count ?? 0} onSelectLens={handleSelectLens} onNavigate={navigateAndReset} onRefresh={handleQuickRefresh} onExport={handleQuickExport} /> : null}
    {state.ready ? <PricingOverlay /> : null}
    {state.ready ? <ProductTourOverlay /> : null}
    {state.ready ? <GlobalStyleSync /> : null}
    {state.ready ? <div data-ui-root="" className="contents"><FirstRunGuide /></div> : null}
    <div id="toast" role="status" hidden={!state.toast}>{state.toast}</div>
  </>;
}
