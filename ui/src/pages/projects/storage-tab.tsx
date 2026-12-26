import { useCallback, useEffect, useMemo, useState } from "react";
import {
  IconAlertTriangle,
  IconFolder,
  IconGitBranch,
  IconLock,
  IconRefresh,
  IconRobot,
  IconTrash,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  CheckMark,
  CodeBlock,
  CopyButton,
  EmptyState,
  HairlineRow,
  IconButton,
  Marquee,
  SearchField,
  Segmented,
  Sheet,
  StackBar,
  formatBytes,
  splitBytes,
  toast,
  type ChartTone,
} from "@ui/kit";
import {
  getProjectBridge,
  projectErrorMessage,
  type ArtifactCategory,
  type ArtifactEntry,
  type GitState,
  type MeshSnapshot,
  type ProjectCollaborationState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type SharedCacheStatus,
  type StorageCleanResult,
  type StorageScanResult,
} from "@ui/data";
import { buildStorageIssueHandoff, type ProjectHandoffContext } from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";
import { AgentSurfaceSlot, filterWorkspaceItems } from "./agent-surface-slot";
import { notifyGlobalMeshSurfaceChanged } from "./page-agent-surface";

type CategoryFilter = "all" | ArtifactCategory;
type ScopeMode = "project" | "all";

const CATEGORY_ORDER: ArtifactCategory[] = ["build", "deps", "output", "cache"];

const CATEGORY_LABELS: Record<ArtifactCategory, string> = {
  build: "编译产物",
  deps: "依赖目录",
  output: "打包输出",
  cache: "测试缓存",
};

const CATEGORY_TONES: Record<ArtifactCategory, ChartTone> = {
  build: "cost:input",
  deps: "cost:output",
  output: "cost:read",
  cache: "cost:write",
};

const CACHE_DOT_TONE: Record<SharedCacheStatus, "ok" | "warn" | undefined> = {
  active: "ok",
  installed: "warn",
  not_found: undefined,
};

const CACHE_STATUS_TEXT: Record<SharedCacheStatus, string> = {
  active: "已启用",
  installed: "已安装未启用",
  not_found: "未检测到",
};

const CLEAN_STATUS_LABELS: Record<string, string> = {
  deleted: "已清理",
  skipped_in_use: "占用中已跳过",
  skipped_missing: "目录已不存在",
  skipped_unsafe: "安全限制已跳过",
  failed: "部分清理失败",
};

function formatIdleDays(days: number): string {
  if (days <= 0) return "今天改动";
  return `${days} 天未动`;
}

function formatFileCount(count: number): string {
  return `${count.toLocaleString("zh-CN")} 个文件`;
}

function splitNumberParts(num: string): { whole: string; frac: string } {
  const dot = num.indexOf(".");
  if (dot < 0) return { whole: num, frac: "" };
  return { whole: num.slice(0, dot), frac: num.slice(dot) };
}

