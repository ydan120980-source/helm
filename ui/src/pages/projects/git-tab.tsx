import { useEffect, useMemo, useState } from "react";
import { IconDatabase, IconFolder, IconGitBranch, IconTrash } from "@tabler/icons-react";
import {
  AgentMark,
  Banner,
  Button,
  CopyButton,
  EmptyState,
  FileMark,
  FileTree,
  GitGraph,
  IconButton,
  Marquee,
  OpenWithMenu,
  SearchField,
  Segmented,
  SplitDiff,
  SplitPane,
  firstDiffLine,
  formatBytes,
  splitDiffByFile,
  toast,
  type FileTreeEntry,
} from "@ui/kit";
import {
  OVERALL_STATUS_LABELS,
  getProjectBridge,
  matchWorktreeSessions,
  normalizePathKey,
  projectErrorMessage,
  statusPillClass,
  useSessionsHost,
  type GitCommitDetail,
  type GitFileDiff,
  type GitState,
  type GitWorktreeConflict,
  type GitWorktreeInfo,
  type ProjectEntry,
  type ProjectGovernanceState,
  type SessionRow,
} from "@ui/data";

export type GitSubView = "graph" | "changes" | "worktrees";

interface MatrixWorktreeCell {
  wt: GitWorktreeInfo;
  isUnmerged: boolean;
  isDirty: boolean;
  isBranchChanged: boolean;
  agents: string[];
}

interface MatrixFileRow {
  file: string;
  primaryKind: GitWorktreeConflict["kind"];
  severity: GitWorktreeConflict["severity"];
  pairKeys: Set<string>;
  cells: MatrixWorktreeCell[];
}

interface MatrixPairFilter {
  key: string;
  label: string;
  severity: GitWorktreeConflict["severity"];
  fileCount: number;
}

