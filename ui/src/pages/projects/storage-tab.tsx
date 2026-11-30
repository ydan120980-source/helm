import { useCallback, useEffect, useMemo, useState } from "react";
import {
  IconAlertTriangle,
  IconFolder,
  IconGitBranch,
  IconLock,
  IconRefresh,
  IconTrash,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  CheckMark,
  EmptyState,
  IconButton,
  Marquee,
  SearchField,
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
  type ProjectEntry,
  type SharedCacheStatus,
  type StorageCleanResult,
  type StorageScanResult,
} from "@ui/data";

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
}: {
  project: ProjectEntry | null;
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
}) {
  const bridge = getProjectBridge();
  const storageSupported = Boolean(bridge?.storageInspect && bridge?.storageClean);

  const [categoryFilter, setCategoryFilter] = useState<CategoryFilter>("all");
  const [query, setQuery] = useState("");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [lastClean, setLastClean] = useState<StorageCleanResult | null>(null);

  useEffect(() => {
    setLastClean(null);
  }, [project?.id, scope]);

  useEffect(() => {
    if (!storage) {
      setSelectedIds(new Set());
      return;
    }
    const valid = new Set<string>();
    for (const g of storage.groups) {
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
  }, [storage]);

  const scopedGroups = useMemo(() => {
    if (!storage) return [];
    return storage.groups.filter(g => !focusWorktreeId || g.worktreeId === focusWorktreeId);
  }, [storage, focusWorktreeId]);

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
    if (!storage) return map;
    for (const group of storage.groups) {
      for (const artifact of group.artifacts) {
        map.set(artifact.id, {
          artifact,
          projectName: group.projectName,
          worktreeName: group.worktreeName,
        });
      }
    }
    return map;
  }, [storage]);

  const focusedGroupName = useMemo(() => {
    if (!focusWorktreeId || !storage) return null;
    const hit = storage.groups.find(g => g.worktreeId === focusWorktreeId);
    return hit ? (scope === "all" ? `${hit.projectName} / ${hit.worktreeName}` : hit.worktreeName) : null;
  }, [focusWorktreeId, storage, scope]);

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
      toast.show("该工作副本下没有可选的非占用编译产物。");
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
      if (result.skippedCount > 0 || result.failedCount > 0) {
        toast.show(
          `已清理 ${result.deletedCount} 项（释放 ${formatBytes(result.freedBytes)}），另有 ${result.skippedCount + result.failedCount} 项未清理`,
        );
      } else {
        toast.show(`已彻底清理 ${result.deletedCount} 项，释放 ${formatBytes(result.freedBytes)}`);
      }
    } catch (err) {
      toast.show(err instanceof Error ? err.message : "清理未完成，请重试。");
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

  return (
    <div className="pj-pane" data-projects-storage>
      <div className="pj-storage-canvas">
        <div className="pj-storage-inner">
          <header className="pj-storage-header">
            <h2 className="min-w-0 text-title font-semibold text-foreground">{"空间与产物"}</h2>
            <div className="flex shrink-0 flex-wrap items-center gap-2">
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

          {loading && !storage ? (
            <section className="pj-storage-panel" aria-label="产物空间概览">
              <div className="pj-storage-panel-bar">
                <div className="pj-storage-tabs" role="tablist" aria-label="切换空间扫描范围">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={scope === "project"}
                    data-selected={scope === "project" || undefined}
                    className="pj-storage-tab"
                    onClick={() => {
                      onClearFocusWorktree();
                      onScopeChange("project");
                    }}
                  >
                    <span>{project ? project.name : "当前项目"}</span>
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={scope === "all"}
                    data-selected={scope === "all" || undefined}
                    className="pj-storage-tab"
                    onClick={() => {
                      onClearFocusWorktree();
                      onScopeChange("all");
                    }}
                  >
                    <span>{"全部项目"}</span>
                    <span className="pj-storage-tab-count">{projectCount}</span>
                  </button>
                </div>
                <span className="text-micro text-muted-foreground">{"正在扫描…"}</span>
              </div>
              <div className="pj-storage-skeleton" aria-busy="true" aria-label="正在扫描构建产物">
                <div className="pj-storage-skeleton-bar" />
                <div className="pj-storage-skeleton-grid">
                  <div className="pj-storage-skeleton-block" />
                  <div className="pj-storage-skeleton-block" />
                </div>
              </div>
            </section>
          ) : storage ? (
            <>
              {/* Panel 1: Single white editorial overview card — split-tone hero, proportional bar, hairline 3-col dot metrics */}
              <section className="pj-storage-panel" aria-label="产物空间概览">
                <div className="pj-storage-overview">
                  <div className="pj-storage-overview-top">
                    <div className="pj-storage-hero-left">
                      <div className="pj-storage-eyebrow">
                        <span>
                          {focusedGroupName
                            ? `${focusedGroupName} 产物总计`
                            : `产物总计 · ${storage.scannedProjects} 个项目 · ${storage.scannedWorktrees} 个副本`}
                        </span>
                        {focusedGroupName ? (
                          <button
                            type="button"
                            className="pj-pill pj-pill-head cursor-pointer"
                            onClick={onClearFocusWorktree}
                            title="点击返回查看全部副本"
                          >
                            <span>{"仅看副本：" + focusedGroupName + " ×"}</span>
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
                    </div>

                    <div className="pj-storage-hero-right">
                      <div className="pj-storage-tabs" role="tablist" aria-label="切换空间扫描范围">
                        <button
                          type="button"
                          role="tab"
                          aria-selected={scope === "project"}
                          data-selected={scope === "project" || undefined}
                          className="pj-storage-tab"
                          onClick={() => {
                            onClearFocusWorktree();
                            onScopeChange("project");
                          }}
                        >
                          <span>{project ? project.name : "当前项目"}</span>
                          {scope === "project" ? (
                            <span className="pj-storage-tab-count">{storage.scannedWorktrees + " 副本"}</span>
                          ) : null}
                        </button>
                        <button
                          type="button"
                          role="tab"
                          aria-selected={scope === "all"}
                          data-selected={scope === "all" || undefined}
                          className="pj-storage-tab"
                          onClick={() => {
                            onClearFocusWorktree();
                            onScopeChange("all");
                          }}
                        >
                          <span>{"全部项目"}</span>
                          <span className="pj-storage-tab-count">{projectCount}</span>
                        </button>
                      </div>
                    </div>
                  </div>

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
                            <span className="font-mono tabular-nums">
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
                </div>
              </section>

              {/* Panel 2: Unified Category Tabs + Ruler Divider + Flat Grouped List (Image 3 rhythm) */}
              <section className="pj-storage-panel" aria-label="产物目录清单">
                <div className="pj-storage-panel-bar">
                  <div className="pj-storage-tabs" role="tablist" aria-label="按产物类别筛选">
                    <button
                      type="button"
                      role="tab"
                      aria-selected={categoryFilter === "all"}
                      data-selected={categoryFilter === "all" || undefined}
                      className="pj-storage-tab"
                      onClick={() => setCategoryFilter("all")}
                    >
                      <span>{"全部"}</span>
                      <span className="pj-storage-tab-count">{scopedArtifacts.length}</span>
                    </button>
                    {CATEGORY_ORDER.map(cat => (
                      <button
                        key={cat}
                        type="button"
                        role="tab"
                        aria-selected={categoryFilter === cat}
                        data-selected={categoryFilter === cat || undefined}
                        className="pj-storage-tab"
                        onClick={() => setCategoryFilter(cat)}
                      >
                        <span>{CATEGORY_LABELS[cat]}</span>
                        <span className="pj-storage-tab-count">{scopedStats.byCategoryCount[cat]}</span>
                      </button>
                    ))}
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <div className="w-44 min-w-0">
                      <SearchField
                        value={query}
                        onChange={setQuery}
                        placeholder="搜索目录或副本…"
                        variant="filled"
                        aria-label="搜索产物目录或工作副本"
                      />
                    </div>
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
                              {group.branch ? (
                                <span className="pj-pill pj-pill-branch">
                                  <IconGitBranch size={11} className="shrink-0" aria-hidden="true" />
                                  <span>{group.branch}</span>
                                </span>
                              ) : null}
                            </div>
                            <div className="flex shrink-0 items-center gap-1.5">
                              <span className="font-mono text-caption font-medium text-muted-foreground tabular-nums">
                                {formatBytes(group.totalBytes)}
                              </span>
                              {selectableBuilds.length > 0 ? (
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  onClick={() => selectGroupBuilds(group.artifacts)}
                                >
                                  {allGroupBuildsSelected ? "取消本副本" : "选本副本编译产物"}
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
                                        {art.inUseReason ? (
                                          <>
                                            <span>{"·"}</span>
                                            <span className="truncate">{art.inUseReason}</span>
                                          </>
                                        ) : null}
                                      </div>
                                    </div>

                                    <span className="shrink-0 font-mono text-caption font-semibold text-foreground tabular-nums">
                                      {formatBytes(art.sizeBytes) + (art.truncated ? "+" : "")}
                                    </span>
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
                            : "已扫描的项目与并行工作副本下没有发现可清理的构建或依赖产物目录。"
                        }
                      />
                    </div>
                  )}
                </div>
              </section>

              {/* Footer Metadata Strip: Read-only Local Shared Caches */}
              {storage.sharedCaches.length > 0 ? (
                <footer className="pj-storage-caches" aria-label="本机公共缓存只读监测">
                  <span className="text-micro font-semibold text-muted-foreground">
                    {"本机公共缓存 · 只读"}
                  </span>
                  <div className="pj-storage-cache-strip">
                    {storage.sharedCaches.map(cache => (
                      <div
                        key={cache.id}
                        className="pj-storage-cache-cell"
                        title={cache.path ? `${cache.hint}\n路径：${cache.path}` : cache.hint}
                      >
                        <div className="flex items-center gap-1.5">
                          <span
                            className="pj-status-dot"
                            data-tone={CACHE_DOT_TONE[cache.status]}
                            aria-hidden="true"
                          />
                          <span className="truncate text-micro text-muted-foreground">{cache.label}</span>
                        </div>
                        <span className="font-mono text-caption font-semibold text-foreground tabular-nums">
                          {cache.sizeBytes !== null
                            ? formatBytes(cache.sizeBytes) + (cache.truncated ? "+" : "")
                            : CACHE_STATUS_TEXT[cache.status]}
                        </span>
                      </div>
                    ))}
                  </div>
                </footer>
              ) : null}
            </>
          ) : scope === "project" && !project ? (
            <div className="pj-storage-panel p-8">
              <EmptyState message="请先添加或选择一个本地项目，再扫描项目与并行工作副本内的构建产物。" />
            </div>
          ) : (
            <div className="pj-storage-panel p-8">
              <EmptyState
                message="点击「重新扫描」按需盘点当前项目及并行工作副本的构建产物占用。"
                action={
                  <Button variant="primary" size="compact" leadingIcon={IconRefresh} onClick={onRefresh}>
                    {"开始扫描"}
                  </Button>
                }
              />
            </div>
          )}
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
              {`共选中 ${selectedEntries.length} 个目录，预计立即释放 ${formatBytes(selectedBytes)}。清理前会自动复核占用状态与目录边界，跳过链接目录与被占用项。`}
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
              <span className="shrink-0 font-mono text-caption font-semibold text-foreground tabular-nums">
                {formatBytes(artifact.sizeBytes) + (artifact.truncated ? "+" : "")}
              </span>
            </div>
          ))}
        </div>
      </Sheet>
    </div>
  );
}