export function StorageTab({
  project,
  git = null,
  governance = null,
  collaboration = null,
  projectCount,
  storage,
  loading,
  error,
  scope,
  focusWorktreeId,
  onScopeChange,
  onClearFocusWorktree,
  onRefresh,
  onCleaned,
  onOpenFolder,
  onOpenWorktreeCleanup,
  meshSnapshot = null,
  onRefreshMesh,
  onRequestAgentCleanup,
  onOpenStylePanel,
  onNavigatePage,
  onRunGovernanceTier,
  onOpenFile,
}: {
  project: ProjectEntry | null;
  git?: GitState | null;
  governance?: ProjectGovernanceState | null;
  collaboration?: ProjectCollaborationState | null;
  projectCount: number;
  storage: StorageScanResult | null;
  loading: boolean;
  error: string;
  scope: ScopeMode;
  focusWorktreeId: string | null;
  onScopeChange: (next: ScopeMode) => void;
  onClearFocusWorktree: () => void;
  onRefresh: () => void;
  onCleaned: (result: StorageCleanResult) => void;
  onOpenFolder: (projectId: string, worktreeId: string) => void;
  onOpenWorktreeCleanup?: (worktreeId: string) => void;
  meshSnapshot?: MeshSnapshot | null;
  onRefreshMesh?: () => Promise<void> | void;
  onRequestAgentCleanup?: () => void;
  onOpenStylePanel?: () => void;
  onNavigatePage?: (page: string) => void;
  onRunGovernanceTier?: (tier: "quick" | "pre_commit" | "full") => void;
  onOpenFile?: (projectId: string, worktreeId: string | null, relPath: string, line?: number | null) => void;
}) {
  const bridge = getProjectBridge();
  const storageSupported = Boolean(bridge?.storageInspect && bridge?.storageClean);

  // Only show scan results matching the active scope so switching between single project and 全部项目
  // immediately transitions into a clean scanning state instead of lingering on stale data.
  const activeStorage = useMemo(() => {
    if (!storage) return null;
    if (storage.scope !== scope) return null;
    if (scope === "project" && project && storage.groups.length > 0 && storage.groups.some(g => g.projectId !== project.id)) {
      return null;
    }
    return storage;
  }, [storage, scope, project]);

  const [categoryFilter, setCategoryFilter] = useState<CategoryFilter>("all");
  const [query, setQuery] = useState("");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [cacheGuideOpen, setCacheGuideOpen] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [cleaningOrphan, setCleaningOrphan] = useState(false);
  const [resolvingFindingIds, setResolvingFindingIds] = useState<Set<string>>(() => new Set());
  const [lastClean, setLastClean] = useState<StorageCleanResult | null>(null);

  const orphanCount = meshSnapshot?.orphanCargo?.count ?? 0;
  const orphanBytes = meshSnapshot?.orphanCargo?.bytes ?? 0;

  const handleCleanOrphanCargo = async () => {
    if (!bridge?.meshCleanOrphanCargo || cleaningOrphan) return;
    setCleaningOrphan(true);
    try {
      const res = await bridge.meshCleanOrphanCargo();
      if (res.ok) {
        toast.show(
          res.deleted > 0
            ? `已清理 ${res.deleted} 份临时编译缓存，释放 ${formatBytes(res.freedBytes)}`
            : "当前无历史临时编译缓存",
        );
        await onRefreshMesh?.();
      }
    } finally {
      setCleaningOrphan(false);
    }
  };

  const handoffCtx: ProjectHandoffContext | null = useMemo(
    () => (project ? { project, git, governance } : null),
    [project, git, governance],
  );

  useEffect(() => {
    setLastClean(null);
  }, [project?.id, scope]);

  useEffect(() => {
    if (!activeStorage) {
      setSelectedIds(new Set());
      return;
    }
    const valid = new Set<string>();
    for (const g of activeStorage.groups) {
      for (const a of g.artifacts) {
        if (!a.inUse) valid.add(a.id);
      }
    }
    setSelectedIds(prev => {
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
      }
      return next.size === prev.size ? prev : next;
    });
  }, [activeStorage]);

  const scopedGroups = useMemo(() => {
    if (!activeStorage) return [];
    return activeStorage.groups.filter(g => !focusWorktreeId || g.worktreeId === focusWorktreeId);
  }, [activeStorage, focusWorktreeId]);

  const scopedArtifacts = useMemo(
    () => scopedGroups.flatMap(g => g.artifacts),
    [scopedGroups],
  );

  const scopedStats = useMemo(() => {
    const byCategoryBytes: Record<ArtifactCategory, number> = { build: 0, deps: 0, output: 0, cache: 0 };
    const byCategoryCount: Record<ArtifactCategory, number> = { build: 0, deps: 0, output: 0, cache: 0 };
    let totalBytes = 0;
    let reclaimableBytes = 0;
    let reclaimableCount = 0;
    let staleBuildBytes = 0;
    let staleBuildCount = 0;
    let inUseBytes = 0;
    let inUseCount = 0;

    for (const art of scopedArtifacts) {
      totalBytes += art.sizeBytes;
      byCategoryBytes[art.category] += art.sizeBytes;
      byCategoryCount[art.category] += 1;
      if (art.inUse) {
        inUseBytes += art.sizeBytes;
        inUseCount += 1;
      } else {
        reclaimableBytes += art.sizeBytes;
        reclaimableCount += 1;
        if (art.idleDays >= 7 && art.category !== "deps") {
          staleBuildBytes += art.sizeBytes;
          staleBuildCount += 1;
        }
      }
    }
    const reclaimShare = totalBytes > 0 ? Math.round((reclaimableBytes / totalBytes) * 100) : 0;
    return {
      byCategoryBytes,
      byCategoryCount,
      totalBytes,
      reclaimableBytes,
      reclaimableCount,
      reclaimShare,
      staleBuildBytes,
      staleBuildCount,
      inUseBytes,
      inUseCount,
    };
  }, [scopedArtifacts]);

  const compositionSegments = useMemo(() => {
    if (scopedStats.totalBytes <= 0) return [];
    return CATEGORY_ORDER
      .filter(cat => scopedStats.byCategoryBytes[cat] > 0)
      .map(cat => ({
        key: cat,
        value: scopedStats.byCategoryBytes[cat] / scopedStats.totalBytes,
        tone: CATEGORY_TONES[cat],
        label: `${CATEGORY_LABELS[cat]} ${formatBytes(scopedStats.byCategoryBytes[cat])}`,
      }));
  }, [scopedStats]);

  const scopedTruncated = useMemo(
    () => scopedArtifacts.some(a => a.truncated),
    [scopedArtifacts],
  );

  const artifactIndex = useMemo(() => {
    const map = new Map<string, { artifact: ArtifactEntry; projectName: string; worktreeName: string }>();
    if (!activeStorage) return map;
    for (const group of activeStorage.groups) {
      for (const artifact of group.artifacts) {
        map.set(artifact.id, {
          artifact,
          projectName: group.projectName,
          worktreeName: group.worktreeName,
        });
      }
    }
    return map;
  }, [activeStorage]);

  const focusedGroupName = useMemo(() => {
    if (!focusWorktreeId || !activeStorage) return null;
    const hit = activeStorage.groups.find(g => g.worktreeId === focusWorktreeId);
    return hit ? (scope === "all" ? `${hit.projectName} / ${hit.worktreeName}` : hit.worktreeName) : null;
  }, [focusWorktreeId, activeStorage, scope]);

  const visibleGroups = useMemo(() => {
    const q = query.trim().toLowerCase();
    return scopedGroups
      .map(group => {
        const artifacts = group.artifacts.filter(art => {
          if (categoryFilter !== "all" && art.category !== categoryFilter) return false;
          if (!q) return true;
          return (
            art.relPath.toLowerCase().includes(q) ||
            art.ecosystem.toLowerCase().includes(q) ||
            group.worktreeName.toLowerCase().includes(q) ||
            group.projectName.toLowerCase().includes(q) ||
            (group.branch ?? "").toLowerCase().includes(q)
          );
        });
        return { ...group, artifacts };
      })
      .filter(group => {
        if (group.artifacts.length > 0) return true;
        if (q || categoryFilter !== "all") return false;
        return scope === "project";
      });
  }, [scopedGroups, categoryFilter, query, scope]);

  const staleVisible = useMemo(() => {
    const ids: string[] = [];
    let bytes = 0;
    for (const group of visibleGroups) {
      for (const art of group.artifacts) {
        if (!art.inUse && art.idleDays >= 7 && art.category !== "deps") {
          ids.push(art.id);
          bytes += art.sizeBytes;
        }
      }
    }
    return { ids, bytes };
  }, [visibleGroups]);
  const staleVisibleIds = staleVisible.ids;
  const staleVisibleBytes = staleVisible.bytes;

  const selectedEntries = useMemo(() => {
    const out: { artifact: ArtifactEntry; projectName: string; worktreeName: string }[] = [];
    for (const id of selectedIds) {
      const hit = artifactIndex.get(id);
      if (hit && !hit.artifact.inUse) out.push(hit);
    }
    out.sort((a, b) => b.artifact.sizeBytes - a.artifact.sizeBytes);
    return out;
  }, [selectedIds, artifactIndex]);

  const selectedBytes = useMemo(
    () => selectedEntries.reduce((sum, item) => sum + item.artifact.sizeBytes, 0),
    [selectedEntries],
  );

  const selectedIncludesDeps = useMemo(
    () => selectedEntries.some(item => item.artifact.category === "deps"),
    [selectedEntries],
  );

  const toggleOne = useCallback((id: string, checked: boolean) => {
    setSelectedIds(prev => {
      const next = new Set(prev);
      if (checked) next.add(id);
      else next.delete(id);
      return next;
    });
  }, []);

  const selectStaleBuilds = useCallback((openConfirm: boolean) => {
    if (staleVisibleIds.length === 0) {
      toast.show("当前视图下没有 7 天未动且未占用的编译产物。");
      return;
    }
    setSelectedIds(new Set(staleVisibleIds));
    if (openConfirm) setConfirmOpen(true);
  }, [staleVisibleIds]);

  const selectGroupBuilds = useCallback((artifacts: ArtifactEntry[]) => {
    const candidates = artifacts.filter(a => !a.inUse && a.category !== "deps");
    if (!candidates.length) {
      toast.show("该工作树下没有可清理的编译产物。");
      return;
    }
    setSelectedIds(prev => {
      const next = new Set(prev);
      const allSelected = candidates.every(a => next.has(a.id));
      for (const art of candidates) {
        if (allSelected) next.delete(art.id);
        else next.add(art.id);
      }
      return next;
    });
  }, []);

  const handleConfirmClean = useCallback(async () => {
    if (cleaning || !bridge?.storageClean || !selectedEntries.length) return;
    setCleaning(true);
    try {
      const payload = selectedEntries.map(item => ({
        projectId: item.artifact.projectId,
        worktreeId: item.artifact.worktreeId,
        relPath: item.artifact.relPath,
      }));
      const reply = await bridge.storageClean(payload);
      if (!reply.ok) {
        toast.show(projectErrorMessage(reply.error));
        return;
      }
      const result = reply.result;
      setConfirmOpen(false);
      setSelectedIds(new Set());
      setLastClean(result);
      onCleaned(result);
      notifyGlobalMeshSurfaceChanged("storage-clean");
      if (result.skippedCount > 0 || result.failedCount > 0) {
        toast.show(
          `已清理 ${result.deletedCount} 项（释放 ${formatBytes(result.freedBytes)}），另有 ${result.skippedCount + result.failedCount} 项未清理`,
        );
      } else {
        toast.show(`已彻底清理 ${result.deletedCount} 项，释放 ${formatBytes(result.freedBytes)}`);
      }
    } catch (err) {
      toast.show(projectErrorMessage(err instanceof Error ? err.message : undefined, "清理未完成，请重试。"), { tone: "warn" });
    } finally {
      setCleaning(false);
    }
  }, [bridge, cleaning, selectedEntries, onCleaned]);

  const cleanNotices = useMemo(
    () => (lastClean ? lastClean.items.filter(item => item.status !== "deleted") : []),
    [lastClean],
  );

  if (!storageSupported) {
    return (
      <div className="pj-pane p-6">
        <EmptyState message={projectErrorMessage("PROJECT_STORAGE_UNAVAILABLE")} />
      </div>
    );
  }

  const totalParts = splitBytes(scopedStats.totalBytes);
  const totalHero = splitNumberParts(totalParts.num);
  const hasSelection = selectedEntries.length > 0;
  const canQuickPreviewStale = !hasSelection && staleVisibleIds.length > 0;
  const isScanning = !activeStorage && (loading || (!error && (scope === "all" || Boolean(project))));

  return (
    <div className="pj-pane" data-projects-storage>
      <div className="pj-storage-canvas">
        <div className="pj-storage-inner">
          <header className="pj-storage-header">
            <h2 className="min-w-0 text-title font-semibold text-foreground">{"空间与产物"}</h2>
            <div className="flex shrink-0 flex-wrap items-center gap-2">
              {onRequestAgentCleanup ? (
                <Button
                  variant="ghost"
                  size="compact"
                  leadingIcon={IconRobot}
                  disabled={!project}
                  onClick={onRequestAgentCleanup}
                >
                  {"Agent 体检"}
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconRefresh}
                loading={loading}
                disabled={scope === "project" && !project}
                onClick={onRefresh}
              >
                {"重新扫描"}
              </Button>
              <Button
                variant="primary"
                size="compact"
                leadingIcon={IconTrash}
                disabled={loading || cleaning || (!hasSelection && !canQuickPreviewStale)}
                onClick={() => {
                  if (hasSelection) setConfirmOpen(true);
                  else selectStaleBuilds(true);
                }}
              >
                {hasSelection
                  ? `清理选中项 (${selectedEntries.length} · ${formatBytes(selectedBytes)})`
                  : canQuickPreviewStale
                    ? `预览清理 7 天未动 · ${formatBytes(staleVisibleBytes)}`
                    : "清理选中项"}
              </Button>
            </div>
          </header>

          {error ? <Banner tone="error">{error}</Banner> : null}

          {cleanNotices.length > 0 ? (
            <Banner
              tone="warn"
              title={`上次清理释放 ${formatBytes(lastClean?.freedBytes ?? 0)}，以下 ${cleanNotices.length} 项已跳过或未能完全移除`}
              action={
                <Button variant="ghost" size="compact" onClick={() => setLastClean(null)}>
                  {"知道了"}
                </Button>
              }
            >
              <div className="flex flex-col gap-1 text-caption">
                {cleanNotices.slice(0, 6).map(item => (
                  <span key={`${item.projectId}:${item.worktreeId}:${item.relPath}`} className="font-mono">
                    {`${item.relPath} · ${CLEAN_STATUS_LABELS[item.status] ?? item.status}${item.message ? `（${item.message}）` : ""}`}
                  </span>
                ))}
                {cleanNotices.length > 6 ? (
                  <span className="text-micro text-muted-foreground">
                    {`另有 ${cleanNotices.length - 6} 项未展开`}
                  </span>
                ) : null}
              </div>
            </Banner>
          ) : null}

          {/* Panel 1: Persistent overview card so scope Segmented keeps continuous Kit spring motion across scan transitions */}
          <section className="pj-storage-panel" aria-label="产物空间概览">
            <div className="pj-storage-overview">
              <div className="pj-storage-overview-top">
                <div className="pj-storage-hero-left">
                  {activeStorage ? (
                    <>
                      <div className="pj-storage-eyebrow">
                        <span>
                          {focusedGroupName
                            ? `${focusedGroupName} 产物总计`
                            : `产物总计 · ${activeStorage.scannedProjects} 个项目 · ${activeStorage.scannedWorktrees} 个工作树`}
                        </span>
                        {focusedGroupName ? (
                          <button
                            type="button"
                            className="pj-pill pj-pill-head cursor-pointer"
                            onClick={onClearFocusWorktree}
                            title="点击返回查看全部工作树"
                          >
                            <span>{"仅看工作树：" + focusedGroupName + " ×"}</span>
                          </button>
                        ) : null}
                      </div>

                      <div className="pj-storage-hero-figure">
                        <span className="pj-storage-hero-whole text-figure-lg font-semibold text-foreground tabular-nums">
                          {totalHero.whole}
                        </span>
                        {totalHero.frac ? (
                          <span className="pj-storage-hero-frac text-figure-lg font-normal text-muted-foreground tabular-nums">
                            {totalHero.frac}
                          </span>
                        ) : null}
                        <span className="pj-storage-hero-unit">
                          {totalParts.unit + (scopedTruncated ? "+" : "")}
                        </span>
                      </div>
                    </>
                  ) : isScanning ? (
                    <div className="flex flex-col gap-1.5" data-storage-scanning="">
                      <span className="text-caption font-medium text-foreground">
                        {scope === "all"
                          ? `正在扫描全部 ${projectCount} 个项目…`
                          : `正在扫描 ${project ? project.name : "当前项目"}…`}
                      </span>
                      <span className="text-micro text-muted-foreground">
                        {"正在统计编译产物与依赖目录占用…"}
                      </span>
                    </div>
                  ) : (
                    <div className="pj-storage-eyebrow">
                      <span>{scope === "all" ? `全部项目 · ${projectCount} 个` : project ? project.name : "当前项目"}</span>
                    </div>
                  )}
                </div>

                <div className="pj-storage-hero-right" data-storage-scope-switch="">
                  <Segmented
                    size="compact"
                    value={scope}
                    onChange={next => {
                      onClearFocusWorktree();
                      onScopeChange(next);
                    }}
                    aria-label="切换空间扫描范围"
                    items={[
                      {
                        value: "project",
                        label: project ? project.name : "当前项目",
                        count:
                          activeStorage && scope === "project"
                            ? activeStorage.scannedWorktrees + " 工作树"
                            : undefined,
                      },
                      {
                        value: "all",
                        label: "全部项目",
                        count: projectCount,
                      },
                    ]}
                  />
                </div>
              </div>

              {isScanning ? (
                <div className="pj-storage-skeleton" aria-busy="true" aria-label="正在扫描构建产物">
                  <div className="pj-storage-skeleton-bar" />
                  <div className="pj-storage-skeleton-grid">
                    <div className="pj-storage-skeleton-block" />
                    <div className="pj-storage-skeleton-block" />
                  </div>
                </div>
              ) : activeStorage ? (
                <>
                  {compositionSegments.length > 0 ? (
                    <div className="pj-storage-bar-block">
                      <StackBar
                        variant="cost-hero"
                        height={8}
                        segments={compositionSegments}
                        active={categoryFilter === "all" ? null : categoryFilter}
                        onSelect={key => {
                          const cat = key as ArtifactCategory;
                          setCategoryFilter(prev => (prev === cat ? "all" : cat));
                        }}
                        aria-label="按产物类别划分的空间占比"
                      />
                      <div className="pj-storage-legend">
                        {CATEGORY_ORDER.filter(cat => scopedStats.byCategoryBytes[cat] > 0).map(cat => (
                          <button
                            key={cat}
                            type="button"
                            className="pj-storage-legend-item"
                            data-active={categoryFilter === cat || undefined}
                            onClick={() => setCategoryFilter(prev => (prev === cat ? "all" : cat))}
                          >
                            <span className="pj-storage-legend-dot" data-cat={cat} aria-hidden="true" />
                            <span>{CATEGORY_LABELS[cat]}</span>
                            <span className="tabular-nums">
                              {formatBytes(scopedStats.byCategoryBytes[cat])}
                            </span>
                          </button>
                        ))}
                      </div>
                    </div>
                  ) : null}

                  <div className="pj-storage-metrics">
                    <div className="pj-storage-metric">
                      <div className="pj-storage-metric-head">
                        <span
                          className="pj-storage-metric-dot"
                          data-tone={scopedStats.reclaimableBytes > 0 ? "ok" : "neutral"}
                          aria-hidden="true"
                        />
                        <span className="truncate text-caption text-muted-foreground">{"当前可清理"}</span>
                      </div>
                      <div className="pj-storage-metric-val">
                        <span className="text-figure-sm font-semibold text-foreground tabular-nums">
                          {formatBytes(scopedStats.reclaimableBytes)}
                        </span>
                        {scopedStats.reclaimableCount > 0 ? (
                          <span className="truncate text-micro text-muted-foreground tabular-nums">
                            {`${scopedStats.reclaimableCount} 项`}
                          </span>
                        ) : null}
                      </div>
                    </div>

                    <div className="pj-storage-metric">
                      <div className="pj-storage-metric-head">
                        <span
                          className="pj-storage-metric-dot"
                          data-tone={scopedStats.staleBuildBytes > 0 ? "warn" : "neutral"}
                          aria-hidden="true"
                        />
                        <span className="truncate text-caption text-muted-foreground">{"7 天未动编译"}</span>
                      </div>
                      <div className="pj-storage-metric-val">
                        <span className="text-figure-sm font-semibold text-foreground tabular-nums">
                          {formatBytes(scopedStats.staleBuildBytes)}
                        </span>
                        {scopedStats.staleBuildCount > 0 ? (
                          <span className="truncate text-micro text-muted-foreground tabular-nums">
                            {`${scopedStats.staleBuildCount} 项`}
                          </span>
                        ) : null}
                      </div>
                    </div>

                    {hasSelection ? (
                      <div className="pj-storage-metric" data-emphasis="accent">
                        <div className="pj-storage-metric-head">
                          <span className="pj-storage-metric-dot" data-tone="accent" aria-hidden="true" />
                          <span className="truncate text-caption text-muted-foreground">{"已选预计释放"}</span>
                        </div>
                        <div className="pj-storage-metric-val">
                          <span className="text-figure-sm font-semibold text-accent-text tabular-nums">
                            {formatBytes(selectedBytes)}
                          </span>
                          <span className="truncate text-micro text-muted-foreground tabular-nums">
                            {`${selectedEntries.length} 项`}
                          </span>
                        </div>
                      </div>
                    ) : (
                      <div className="pj-storage-metric">
                        <div className="pj-storage-metric-head">
                          <span
                            className="pj-storage-metric-dot"
                            data-tone={scopedStats.inUseCount > 0 ? "error" : "neutral"}
                            aria-hidden="true"
                          />
                          <span className="truncate text-caption text-muted-foreground">{"进程占用锁定"}</span>
                        </div>
                        <div className="pj-storage-metric-val">
                          <span className="text-figure-sm font-semibold text-foreground tabular-nums">
                            {formatBytes(scopedStats.inUseBytes)}
                          </span>
                          {scopedStats.inUseCount > 0 ? (
                            <span className="truncate text-micro text-muted-foreground tabular-nums">
                              {`${scopedStats.inUseCount} 项`}
                            </span>
                          ) : null}
                        </div>
                      </div>
                    )}
                  </div>
                </>
              ) : scope === "project" && !project ? (
                <div className="py-4">
                  <EmptyState message="请先添加或选择一个本地项目，再扫描构建产物。" />
                </div>
              ) : (
                <div className="py-4">
                  <EmptyState
                    message="点击「开始扫描」查看构建产物占用。"
                    action={
                      <Button variant="primary" size="compact" leadingIcon={IconRefresh} onClick={onRefresh}>
                        {"开始扫描"}
                      </Button>
                    }
                  />
                </div>
              )}
            </div>
          </section>

          {activeStorage ? (
            <>
              {/* Panel 2: Unified Kit Segmented Category Switch + Clean Hairline + Flat Grouped List */}
              <section className="pj-storage-panel" aria-label="产物目录清单">
                <div className="pj-storage-panel-bar">
                  <div data-storage-category-switch="">
                    <Segmented
                      size="compact"
                      value={categoryFilter}
                      onChange={setCategoryFilter}
                      aria-label="按产物类别筛选"
                      items={[
                        { value: "all", label: "全部", count: scopedArtifacts.length },
                        ...CATEGORY_ORDER.map(cat => ({
                          value: cat,
                          label: CATEGORY_LABELS[cat],
                          count: scopedStats.byCategoryCount[cat],
                        })),
                      ]}
                    />
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <div className="w-44 min-w-0">
                      <SearchField
                        value={query}
                        onChange={setQuery}
                        placeholder="搜索目录或工作树…"
                        variant="filled"
                        aria-label="搜索产物目录或工作树"
                      />
                    </div>
                    {handoffCtx && (scopedStats.inUseCount > 0 || (lastClean && lastClean.failedCount > 0)) ? (
                      <AgentHandoffButton
                        variant="secondary"
                        label="复制占用/失败报告"
                        copiedLabel="已复制"
                        withPreview
                        previewIconOnly
                        handoffTag="storage-issues"
                        getPack={() =>
                          buildStorageIssueHandoff(handoffCtx, {
                            lockedArtifacts: scopedArtifacts.filter(a => a.inUse),
                            failedCleanItems: (lastClean?.items ?? []).filter(i => i.status === "failed" || i.status === "skipped_in_use"),
                          })
                        }
                      />
                    ) : null}
                    {hasSelection ? (
                      <Button variant="ghost" size="compact" onClick={() => setSelectedIds(new Set())}>
                        {`清空已选 (${selectedEntries.length})`}
                      </Button>
                    ) : (
                      <Button
                        variant="ghost"
                        size="compact"
                        disabled={staleVisibleIds.length === 0}
                        onClick={() => selectStaleBuilds(false)}
                      >
                        {"勾选 7 天未动"}
                      </Button>
                    )}
                  </div>
                </div>

                <div className="pj-storage-ruler" aria-hidden="true" />

                <div className="pj-storage-list-body">
                  {visibleGroups.length > 0 ? (
                    visibleGroups.map(group => {
                      const selectableBuilds = group.artifacts.filter(a => !a.inUse && a.category !== "deps");
                      const allGroupBuildsSelected =
                        selectableBuilds.length > 0 && selectableBuilds.every(a => selectedIds.has(a.id));
                      const seat = collaboration?.seats.find(s => s.worktreeId === group.worktreeId) ?? null;
                      const mergedCleanup = Boolean(seat?.cleanupReady && !group.isMain);
                      return (
                        <div
                          key={`${group.projectId}:${group.worktreeId}`}
                          className="pj-storage-section"
                          data-storage-worktree={group.worktreeId}
                        >
                          <div className="pj-storage-section-head">
                            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
                              <span className="truncate text-caption font-semibold text-foreground">
                                {scope === "all" ? `${group.projectName} / ${group.worktreeName}` : group.worktreeName}
                              </span>
                              {group.isMain ? (
                                <span className="pj-pill pj-pill-head">{"主目录"}</span>
                              ) : null}
                              {mergedCleanup ? (
                                <>
                                  <span className="pj-pill pj-pill-ok" data-storage-merged-cleanup={group.worktreeId}>
                                    {seat?.prNumber ? `PR #${seat.prNumber} 已合并 · 可安全清理` : "PR 已合并 · 可安全清理"}
                                  </span>
                                  {onOpenWorktreeCleanup ? (
                                    <button
                                      type="button"
                                      className="pj-inline-link pj-st-ok"
                                      onClick={() => onOpenWorktreeCleanup(group.worktreeId)}
                                    >
                                      {"回收工作树 →"}
                                    </button>
                                  ) : null}
                                </>
                              ) : null}
                              {group.branch ? (
                                <span className="pj-pill pj-pill-branch">
                                  <IconGitBranch size={11} className="shrink-0" aria-hidden="true" />
                                  <span>{group.branch}</span>
                                </span>
                              ) : null}
                            </div>
                            <div className="flex shrink-0 items-center gap-1.5">
                              <span className="text-caption font-medium text-muted-foreground tabular-nums">
                                {formatBytes(group.totalBytes)}
                              </span>
                              {selectableBuilds.length > 0 ? (
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  onClick={() => selectGroupBuilds(group.artifacts)}
                                >
                                  {allGroupBuildsSelected ? "取消本工作树" : "选本工作树编译产物"}
                                </Button>
                              ) : null}
                              <IconButton
                                icon={IconFolder}
                                label={`打开 ${group.worktreeName} 目录`}
                                size="compact"
                                onClick={() => onOpenFolder(group.projectId, group.worktreeId)}
                              />
                            </div>
                          </div>

                          {group.artifacts.length > 0 ? (
                            <div className="flex flex-col">
                              {group.artifacts.map(art => {
                                const checked = selectedIds.has(art.id);
                                return (
                                  <div
                                    key={art.id}
                                    className="pj-storage-row"
                                    data-selected={checked || undefined}
                                    data-locked={art.inUse || undefined}
                                    data-storage-artifact={art.relPath}
                                  >
                                    {art.inUse ? (
                                      <span
                                        className="grid size-5 shrink-0 place-items-center text-muted-foreground"
                                        title={art.inUseReason ?? "目录正被进程占用，已禁止清理"}
                                        aria-label="目录占用中"
                                      >
                                        <IconLock size={14} aria-hidden="true" />
                                      </span>
                                    ) : (
                                      <CheckMark
                                        checked={checked}
                                        onChange={next => toggleOne(art.id, next)}
                                        label={`选择清理 ${art.relPath}`}
                                      />
                                    )}

                                    <div className="min-w-0 flex-1">
                                      <div className="flex min-w-0 flex-wrap items-center gap-2">
                                        <Marquee
                                          text={art.relPath}
                                          className="min-w-0 font-mono text-caption font-medium text-foreground"
                                        />
                                        <span className="text-micro text-muted-foreground">
                                          {`${CATEGORY_LABELS[art.category]} · ${art.ecosystem}`}
                                        </span>
                                        {art.origin === "agent_finding" ? (
                                          <span className="pj-pill pj-pill-head" data-storage-origin="agent_finding">
                                            {`来自 ${art.sourceAgent ?? "Agent"}`}
                                          </span>
                                        ) : art.origin === "custom_rule" ? (
                                          <span className="pj-pill pj-pill-neutral" data-storage-origin="custom_rule">
                                            {`扩展规则${art.sourceAgent ? ` · ${art.sourceAgent}` : ""}`}
                                          </span>
                                        ) : null}
                                        {art.inUse ? (
                                          <span
                                            className="pj-pill pj-pill-error"
                                            title={art.inUseReason ?? "目录正在被进程使用"}
                                          >
                                            {"占用中"}
                                          </span>
                                        ) : null}
                                        {art.truncated ? (
                                          <span
                                            className="pj-pill pj-pill-neutral"
                                            title="文件数量达到单次统计上限，实际占用可能更大"
                                          >
                                            {"估算下限"}
                                          </span>
                                        ) : null}
                                      </div>
                                      <div className="mt-0.5 flex flex-wrap items-center gap-2 text-micro text-muted-foreground tabular-nums">
                                        <span>{formatIdleDays(art.idleDays)}</span>
                                        <span>{"·"}</span>
                                        <span>{formatFileCount(art.fileCount)}</span>
                                        {art.reason ? (
                                          <>
                                            <span>{"·"}</span>
                                            <span className="truncate" title={art.reason}>{art.reason}</span>
                                          </>
                                        ) : null}
                                        {art.inUseReason ? (
                                          <>
                                            <span>{"·"}</span>
                                            <span className="truncate" title={art.inUseReason}>{art.inUseReason}</span>
                                          </>
                                        ) : null}
                                      </div>
                                    </div>

                                    <div className="flex shrink-0 items-center gap-1.5">
                                      {art.findingId && bridge?.storageFindingResolve ? (
                                        <Button
                                          variant="ghost"
                                          size="compact"
                                          loading={resolvingFindingIds.has(art.findingId)}
                                          disabled={resolvingFindingIds.has(art.findingId)}
                                          onClick={async () => {
                                            const fid = art.findingId!;
                                            setResolvingFindingIds(prev => new Set(prev).add(fid));
                                            try {
                                              const res = await bridge.storageFindingResolve!(art.projectId, fid, true);
                                              if (res.ok) {
                                                toast.show("已忽略该 Agent 空间发现");
                                                onRefresh();
                                                notifyGlobalMeshSurfaceChanged("storage-finding");
                                              } else {
                                                toast.show("忽略该发现失败，请重试", { tone: "warn" });
                                              }
                                            } catch {
                                              toast.show("忽略该发现异常，请重试", { tone: "warn" });
                                            } finally {
                                              setResolvingFindingIds(prev => {
                                                const next = new Set(prev);
                                                next.delete(fid);
                                                return next;
                                              });
                                            }
                                          }}
                                        >
                                          {"忽略"}
                                        </Button>
                                      ) : null}
                                      {art.inUse && handoffCtx ? (
                                        <AgentHandoffIconButton
                                          label={`复制「${art.relPath}」占用锁定报告给 Agent`}
                                          handoffTag="storage-locked-row"
                                          getPack={() =>
                                            buildStorageIssueHandoff(handoffCtx, {
                                              lockedArtifacts: [art],
                                              focusLabel: art.relPath,
                                            })
                                          }
                                        />
                                      ) : null}
                                      <span className="shrink-0 text-caption font-semibold text-foreground tabular-nums">
                                        {formatBytes(art.sizeBytes) + (art.truncated ? "+" : "")}
                                      </span>
                                    </div>
                                  </div>
                                );
                              })}
                            </div>
                          ) : (
                            <div className="px-2 py-1.5 text-micro text-muted-foreground">
                              {"无构建产物"}
                            </div>
                          )}
                        </div>
                      );
                    })
                  ) : (
                    <div className="py-6">
                      <EmptyState
                        message={
                          query || categoryFilter !== "all"
                            ? "当前筛选条件下没有匹配的构建产物目录。"
                            : "没有发现可清理的构建或依赖产物。"
                        }
                      />
                    </div>
                  )}
                </div>
              </section>

              {/* Panel 3: Local Shared Caches — matches Panel 1 & 2 elevated surface & typography */}
              {activeStorage.sharedCaches.length > 0 ? (
                <section className="pj-storage-panel pj-storage-caches-panel" aria-label="本机公共缓存状态">
                  <div className="pj-storage-panel-bar">
                    <div className="flex min-w-0 items-center gap-2">
                      <span className="text-caption font-semibold text-foreground">
                        {"本机公共缓存"}
                      </span>
                      <span className="text-micro text-muted-foreground tabular-nums">
                        {`${activeStorage.sharedCaches.filter(c => c.status === "active").length}/${activeStorage.sharedCaches.length} 已启用`}
                      </span>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      {handoffCtx && activeStorage.sharedCaches.some(c => c.status !== "active") ? (
                        <AgentHandoffButton
                          variant="ghost"
                          label="复制缓存缺口报告"
                          copiedLabel="已复制"
                          withPreview
                          previewIconOnly
                          handoffTag="storage-cache-gap"
                          getPack={() =>
                            buildStorageIssueHandoff(handoffCtx, {
                              missingCaches: activeStorage.sharedCaches.filter(c => c.status !== "active"),
                              focusLabel: "本机共享编译缓存未启用",
                            })
                          }
                        />
                      ) : null}
                      <Button variant="secondary" size="compact" onClick={() => setCacheGuideOpen(true)}>
                        {"多工作树共享编译缓存 (sccache)"}
                      </Button>
                    </div>
                  </div>
                  <div className="pj-storage-ruler" aria-hidden="true" />
                  <div className="pj-storage-cache-strip">
                    {activeStorage.sharedCaches.map(cache => {
                      const isSccacheMissing = cache.id === "sccache" && cache.status !== "active";
                      const actionable = Boolean(cache.path) || isSccacheMissing;
                      const valueText = cache.sizeBytes !== null
                        ? formatBytes(cache.sizeBytes) + (cache.truncated ? "+" : "")
                        : CACHE_STATUS_TEXT[cache.status];
                      const handleCacheClick = () => {
                        if (isSccacheMissing) {
                          setCacheGuideOpen(true);
                          return;
                        }
                        if (cache.path) {
                          const text = cache.path;
                          const copy = window.usageBridge?.copyText
                            ? window.usageBridge.copyText(text)
                            : navigator.clipboard?.writeText?.(text);
                          void Promise.resolve(copy)
                            .then(() => toast.show(`已复制缓存路径：${cache.label}`))
                            .catch(() => toast.show(text));
                        }
                      };
                      const inner = (
                        <>
                          <div className="flex min-w-0 items-center gap-1.5">
                            <span
                              className="pj-status-dot shrink-0"
                              data-tone={CACHE_DOT_TONE[cache.status]}
                              aria-hidden="true"
                            />
                            <span className="truncate text-micro text-muted-foreground">{cache.label}</span>
                          </div>
                          <span
                            className={
                              "truncate text-body font-semibold tabular-nums " +
                              (cache.sizeBytes !== null ? "text-foreground" : "text-muted-foreground")
                            }
                          >
                            {valueText}
                          </span>
                          <span className="truncate text-micro text-muted-foreground">
                            {isSccacheMissing ? "点击查看配置指南 ›" : cache.path ? "点击复制路径" : CACHE_STATUS_TEXT[cache.status]}
                          </span>
                        </>
                      );
                      return actionable ? (
                        <button
                          key={cache.id}
                          type="button"
                          onClick={handleCacheClick}
                          className="pj-storage-cache-cell pj-storage-cache-btn text-left"
                          title={cache.path ? `${cache.hint}\n路径：${cache.path}` : cache.hint}
                        >
                          {inner}
                        </button>
                      ) : (
                        <div
                          key={cache.id}
                          className="pj-storage-cache-cell"
                          title={cache.path ? `${cache.hint}\n路径：${cache.path}` : cache.hint}
                        >
                          {inner}
                        </div>
                      );
                    })}
                  </div>
                </section>
              ) : null}
            </>
          ) : null}

          {orphanCount > 0 ? (
            <section className="pj-storage-panel px-5 py-3" aria-label="临时编译缓存" data-storage-orphan-cargo>
              <HairlineRow
                leading={<IconTrash size={14} aria-hidden="true" />}
                title={`发现 ${orphanCount} 份历史临时编译缓存`}
                subtitle={`共占用 ${formatBytes(orphanBytes)}，已自动避让运行中的进程`}
                trailing={
                  <Button
                    variant="secondary"
                    size="compact"
                    loading={cleaningOrphan}
                    onClick={() => void handleCleanOrphanCargo()}
                  >
                    {"一键清理"}
                  </Button>
                }
              />
            </section>
          ) : null}

          {(() => {
            const scopedPid = scope === "project" ? (project?.id ?? null) : null;
            const storageItems = filterWorkspaceItems(meshSnapshot?.workspaceItems ?? [], {
              page: "projects.storage",
              projectId: scopedPid,
              showClosed: false,
            });
            if (storageItems.length === 0 || !onRefreshMesh) return null;
            return (
              <section className="pj-storage-panel p-5" aria-label="Agent 空间建议与自定义模块">
                <AgentSurfaceSlot
                  page="projects.storage"
                  items={meshSnapshot?.workspaceItems ?? []}
                  projectId={scopedPid}
                  sectionTitle="Agent 空间洞察与建议"
                  onChanged={onRefreshMesh}
                  onOpenFile={onOpenFile}
                  onNavigatePage={onNavigatePage}
                  onRunGovernanceTier={onRunGovernanceTier}
                  onOpenStylePanel={onOpenStylePanel}
                />
              </section>
            );
          })()}
        </div>
      </div>

      <Sheet
        open={confirmOpen}
        onOpenChange={open => {
          if (!cleaning) setConfirmOpen(open);
        }}
        size="lg"
        title="确认彻底清理选中的构建产物"
        description="以下目录将直接彻底删除，不进入系统回收站；后续可通过构建或依赖安装命令重新生成。"
        footer={
          <div className="flex items-center justify-end gap-2">
            <Button variant="ghost" disabled={cleaning} onClick={() => setConfirmOpen(false)}>
              {"取消"}
            </Button>
            <Button
              variant="primary"
              leadingIcon={IconTrash}
              loading={cleaning}
              disabled={selectedEntries.length === 0}
              onClick={() => void handleConfirmClean()}
            >
              {`确认彻底删除 (${formatBytes(selectedBytes)})`}
            </Button>
          </div>
        }
      >
        <Banner tone={selectedIncludesDeps ? "warn" : "info"}>
          <div className="flex flex-col gap-1">
            <span>
              {`共选中 ${selectedEntries.length} 个目录，预计释放 ${formatBytes(selectedBytes)}，清理前会自动跳过占用中的目录。`}
            </span>
            {selectedIncludesDeps ? (
              <span className="inline-flex items-center gap-1 text-caption font-medium">
                <IconAlertTriangle size={14} className="shrink-0" aria-hidden="true" />
                {"本次包含依赖目录，清理后下次运行该项目前需要重新安装依赖。"}
              </span>
            ) : null}
          </div>
        </Banner>

        <div className="pj-storage-preview-list" aria-label="待清理目录清单">
          {selectedEntries.map(({ artifact, projectName, worktreeName }) => (
            <div key={artifact.id} className="pj-storage-preview-row">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <span className="truncate text-caption font-medium text-foreground">
                    {scope === "all" ? `${projectName} / ${worktreeName}` : worktreeName}
                  </span>
                  <span className="pj-pill pj-pill-neutral">{CATEGORY_LABELS[artifact.category]}</span>
                </div>
                <div className="truncate font-mono text-micro text-muted-foreground" title={artifact.fullPath}>
                  {artifact.fullPath}
                </div>
              </div>
              <span className="shrink-0 text-caption font-semibold text-foreground tabular-nums">
                {formatBytes(artifact.sizeBytes) + (artifact.truncated ? "+" : "")}
              </span>
            </div>
          ))}
        </div>
      </Sheet>

      <Sheet
        open={cacheGuideOpen}
        onOpenChange={setCacheGuideOpen}
        size="lg"
        scrollable
        title="多工作树共享编译缓存 (sccache)"
        description="多个工作树同时编译时可共用缓存减少磁盘占用，以下为手动配置参考。"
      >
        {(() => {
          const sccache = activeStorage?.sharedCaches.find(c => c.id === "sccache") ?? null;
          const cargoConfigSnippet = "[build]\nrustc-wrapper = \"sccache\"\njobs = 2\n";
          const psSnippet = "$env:RUSTC_WRAPPER = \"sccache\"\n$env:SCCACHE_CACHE_SIZE = \"10G\"\n$env:CARGO_BUILD_JOBS = \"2\"";
          const installCmd = "winget install Mozilla.sccache";
          const copySnippet = async (text: string, label: string) => {
            try {
              if (window.usageBridge?.copyText) {
                const reply = await window.usageBridge.copyText(text);
                if (!reply?.copied) {
                  toast.show("复制到剪贴板失败，请重试", { tone: "warn" });
                  return false;
                }
              } else if (navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(text);
              } else {
                toast.show("当前环境不支持剪贴板写入", { tone: "warn" });
                return false;
              }
              toast.show(`已复制：${label}`);
              return true;
            } catch {
              toast.show("复制到剪贴板失败，请重试", { tone: "warn" });
              return false;
            }
          };
          return (
            <div className="flex flex-col gap-3">
              <Banner
                tone={sccache?.status === "active" ? "info" : "warn"}
                title={`本机 sccache 状态：${sccache ? CACHE_STATUS_TEXT[sccache.status] : "未检测到"}`}
              >
                {sccache
                  ? `${sccache.hint}${sccache.path ? `（缓存路径：${sccache.path}）` : ""}`
                  : "安装并启用 sccache 后，不同工作树可复用编译缓存，减少重复占用。"}
              </Banner>

              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-micro font-semibold text-muted-foreground">{"1. 安装 sccache（Windows）"}</span>
                  <CopyButton size="compact" label="复制安装命令" onCopy={() => copySnippet(installCmd, "安装命令")} />
                </div>
                <CodeBlock text={installCmd} aria-label="安装 sccache 命令" />
              </div>

              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-micro font-semibold text-muted-foreground">{"2. 项目级 .cargo/config.toml 推荐配置"}</span>
                  <CopyButton size="compact" label="复制配置" onCopy={() => copySnippet(cargoConfigSnippet, ".cargo/config.toml")} />
                </div>
                <CodeBlock text={cargoConfigSnippet} aria-label="Cargo sccache 配置片段" />
              </div>

              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-micro font-semibold text-muted-foreground">{"3. 临时 PowerShell 会话环境变量"}</span>
                  <CopyButton size="compact" label="复制环境变量" onCopy={() => copySnippet(psSnippet, "PowerShell 环境变量")} />
                </div>
                <CodeBlock text={psSnippet} aria-label="PowerShell sccache 环境变量" />
              </div>
            </div>
          );
        })()}
      </Sheet>
    </div>
  );
}