export function GitTab({
  project,
  git,
  governance = null,
  onOpenGovernance,
  loading,
  error,
  subView,
  onSubViewChange,
  worktreeId,
  onWorktreeChange,
  branchFilter,
  onBranchFilterChange,
  query,
  onQueryChange,
  focusCommitHash,
  onReloadGit,
  onOpenFolder,
  storageByWorktreeId,
  storageScanning,
  onScanStorage,
  onOpenStorage,
  onWorktreeRemoved,
  active = true,
}: {
  project: ProjectEntry;
  git: GitState | null;
  governance?: ProjectGovernanceState | null;
  onOpenGovernance?: () => void;
  loading: boolean;
  error: string;
  subView: GitSubView;
  onSubViewChange: (view: GitSubView) => void;
  worktreeId: string | null;
  onWorktreeChange: (wtId: string | null) => void;
  branchFilter: string | null;
  onBranchFilterChange: (br: string | null) => void;
  query: string;
  onQueryChange: (q: string) => void;
  focusCommitHash?: string | null;
  onReloadGit: (opts?: { wtId?: string | null; br?: string | null; q?: string }) => Promise<void>;
  onOpenFolder: (wtId?: string | null) => void;
  storageByWorktreeId?: Record<string, number> | null;
  storageScanning?: boolean;
  onScanStorage?: () => void;
  onOpenStorage?: (wtId: string | null) => void;
  onWorktreeRemoved?: () => void;
  active?: boolean;
}) {
  const bridge = getProjectBridge();
  const sessionsHost = useSessionsHost(active);
  const allSessions = (sessionsHost.get().all?.sessions ?? sessionsHost.get().list?.sessions ?? []) as SessionRow[];

  const [selectedHash, setSelectedHash] = useState<string | null>(focusCommitHash ?? null);
  const [commitDetail, setCommitDetail] = useState<GitCommitDetail | null>(null);
  const [commitLoading, setCommitLoading] = useState(false);
  const [selectedCommitFile, setSelectedCommitFile] = useState<string | null>(null);
  const [commitFileDiff, setCommitFileDiff] = useState<GitFileDiff | null>(null);

  const [changesPaneMode, setChangesPaneMode] = useState<"changes" | "stash">("changes");
  const [selectedFile, setSelectedFile] = useState<{ path: string; staged: boolean } | null>(null);
  const [fileDiff, setFileDiff] = useState<GitFileDiff | null>(null);
  const [fileDiffLoading, setFileDiffLoading] = useState(false);

  const [wtFilterMode, setWtFilterMode] = useState<"all" | "dirty" | "conflict">("all");
  const [wtQuery, setWtQuery] = useState("");
  const [selectedPairKey, setSelectedPairKey] = useState<string>("all");
  const [removedWtHint, setRemovedWtHint] = useState<{ name: string; bytes: number } | null>(null);

  useEffect(() => {
    if (!active) return;
    void sessionsHost.ensure("all");
  }, [active, sessionsHost]);

  useEffect(() => {
    setSelectedHash(focusCommitHash ?? null);
    setCommitDetail(null);
    setSelectedCommitFile(null);
    setCommitFileDiff(null);
    setSelectedFile(null);
    setFileDiff(null);
    setSelectedPairKey("all");
    setRemovedWtHint(null);
  }, [project.id, focusCommitHash]);

  useEffect(() => {
    if (!git?.isGit) return;
    if (focusCommitHash) {
      setSelectedHash(focusCommitHash);
    } else if (git.commits.length && (!selectedHash || !git.commits.some(c => c.hash === selectedHash))) {
      setSelectedHash(git.commits[0].hash);
    }
    if (git.changes.length && (!selectedFile || !git.changes.some(c => c.path === selectedFile.path))) {
      const first = git.changes[0];
      setSelectedFile({ path: first.path, staged: first.staged && !first.unstaged });
    }
  }, [git, focusCommitHash, selectedHash, selectedFile]);

  useEffect(() => {
    if (!bridge || !git?.isGit || !selectedHash) return;
    let cancelled = false;
    setCommitLoading(true);
    setCommitFileDiff(null);
    void bridge.gitCommit(project.id, selectedHash, worktreeId).then(reply => {
      if (cancelled) return;
      setCommitLoading(false);
      if (reply.ok) {
        setCommitDetail(reply.detail);
        setSelectedCommitFile(reply.detail.files[0]?.path ?? null);
      } else {
        setCommitDetail(null);
        setSelectedCommitFile(null);
      }
    });
    return () => { cancelled = true; };
  }, [bridge, git?.isGit, project.id, selectedHash, worktreeId]);

  // If the selected file in a commit was truncated or omitted from the whole-commit diff, load its exact diff on demand.
  useEffect(() => {
    setCommitFileDiff(null);
    if (!bridge || !commitDetail || !selectedCommitFile) return;
    const perFile = splitDiffByFile(commitDetail.diff);
    const key = selectedCommitFile.replaceAll("\\", "/");
    const slice = perFile.get(key);
    if (slice && slice.includes("@@") && !commitDetail.truncated) return;
    let cancelled = false;
    void bridge.gitDiff(project.id, selectedCommitFile, { worktreeId, commit: commitDetail.hash }).then(reply => {
      if (cancelled) return;
      if (reply.ok && reply.diff.diff.trim()) {
        setCommitFileDiff(reply.diff);
      }
    });
    return () => { cancelled = true; };
  }, [bridge, project.id, commitDetail, selectedCommitFile, worktreeId]);

  useEffect(() => {
    if (!bridge || !git?.isGit || !selectedFile) return;
    let cancelled = false;
    setFileDiffLoading(true);
    void bridge.gitDiff(project.id, selectedFile.path, { worktreeId, staged: selectedFile.staged }).then(reply => {
      if (cancelled) return;
      setFileDiffLoading(false);
      if (reply.ok) setFileDiff(reply.diff);
      else setFileDiff(null);
    });
    return () => { cancelled = true; };
  }, [bridge, git?.isGit, project.id, selectedFile, worktreeId]);

  const activeWorktree = useMemo(
    () => git?.worktrees.find(w => w.id === (worktreeId ?? git.activeWorktreeId)) ?? git?.worktrees[0] ?? null,
    [git, worktreeId],
  );

  const openSessionInReader = (session: SessionRow) => {
    sessionsHost.read(session);
    window.appShell?.navigate("sessions");
  };

  const openFileInApp = async (appId: string, relPath?: string | null, opts?: { wtId?: string | null; line?: number | null }) => {
    const wt = opts?.wtId ?? worktreeId ?? activeWorktree?.id ?? null;
    if (!bridge?.openWith) {
      if (appId === "explorer") onOpenFolder(wt);
      else toast.show("请在桌面端中使用本机编辑器打开方式", { tone: "warn" });
      return;
    }
    const reply = await bridge.openWith(project.id, appId, {
      relPath: relPath ?? null,
      worktreeId: wt,
      line: opts?.line ?? null,
    });
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error, "无法使用该方式打开目标"), { tone: "warn" });
    }
  };

  const commitRelatedSessions = useMemo(() => {
    if (!commitDetail || !allSessions.length) return [];
    const commitMs = Date.parse(commitDetail.date);
    if (Number.isNaN(commitMs)) return [];
    const roots = [project.root, ...project.worktreePaths, ...(project.aliasPaths ?? [])].map(normalizePathKey).filter(Boolean);
    const WINDOW_MS = 45 * 60 * 1000;
    return allSessions
      .filter(s => {
        const ck = normalizePathKey(s.cwd);
        if (!ck || !roots.some(r => ck === r || ck.startsWith(r + "/"))) return false;
        const startMs = Date.parse(s.start);
        const endMs = Date.parse(s.end);
        if (Number.isNaN(startMs) || Number.isNaN(endMs)) return false;
        return commitMs >= startMs - WINDOW_MS && commitMs <= endMs + WINDOW_MS;
      })
      .sort((a, b) => {
        const da = Math.abs(Date.parse(a.end) - commitMs);
        const db = Math.abs(Date.parse(b.end) - commitMs);
        return da - db;
      })
      .slice(0, 3);
  }, [commitDetail, allSessions, project.root, project.worktreePaths, project.aliasPaths]);

  const handleRemoveWorktree = async (wt: GitWorktreeInfo, force = false) => {
    if (!bridge) return;
    const reply = await bridge.worktreeRemove(project.id, wt.id, force);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error) + (wt.dirtyFiles.length && !force ? "（工作区有未提交修改）" : ""), { tone: "warn" });
      return;
    }
    const prevBytes = storageByWorktreeId?.[wt.id] ?? 0;
    toast.show(
      prevBytes > 0
        ? `已移除工作树：${wt.name}（原检测到 ${formatBytes(prevBytes)} 构建产物，建议复查空间占用）`
        : "已移除工作树：" + wt.name,
    );
    setRemovedWtHint({ name: wt.name, bytes: prevBytes });
    onWorktreeRemoved?.();
    const nextWt = worktreeId === wt.id ? (git?.worktrees[0]?.id ?? null) : worktreeId;
    onWorktreeChange(nextWt);
    await onReloadGit({ wtId: nextWt });
  };

  const commitFileEntries = useMemo<FileTreeEntry[]>(() => {
    if (!commitDetail) return [];
    return commitDetail.files.map(f => ({
      path: f.path,
      status: f.status,
      added: f.added,
      removed: f.removed,
    }));
  }, [commitDetail]);

  const selectedCommitFileEntry = useMemo(
    () => commitDetail?.files.find(f => f.path === selectedCommitFile) ?? null,
    [commitDetail, selectedCommitFile],
  );

  const selectedWorkingChange = useMemo(
    () => git?.changes.find(c =>
      c.path === selectedFile?.path && (selectedFile?.staged ? c.staged : (c.unstaged || c.status === "untracked" || c.status === "unmerged"))
    ) ?? git?.changes.find(c => c.path === selectedFile?.path) ?? null,
    [git, selectedFile],
  );

  const groupedChangeTrees = useMemo(() => {
    if (!git) return [];
    return [
      { key: "unmerged", title: "合并冲突", items: git.changes.filter(c => c.status === "unmerged"), staged: false },
      { key: "staged", title: "已暂存 (Staged)", items: git.changes.filter(c => c.staged && c.status !== "unmerged"), staged: true },
      { key: "unstaged", title: "工作区改动", items: git.changes.filter(c => c.unstaged && c.status !== "unmerged" && c.status !== "untracked"), staged: false },
      { key: "untracked", title: "未跟踪文件", items: git.changes.filter(c => c.status === "untracked"), staged: false },
    ]
      .filter(g => g.items.length > 0)
      .map(g => ({
        ...g,
        entries: g.items.map<FileTreeEntry>(c => ({
          path: c.path,
          status: c.status,
          added: c.added,
          removed: c.removed,
          staged: g.staged,
        })),
      }));
  }, [git]);

  const filteredWorktrees = useMemo(() => {
    const list = git?.worktrees ?? [];
    const q = wtQuery.trim().toLowerCase();
    return list.filter(wt => {
      if (wtFilterMode === "dirty" && wt.dirtyFiles.length === 0) return false;
      if (wtFilterMode === "conflict" && !git?.conflicts.some(c => c.worktreeIds.includes(wt.id)) && wt.unmergedFiles.length === 0) return false;
      if (!q) return true;
      return (
        wt.name.toLowerCase().includes(q) ||
        (wt.branch ?? "").toLowerCase().includes(q) ||
        wt.path.toLowerCase().includes(q)
      );
    });
  }, [git, wtFilterMode, wtQuery]);

  // Build structured File × Worktree × Agent Conflict Matrix
  const conflictMatrix = useMemo(() => {
    const wts = git?.worktrees ?? [];
    const conflicts = git?.conflicts ?? [];
    const wtById = new Map(wts.map(w => [w.id, w]));
    const agentsByWtId = new Map<string, string[]>();
    for (const wt of wts) {
      const matched = matchWorktreeSessions(wt.path, allSessions);
      agentsByWtId.set(wt.id, [...new Set(matched.map(s => s.agent))].slice(0, 3));
    }

    const fileMap = new Map<string, {
      file: string;
      primaryKind: GitWorktreeConflict["kind"];
      severity: GitWorktreeConflict["severity"];
      wtIds: Set<string>;
      pairKeys: Set<string>;
    }>();
    const pairMap = new Map<string, MatrixPairFilter>();
    const anomalies: GitWorktreeConflict[] = [];

    for (const c of conflicts) {
      if (!c.files.length) {
        anomalies.push(c);
        continue;
      }
      const sortedIds = [...c.worktreeIds].sort();
      const pairKey = sortedIds.join(":");
      if (sortedIds.length >= 2) {
        const names = sortedIds.map(id => wtById.get(id)?.name ?? id.slice(0, 6)).join(" ↔ ");
        const existingPair = pairMap.get(pairKey);
        if (!existingPair) {
          pairMap.set(pairKey, {
            key: pairKey,
            label: names,
            severity: c.severity,
            fileCount: c.files.length,
          });
        } else {
          if (c.severity === "error") existingPair.severity = "error";
          existingPair.fileCount = Math.max(existingPair.fileCount, c.files.length);
        }
      }

      for (const file of c.files) {
        const existing = fileMap.get(file);
        if (!existing) {
          const created = {
            file,
            primaryKind: c.kind,
            severity: c.severity,
            wtIds: new Set<string>(c.worktreeIds),
            pairKeys: new Set<string>(sortedIds.length >= 2 ? [pairKey] : []),
          };
          fileMap.set(file, created);
        } else {
          if (c.severity === "error") {
            existing.severity = "error";
            existing.primaryKind = c.kind;
          }
          for (const id of c.worktreeIds) existing.wtIds.add(id);
          if (sortedIds.length >= 2) existing.pairKeys.add(pairKey);
        }
      }
    }

    const fileRows: MatrixFileRow[] = [...fileMap.values()]
      .map(entry => {
        const cells: MatrixWorktreeCell[] = [];
        for (const wtId of entry.wtIds) {
          const wt = wtById.get(wtId);
          if (!wt) continue;
          const isUnmerged = wt.unmergedFiles.includes(entry.file);
          const isDirty = wt.dirtyFiles.includes(entry.file);
          const isBranchChanged = wt.baseChangedFiles.includes(entry.file);
          cells.push({
            wt,
            isUnmerged,
            isDirty,
            isBranchChanged,
            agents: agentsByWtId.get(wt.id) ?? [],
          });
        }
        return {
          file: entry.file,
          primaryKind: entry.primaryKind,
          severity: entry.severity,
          pairKeys: entry.pairKeys,
          cells,
        };
      })
      .sort((a, b) => (a.severity === b.severity ? a.file.localeCompare(b.file) : a.severity === "error" ? -1 : 1));

    const pairs = [...pairMap.values()].sort((a, b) =>
      a.severity === b.severity ? b.fileCount - a.fileCount : a.severity === "error" ? -1 : 1,
    );
    const directCount = fileRows.filter(r => r.severity === "error").length;
    const branchCount = fileRows.filter(r => r.severity !== "error").length;

    return { fileRows, pairs, anomalies, directCount, branchCount };
  }, [git, allSessions]);

  const visibleMatrixRows = useMemo(() => {
    if (selectedPairKey === "all") return conflictMatrix.fileRows;
    return conflictMatrix.fileRows.filter(r => r.pairKeys.has(selectedPairKey));
  }, [conflictMatrix.fileRows, selectedPairKey]);

  const jumpToWorktreeFileDiff = (wtId: string, filePath: string) => {
    onWorktreeChange(wtId);
    setSelectedFile({ path: filePath, staged: false });
    setChangesPaneMode("changes");
    onSubViewChange("changes");
    void onReloadGit({ wtId });
  };

  if (error) {
    return (
      <div className="pj-pane-scroll p-4" data-project-git={project.id}>
        <Banner
          tone="error"
          title="无法读取 Git 状态"
          action={<Button variant="secondary" size="compact" onClick={() => void onReloadGit()}>{"重试"}</Button>}
        >
          {error}
        </Banner>
      </div>
    );
  }

  if (loading && !git) {
    return (
      <div className="pj-skeleton" data-project-git={project.id} aria-busy="true">
        <div className="pj-skeleton-bar" />
        <div className="pj-skeleton-grid">
          <div className="pj-skeleton-block" />
          <div className="pj-skeleton-block" />
        </div>
        <span className="text-caption text-muted-foreground">{"正在读取 Git 提交图谱、分支与 Worktree 冲突状态…"}</span>
      </div>
    );
  }

  if (!git || !git.isGit) {
    return (
      <div className="pj-pane-scroll p-4" data-project-git={project.id}>
        <EmptyState
          message="当前项目目录不是 Git 仓库（未找到 .git）。"
          action={<Button variant="secondary" size="compact" onClick={() => onOpenFolder(null)}>{"打开目录"}</Button>}
        />
      </div>
    );
  }

  const totalDirty = git.changes.length;
  const conflictCount = git.conflicts.length;

  return (
    <div className="pj-subpage" data-project-git={project.id}>
      <div className="pj-subbar" data-project-git-nav>
        <Segmented
          size="compact"
          value={subView}
          onChange={next => onSubViewChange(next as GitSubView)}
          aria-label="Git 功能视图"
          items={[
            { value: "graph", label: `Commit 树 (${git.commits.length})` },
            { value: "changes", label: `工作区变更 (${totalDirty})` },
            {
              value: "worktrees",
              label: conflictCount > 0
                ? `Worktree 与冲突 (${git.worktrees.length} · ⚠${conflictCount})`
                : `Worktree 与冲突 (${git.worktrees.length})`,
            },
          ]}
        />
      </div>
      {subView === "graph" ? (
        <SplitPane
          direction="vertical"
          initialSize={0.46}
          minFirst={170}
          minSecond={220}
          storageKey="qd.projects.git.vsplit.v1"
          ariaLabel="调整提交树与文件差异上下高度"
          first={
            <div className="pj-pane">
              <div className="pj-subbar">
                <div className="flex min-w-0 items-center gap-2">
                  <span className="truncate text-caption font-semibold text-foreground">
                    {branchFilter ? `提交树 · ${branchFilter}` : "全部分支提交图谱"}
                  </span>
                  <span className="text-micro text-muted-foreground tabular-nums">{git.commits.length + " 条提交"}</span>
                  {branchFilter ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      onClick={() => {
                        onBranchFilterChange(null);
                        void onReloadGit({ br: null });
                      }}
                    >
                      {"看全部分支"}
                    </Button>
                  ) : null}
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <div className="w-52 min-w-0">
                    <SearchField
                      value={query}
                      onChange={val => {
                        onQueryChange(val);
                        if (!val) void onReloadGit({ q: "" });
                      }}
                      placeholder="搜提交说明 / SHA…"
                      variant="filled"
                      aria-label="搜索提交"
                    />
                  </div>
                  <Button variant="secondary" size="compact" loading={loading} onClick={() => void onReloadGit({ q: query })}>
                    {"刷新树"}
                  </Button>
                </div>
              </div>
              <div className="min-h-0 flex-1 overflow-hidden">
                <GitGraph
                  commits={git.commits}
                  selectedHash={selectedHash}
                  onSelect={hash => setSelectedHash(hash)}
                />
              </div>
            </div>
          }
          second={
            commitLoading ? (
              <div className="pj-pane items-center justify-center p-4">
                <EmptyState message="正在加载提交文件与 Diff…" />
              </div>
            ) : commitDetail ? (
              <SplitPane
                direction="horizontal"
                initialSize={272}
                minFirst={200}
                minSecond={400}
                storageKey="qd.projects.git.hsplit.v1"
                ariaLabel="调整提交文件树与并排 Diff 宽度"
                first={
                  <div className="pj-pane">
                    <div className="pj-commit-meta">
                      <div className="flex min-w-0 items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <code className="pj-pill pj-pill-head font-mono">{commitDetail.shortHash}</code>
                          <CopyButton
                            label="复制 SHA"
                            size="compact"
                            onCopy={async () => {
                              if (window.usageBridge?.copyText) {
                                await window.usageBridge.copyText(commitDetail.hash);
                                return true;
                              }
                              return false;
                            }}
                          />
                        </div>
                        <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                          {commitDetail.date.slice(0, 16).replace("T", " ")}
                        </span>
                      </div>
                      <span className="truncate text-caption font-semibold text-foreground" title={commitDetail.subject}>
                        {commitDetail.subject}
                      </span>
                      <span
                        className="truncate text-micro text-muted-foreground"
                        title={commitDetail.author + " · " + commitDetail.files.length + " 个文件改动"}
                      >
                        {commitDetail.author + " · " + commitDetail.files.length + " 个文件改动"}
                      </span>
                      {commitRelatedSessions.length > 0 ? (
                        <div className="mt-1 flex flex-wrap items-center gap-1" data-commit-sessions>
                          <span className="text-micro text-muted-foreground">{"关联会话"}</span>
                          {commitRelatedSessions.map(s => {
                            const localClock = Number.isFinite(Date.parse(s.end))
                              ? new Date(s.end).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })
                              : s.end.slice(11, 16);
                            const sTitle = sessionsHost.labels()[s.key]?.alias || s.title || s.subagentRole || localClock;
                            return (
                              <button
                                key={s.key}
                                type="button"
                                className="pj-wt-agent-chip"
                                title={"回溯对话：" + sTitle}
                                onClick={() => openSessionInReader(s)}
                              >
                                <AgentMark agent={s.agent} variant="icon" size={12} />
                                <span className="max-w-36 truncate">{sTitle}</span>
                              </button>
                            );
                          })}
                        </div>
                      ) : null}
                    </div>
                    <div className="pj-pane-scroll px-1.5 py-1.5">
                      <FileTree
                        entries={commitFileEntries}
                        selectedPath={selectedCommitFile}
                        onSelect={entry => setSelectedCommitFile(entry.path)}
                        renderActions={entry => (
                          <OpenWithMenu
                            iconOnly
                            targetKind="file"
                            title={"打开方式：" + entry.path}
                            onOpen={appId => openFileInApp(appId, entry.path)}
                          />
                        )}
                        keyPrefix={`commit:${commitDetail.hash}:`}
                        ariaLabel="提交变更文件树"
                        emptyMessage="此提交没有文件改动。"
                      />
                    </div>
                  </div>
                }
                second={
                  <div className="pj-pane p-2">
                    <SplitDiff
                      text={commitFileDiff ? commitFileDiff.diff : commitDetail.diff}
                      filePath={selectedCommitFile}
                      added={selectedCommitFileEntry?.added}
                      removed={selectedCommitFileEntry?.removed}
                      title={selectedCommitFile ?? `${commitDetail.shortHash} · Diff`}
                      truncated={commitFileDiff ? commitFileDiff.truncated : commitDetail.truncated}
                      actions={selectedCommitFile ? (
                        <OpenWithMenu
                          targetKind="file"
                          onOpen={appId => openFileInApp(appId, selectedCommitFile, {
                            line: firstDiffLine(commitFileDiff ? commitFileDiff.diff : (splitDiffByFile(commitDetail.diff).get(selectedCommitFile.replaceAll("\\", "/")) ?? commitDetail.diff)),
                          })}
                        />
                      ) : undefined}
                    />
                  </div>
                }
              />
            ) : (
              <div className="pj-pane items-center justify-center p-4">
                <EmptyState message="在上方提交图中点击任意提交查看文件树与并排 Diff。" />
              </div>
            )
          }
        />
      ) : null}

      {subView === "changes" ? (
        <SplitPane
          direction="horizontal"
          initialSize={276}
          minFirst={200}
          minSecond={400}
          storageKey="qd.projects.changes.v1"
          ariaLabel="调整工作区文件树与实时 Diff 宽度"
          first={
            <div className="pj-pane">
              <div className="pj-subbar">
                <Segmented
                  size="compact"
                  value={changesPaneMode}
                  onChange={setChangesPaneMode}
                  aria-label="变更与暂存视图"
                  items={[
                    { value: "changes", label: `改动 (${totalDirty})` },
                    { value: "stash", label: `Stash (${git.stashes.length})` },
                  ]}
                />
              </div>
              <div className="pj-pane-scroll p-2">
                {changesPaneMode === "changes" && governance?.liveViolations?.length ? (
                  <div className="mb-2">
                    <Banner
                      tone="error"
                      title={`审写分离预警：${governance.liveViolations.length} 处受保护/越界改动`}
                      action={onOpenGovernance ? <Button variant="secondary" size="compact" onClick={onOpenGovernance}>{"查看治理"}</Button> : undefined}
                    >
                      {governance.liveViolations.slice(0, 3).map(v => v.path).join("、")}
                    </Banner>
                  </div>
                ) : null}
                {changesPaneMode === "changes" ? (
                  groupedChangeTrees.length ? (
                    <div className="flex flex-col gap-2">
                      {groupedChangeTrees.map(group => (
                        <div key={group.key} className="flex flex-col gap-0.5">
                          <span className="px-2 py-0.5 text-micro font-semibold text-muted-foreground">
                            {group.title + " (" + group.items.length + ")"}
                          </span>
                          <FileTree
                            entries={group.entries}
                            selectedPath={selectedFile?.path ?? null}
                            selectedStaged={Boolean(selectedFile?.staged)}
                            onSelect={entry => setSelectedFile({ path: entry.path, staged: Boolean(entry.staged) })}
                            renderActions={entry => (
                              <OpenWithMenu
                                iconOnly
                                targetKind="file"
                                title={"打开方式：" + entry.path}
                                onOpen={appId => openFileInApp(appId, entry.path)}
                              />
                            )}
                            keyPrefix={`wt:${group.key}:`}
                            ariaLabel={group.title}
                          />
                        </div>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="当前 Worktree 工作区非常干净，没有未提交修改。" />
                  )
                ) : git.stashes.length ? (
                  <div className="flex min-w-0 flex-col gap-1.5">
                    {git.stashes.map(st => (
                      <div key={st.ref} className="min-w-0 overflow-hidden rounded-lg bg-surface-1 px-2.5 py-2 text-caption" data-stash-card>
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <code className="shrink-0 font-mono text-micro text-muted-foreground">{st.ref}</code>
                          <span className="truncate text-micro text-muted-foreground tabular-nums">{st.date?.slice(0, 16).replace("T", " ") ?? ""}</span>
                        </div>
                        <Marquee text={st.message} className="pt-1 text-foreground" />
                        {st.branch ? (
                          <div className="mt-1 flex min-w-0">
                            <span className="pj-pill pj-pill-branch max-w-full" title={st.branch} data-stash-branch>
                              <span className="truncate">{st.branch}</span>
                            </span>
                          </div>
                        ) : null}
                      </div>
                    ))}
                  </div>
                ) : (
                  <EmptyState message="当前仓库没有 stash 记录。" />
                )}
              </div>
            </div>
          }
          second={
            <div className="pj-pane p-2">
              {fileDiffLoading ? (
                <div className="pj-pane items-center justify-center p-4">
                  <EmptyState message="正在读取文件 Diff…" />
                </div>
              ) : fileDiff ? (
                <SplitDiff
                  text={fileDiff.diff}
                  filePath={fileDiff.path}
                  added={selectedWorkingChange?.added}
                  removed={selectedWorkingChange?.removed}
                  title={fileDiff.path}
                  truncated={fileDiff.truncated}
                  actions={
                    <OpenWithMenu
                      targetKind="file"
                      onOpen={appId => openFileInApp(appId, fileDiff.path, { line: firstDiffLine(fileDiff.diff) })}
                    />
                  }
                />
              ) : (
                <div className="pj-pane items-center justify-center p-4">
                  <EmptyState message="从左侧文件树选择文件查看工作区实时 Diff。" />
                </div>
              )}
            </div>
          }
        />
      ) : null}

      {subView === "worktrees" ? (
        <SplitPane
          direction="horizontal"
          initialSize={0.48}
          minFirst={300}
          minSecond={320}
          storageKey="qd.projects.wt.v1"
          ariaLabel="调整并行 Worktree 与多 Agent 冲突矩阵宽度"
          first={
            <div className="pj-pane">
              <div className="pj-subbar">
                <Segmented
                  size="compact"
                  value={wtFilterMode}
                  onChange={setWtFilterMode}
                  aria-label="筛选工作树状态"
                  items={[
                    { value: "all", label: `全部 (${git.worktrees.length})` },
                    { value: "dirty", label: "有改动" },
                    { value: "conflict", label: "有冲突" },
                  ]}
                />
                <div className="flex min-w-44 flex-1 items-center justify-end gap-1.5">
                  <div className="min-w-0 flex-1">
                    <SearchField
                      value={wtQuery}
                      onChange={setWtQuery}
                      placeholder="搜分支 / 路径…"
                      variant="filled"
                      aria-label="搜索 Worktree"
                    />
                  </div>
                  {onScanStorage ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      leadingIcon={IconDatabase}
                      loading={Boolean(storageScanning)}
                      onClick={onScanStorage}
                    >
                      {"产物占用"}
                    </Button>
                  ) : null}
                </div>
              </div>
              <div className="pj-pane-scroll p-2.5">
                {removedWtHint ? (
                  <div className="mb-2">
                    <Banner
                      tone="info"
                      title={`已移除并行工作树「${removedWtHint.name}」`}
                      action={
                        <div className="flex items-center gap-1">
                          {onOpenStorage ? (
                            <Button
                              variant="secondary"
                              size="compact"
                              leadingIcon={IconDatabase}
                              onClick={() => {
                                setRemovedWtHint(null);
                                onOpenStorage(null);
                              }}
                            >
                              {"去空间与产物核查"}
                            </Button>
                          ) : null}
                          <Button variant="ghost" size="compact" onClick={() => setRemovedWtHint(null)}>
                            {"关闭"}
                          </Button>
                        </div>
                      }
                    >
                      {removedWtHint.bytes > 0
                        ? `移除前该工作树含约 ${formatBytes(removedWtHint.bytes)} 构建/依赖产物，可前往「空间与产物」复扫清理其他闲置副本或残留缓存。`
                        : "建议前往「空间与产物」复扫确认无孤立构建产物与临时 target 残留。"}
                    </Banner>
                  </div>
                ) : null}
                {filteredWorktrees.length ? (
                  <div className="flex flex-col gap-2">
                    {filteredWorktrees.map(wt => {
                      const wtSessions = matchWorktreeSessions(wt.path, allSessions).slice(0, 3);
                      const dirtyTotal = wt.dirtyFiles.length;
                      const hasConflict = wt.unmergedFiles.length > 0 || git.conflicts.some(c => c.worktreeIds.includes(wt.id) && c.severity === "error");
                      const statusTone = hasConflict ? "error" : dirtyTotal > 0 ? "warn" : "ok";

                      return (
                        <div
                          key={wt.id}
                          className="pj-wt-card"
                          data-active={activeWorktree?.id === wt.id || undefined}
                          data-worktree-card={wt.id}
                        >
                          <div className="flex min-w-0 items-center justify-between gap-2">
                            <div className="flex min-w-0 flex-1 items-center gap-2">
                              <span className="pj-status-dot" data-tone={statusTone} aria-hidden="true" />
                              <Marquee text={wt.name} className="min-w-0 flex-1 text-caption font-semibold text-foreground" />
                              {wt.isMain ? (
                                <span className="pj-pill pj-pill-head shrink-0">{"主工作树"}</span>
                              ) : null}
                            </div>
                            <div className="flex shrink-0 items-center gap-1">
                              {governance && wt.id === governance.worktreeId ? (
                                governance.liveViolations.length > 0 ? (
                                  <span className="pj-pill pj-pill-error tabular-nums">{`越界 ${governance.liveViolations.length}`}</span>
                                ) : governance.latestRun ? (
                                  <span className={`pj-pill ${statusPillClass(governance.latestRun.overallStatus)}`}>
                                    {OVERALL_STATUS_LABELS[governance.latestRun.overallStatus]}
                                  </span>
                                ) : null
                              ) : null}
                              {wt.unmergedFiles.length ? (
                                <span className="pj-pill pj-pill-error tabular-nums">{wt.unmergedFiles.length + " 冲突"}</span>
                              ) : dirtyTotal ? (
                                <span className="pj-pill pj-pill-warn tabular-nums">{dirtyTotal + " 处改动"}</span>
                              ) : (
                                <span className="px-1 text-micro text-muted-foreground">{"已同步"}</span>
                              )}
                              <Button
                                variant="secondary"
                                size="compact"
                                onClick={() => {
                                  onWorktreeChange(wt.id);
                                  onSubViewChange("changes");
                                  void onReloadGit({ wtId: wt.id });
                                }}
                              >
                                {"看变更"}
                              </Button>
                              <Button
                                variant="ghost"
                                size="compact"
                                onClick={() => {
                                  onWorktreeChange(wt.id);
                                  onBranchFilterChange(wt.branch);
                                  onSubViewChange("graph");
                                  void onReloadGit({ wtId: wt.id, br: wt.branch });
                                }}
                              >
                                {"提交树"}
                              </Button>
                              <OpenWithMenu
                                iconOnly
                                targetKind="dir"
                                title={"打开方式：" + wt.name}
                                onOpen={appId => openFileInApp(appId, null, { wtId: wt.id })}
                              />
                              <IconButton
                                icon={IconFolder}
                                label={"打开 " + wt.name + " 目录"}
                                size="compact"
                                onClick={() => onOpenFolder(wt.id)}
                              />
                              {!wt.isMain ? (
                                <IconButton
                                  icon={IconTrash}
                                  label={"移除工作树 " + wt.name}
                                  size="compact"
                                  onClick={() => void handleRemoveWorktree(wt, false)}
                                />
                              ) : null}
                            </div>
                          </div>

                          <div className="flex min-w-0 items-center gap-2 text-micro text-muted-foreground">
                            <span className="inline-flex max-w-44 min-w-0 shrink-0 items-center gap-1 rounded-lg bg-card px-2 py-0.5 font-mono text-foreground">
                              <IconGitBranch size={11} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                              <Marquee text={wt.detached ? "detached HEAD" : wt.branch || "unknown"} />
                            </span>
                            <code className="shrink-0 font-mono text-muted-foreground">{wt.head ? wt.head.slice(0, 7) : "HEAD"}</code>
                            {wt.ahead || wt.behind ? (
                              <span className="shrink-0 font-mono tabular-nums">{"↑" + wt.ahead + " ↓" + wt.behind}</span>
                            ) : null}
                            <Marquee text={wt.path} className="min-w-0 flex-1 font-mono text-muted-foreground" />
                            {storageByWorktreeId && typeof storageByWorktreeId[wt.id] === "number" ? (
                              <button
                                type="button"
                                data-worktree-storage-pill={wt.id}
                                className="pj-pill pj-pill-neutral shrink-0 cursor-pointer tabular-nums"
                                onClick={() => onOpenStorage?.(wt.id)}
                                title="查看并清理该并行工作副本的构建产物"
                              >
                                <IconDatabase size={11} className="shrink-0" aria-hidden="true" />
                                <span>{formatBytes(storageByWorktreeId[wt.id])}</span>
                              </button>
                            ) : null}
                          </div>

                          {wtSessions.length ? (
                            <div className="pj-wt-agents">
                              <span className="text-micro text-muted-foreground">{"活跃会话"}</span>
                              {wtSessions.map(s => (
                                <button
                                  key={s.key}
                                  type="button"
                                  className="pj-wt-agent-chip"
                                  onClick={() => openSessionInReader(s)}
                                  title={s.title || s.id || s.end}
                                >
                                  <AgentMark agent={s.agent} variant="icon" size={16} />
                                  <Marquee text={s.title || s.id || s.end.slice(0, 16)} className="min-w-0 flex-1" />
                                </button>
                              ))}
                            </div>
                          ) : null}
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <EmptyState message="当前筛选条件没有匹配的 Worktree。" />
                )}
              </div>
            </div>
          }
          second={
            <div className="pj-pane">
              <div className="pj-subbar">
                <div className="flex min-w-0 items-center gap-2">
                  <span className="text-caption font-semibold text-foreground">{"多 Agent 冲突检测矩阵"}</span>
                  <span className="text-micro text-muted-foreground">
                    {"文件 × 工作树 × Agent 并发改动拓扑"}
                  </span>
                </div>
                <span className="text-micro text-muted-foreground tabular-nums">
                  {conflictMatrix.fileRows.length
                    ? `${conflictMatrix.fileRows.length} 个争用文件`
                    : git.conflicts.length
                      ? `${git.conflicts.length} 项提醒`
                      : "工作树隔离正常"}
                </span>
              </div>

              <div className="pj-matrix-summary" aria-label="冲突检测汇总指标">
                <div className="pj-matrix-kpi">
                  <span className="text-micro text-muted-foreground">{"交叉修改文件"}</span>
                  <span className="pj-matrix-kpi-value">{conflictMatrix.fileRows.length}</span>
                </div>
                <div className="pj-matrix-kpi">
                  <span className="text-micro text-muted-foreground">{"工作区同时改动"}</span>
                  <span className="pj-matrix-kpi-value" data-tone={conflictMatrix.directCount ? "error" : undefined}>
                    {conflictMatrix.directCount}
                  </span>
                </div>
                <div className="pj-matrix-kpi">
                  <span className="text-micro text-muted-foreground">{"分支改动交叉"}</span>
                  <span className="pj-matrix-kpi-value" data-tone={conflictMatrix.branchCount ? "warn" : undefined}>
                    {conflictMatrix.branchCount}
                  </span>
                </div>
              </div>

              {conflictMatrix.pairs.length > 1 ? (
                <div className="pj-matrix-pairs" role="tablist" aria-label="按工作树组合筛选冲突文件">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={selectedPairKey === "all"}
                    data-selected={selectedPairKey === "all" ? "true" : undefined}
                    className="pj-matrix-pair-btn"
                    onClick={() => setSelectedPairKey("all")}
                  >
                    <span>{"全部争用文件"}</span>
                    <span className="font-mono tabular-nums">{conflictMatrix.fileRows.length}</span>
                  </button>
                  {conflictMatrix.pairs.map(pair => (
                    <button
                      key={pair.key}
                      type="button"
                      role="tab"
                      aria-selected={selectedPairKey === pair.key}
                      data-selected={selectedPairKey === pair.key ? "true" : undefined}
                      className="pj-matrix-pair-btn"
                      onClick={() => setSelectedPairKey(pair.key)}
                    >
                      <span className="pj-status-dot" data-tone={pair.severity === "error" ? "error" : "warn"} aria-hidden="true" />
                      <Marquee text={pair.label} className="min-w-0 flex-1" />
                      <span className="shrink-0 font-mono tabular-nums">{pair.fileCount}</span>
                    </button>
                  ))}
                </div>
              ) : null}

              <div className="pj-pane-scroll">
                {visibleMatrixRows.length || conflictMatrix.anomalies.length ? (
                  <div className="pj-matrix-list">
                    {visibleMatrixRows.map(row => (
                      <div
                        key={row.file}
                        className="pj-matrix-row"
                        data-worktree-conflict={row.primaryKind}
                      >
                        <div className="pj-matrix-row-head">
                          <button
                            type="button"
                            className="flex min-w-0 flex-1 items-center gap-2 border-0 bg-transparent p-0 text-left cursor-pointer"
                            onClick={() => {
                              const targetWtId = row.cells[0]?.wt.id ?? activeWorktree?.id ?? null;
                              if (targetWtId) jumpToWorktreeFileDiff(targetWtId, row.file);
                            }}
                          >
                            <FileMark path={row.file} size={14} />
                            <Marquee text={row.file} className="min-w-0 flex-1 font-mono text-caption font-semibold text-foreground" />
                          </button>
                          <div className="flex shrink-0 items-center gap-1.5">
                            <span className={"pj-pill " + (row.severity === "error" ? "pj-pill-error" : "pj-pill-warn")}>
                              {row.primaryKind === "unmerged"
                                ? "合并冲突"
                                : row.severity === "error"
                                  ? "工作区重叠"
                                  : "分支交叉"}
                            </span>
                            <Button
                              variant="secondary"
                              size="compact"
                              onClick={() => {
                                const targetWtId = row.cells[0]?.wt.id ?? activeWorktree?.id ?? null;
                                if (targetWtId) jumpToWorktreeFileDiff(targetWtId, row.file);
                              }}
                            >
                              {"对比 Diff"}
                            </Button>
                          </div>
                        </div>

                        <div className="pj-matrix-wt-grid" aria-label={row.file + " 涉及的并行工作树"}>
                          {row.cells.map(cell => (
                            <button
                              key={cell.wt.id}
                              type="button"
                              className="pj-matrix-wt-cell"
                              onClick={() => jumpToWorktreeFileDiff(cell.wt.id, row.file)}
                              title={`在 ${cell.wt.name} (${cell.wt.branch ?? "detached"}) 中查看 ${row.file} 改动`}
                            >
                              <div className="flex min-w-0 flex-1 items-center gap-1.5">
                                <span
                                  className="pj-status-dot"
                                  data-tone={cell.isUnmerged || cell.isDirty ? "error" : "warn"}
                                  aria-hidden="true"
                                />
                                <Marquee
                                  text={cell.wt.name + (cell.wt.branch ? ` · ${cell.wt.branch}` : "")}
                                  className="min-w-0 flex-1 text-micro font-medium text-foreground"
                                />
                              </div>
                              <div className="flex shrink-0 items-center gap-1">
                                {cell.agents.map(ag => (
                                  <AgentMark key={ag} agent={ag} variant="icon" size={16} />
                                ))}
                                <span className="text-micro text-muted-foreground">
                                  {cell.isUnmerged ? "未合并" : cell.isDirty ? "未提交" : "已提交"}
                                </span>
                              </div>
                            </button>
                          ))}
                        </div>
                      </div>
                    ))}

                    {conflictMatrix.anomalies.map((anomaly, idx) => (
                      <div
                        key={"anomaly-" + idx}
                        className="pj-matrix-row"
                        data-worktree-conflict={anomaly.kind}
                      >
                        <div className="pj-matrix-row-head">
                          <span className="flex min-w-0 flex-1 items-center gap-2 text-caption font-medium text-foreground">
                            <span className="pj-status-dot" data-tone={anomaly.severity === "error" ? "error" : "warn"} aria-hidden="true" />
                            <Marquee text={anomaly.summary} className="min-w-0 flex-1" />
                          </span>
                          <span className={"pj-pill shrink-0 " + (anomaly.severity === "error" ? "pj-pill-error" : "pj-pill-warn")}>
                            {anomaly.kind === "detached" ? "游离修改" : "目录异常"}
                          </span>
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="p-6">
                    <EmptyState message="各并行 Worktree 修改的文件集合完全正交，未检测到跨工作树文件冲突。" />
                  </div>
                )}
              </div>
            </div>
          }
        />
      ) : null}
    </div>
  );
}
