import { useEffect, useMemo, useRef, useState } from "react";
import { IconArrowRight, IconDatabase, IconFolder, IconGitBranch, IconTrash } from "@tabler/icons-react";
import {
  AgentAvatarStack,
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
  Sheet,
  SplitDiff,
  SplitPane,
  TreeChevron,
  firstDiffLine,
  formatBytes,
  splitDiffByFile,
  toast,
  type FileTreeEntry,
} from "@ui/kit";
import {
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
  type ProjectCollaborationState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProjectOverview,
  type SessionRow,
} from "@ui/data";
import { formatWorktreeGatePill } from "./governance-copy";
import { PageAgentSurface } from "./page-agent-surface";
import {
  buildGitCommitHandoff,
  buildGitConflictsHandoff,
  buildGitWorkingChangesHandoff,
  buildGovernanceViolationHandoff,
  buildScopeOverlapHandoff,
  type ConflictMatrixFileRowInput,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";
import type { TimelineSheetTarget } from "./timeline-sheet";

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
  overview = null,
  governance = null,
  collaboration = null,
  onOpenGovernance,
  onOpenTimeline,
  onOpenBoard,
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
  overview?: ProjectOverview | null;
  governance?: ProjectGovernanceState | null;
  collaboration?: ProjectCollaborationState | null;
  onOpenGovernance?: () => void;
  onOpenTimeline?: (target: TimelineSheetTarget) => void;
  onOpenBoard?: () => void;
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
  const [commitSessionsOpen, setCommitSessionsOpen] = useState(false);

  const [changesPaneMode, setChangesPaneMode] = useState<"changes" | "stash">("changes");
  const [selectedFile, setSelectedFile] = useState<{ path: string; staged: boolean } | null>(null);
  const [fileDiff, setFileDiff] = useState<GitFileDiff | null>(null);
  const [fileDiffLoading, setFileDiffLoading] = useState(false);

  const [wtFilterMode, setWtFilterMode] = useState<"all" | "dirty" | "conflict">("all");
  const [wtQuery, setWtQuery] = useState("");
  const [selectedPairKey, setSelectedPairKey] = useState<string>("all");
  const [removedWtHint, setRemovedWtHint] = useState<{ name: string; bytes: number } | null>(null);
  const [confirmRemoveWt, setConfirmRemoveWt] = useState<GitWorktreeInfo | null>(null);
  const [removingWt, setRemovingWt] = useState(false);

  const seatByWorktreeId = useMemo(() => {
    const map = new Map<string, NonNullable<ProjectCollaborationState["seats"]>[number]>();
    for (const s of collaboration?.seats ?? []) map.set(s.worktreeId, s);
    return map;
  }, [collaboration]);

  const contractByWorktreeId = useMemo(() => {
    const map = new Map<string, NonNullable<ProjectCollaborationState["contracts"]>[number]["contract"]>();
    for (const c of collaboration?.contracts ?? []) map.set(c.worktreeId, c.contract);
    return map;
  }, [collaboration]);

  const attributionBySha = useMemo(() => {
    const map = new Map<string, NonNullable<ProjectCollaborationState["commitAttributions"]>[number]>();
    for (const a of collaboration?.commitAttributions ?? []) map.set(a.sha, a);
    return map;
  }, [collaboration]);

  const scopeOverlaps = collaboration?.scopeOverlaps ?? [];

  useEffect(() => {
    setCommitSessionsOpen(false);
  }, [selectedHash, project.id]);

  useEffect(() => {
    if (!active || (subView !== "graph" && subView !== "worktrees")) return;
    void sessionsHost.ensure("all");
  }, [active, subView, sessionsHost]);

  const loadedCommitRef = useRef<{ git: typeof git; key: string } | null>(null);
  const loadedDiffRef = useRef<{ git: typeof git; key: string } | null>(null);

  useEffect(() => {
    loadedCommitRef.current = null;
    loadedDiffRef.current = null;
    setSelectedHash(focusCommitHash ?? null);
    setCommitDetail(null);
    setSelectedCommitFile(null);
    setCommitFileDiff(null);
    setSelectedFile(null);
    setFileDiff(null);
    setSelectedPairKey("all");
    setRemovedWtHint(null);
    setConfirmRemoveWt(null);
    setRemovingWt(false);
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

  const commitDiffByFile = useMemo(
    () => (commitDetail ? splitDiffByFile(commitDetail.diff) : null),
    [commitDetail],
  );

  useEffect(() => {
    if (!active || subView !== "graph" || !bridge || !git?.isGit || !selectedHash) return;
    const commitKey = `${project.id}|${worktreeId ?? ""}|${selectedHash}`;
    if (loadedCommitRef.current?.git === git && loadedCommitRef.current.key === commitKey) return;
    let cancelled = false;
    setCommitLoading(true);
    setCommitFileDiff(null);
    void bridge.gitCommit(project.id, selectedHash, worktreeId).then(reply => {
      if (cancelled) return;
      setCommitLoading(false);
      if (reply.ok) {
        loadedCommitRef.current = { git, key: commitKey };
        setCommitDetail(reply.detail);
        setSelectedCommitFile(reply.detail.files[0]?.path ?? null);
      } else {
        loadedCommitRef.current = null;
        setCommitDetail(null);
        setSelectedCommitFile(null);
      }
    });
    return () => { cancelled = true; setCommitLoading(false); };
  }, [active, subView, bridge, git, project.id, selectedHash, worktreeId]);

  // If the selected file in a commit was truncated or omitted from the whole-commit diff, load its exact diff on demand.
  useEffect(() => {
    setCommitFileDiff(null);
    if (!active || subView !== "graph" || !bridge || !commitDetail || !selectedCommitFile) return;
    const key = selectedCommitFile.replaceAll("\\", "/");
    const slice = commitDiffByFile?.get(key);
    if (slice && slice.includes("@@") && !commitDetail.truncated) return;
    let cancelled = false;
    void bridge.gitDiff(project.id, selectedCommitFile, { worktreeId, commit: commitDetail.hash }).then(reply => {
      if (cancelled) return;
      if (reply.ok && reply.diff.diff.trim()) {
        setCommitFileDiff(reply.diff);
      }
    });
    return () => { cancelled = true; };
  }, [active, subView, bridge, project.id, commitDetail, commitDiffByFile, selectedCommitFile, worktreeId]);

  useEffect(() => {
    if (!active || subView !== "changes" || !bridge || !git?.isGit || !selectedFile) return;
    const diffKey = `${project.id}|${worktreeId ?? ""}|${selectedFile.path}|${selectedFile.staged ? 1 : 0}`;
    if (loadedDiffRef.current?.git === git && loadedDiffRef.current.key === diffKey) return;
    let cancelled = false;
    setFileDiffLoading(true);
    void bridge.gitDiff(project.id, selectedFile.path, { worktreeId, staged: selectedFile.staged }).then(reply => {
      if (cancelled) return;
      setFileDiffLoading(false);
      if (reply.ok) {
        loadedDiffRef.current = { git, key: diffKey };
        setFileDiff(reply.diff);
      } else {
        loadedDiffRef.current = null;
        setFileDiff(null);
      }
    });
    return () => { cancelled = true; setFileDiffLoading(false); };
  }, [active, subView, bridge, git, project.id, selectedFile, worktreeId]);

  const activeWorktree = useMemo(
    () => git?.worktrees.find(w => w.id === (worktreeId ?? git.activeWorktreeId)) ?? git?.worktrees[0] ?? null,
    [git, worktreeId],
  );

  const openSessionInReader = (session: SessionRow) => {
    sessionsHost.read(session);
    window.appShell?.navigate("sessions");
  };

  const handoffCtx: ProjectHandoffContext = useMemo(
    () => ({
      project,
      git,
      worktree: activeWorktree,
      overview,
      governance,
    }),
    [project, git, activeWorktree, overview, governance],
  );

  const toConflictRows = (rows: MatrixFileRow[]): ConflictMatrixFileRowInput[] =>
    rows.map(r => ({
      file: r.file,
      severity: r.severity,
      primaryKind: r.primaryKind,
      cells: r.cells.map(c => ({
        wt: c.wt,
        isUnmerged: c.isUnmerged,
        isDirty: c.isDirty,
        isBranchOnly: !c.isUnmerged && !c.isDirty && c.isBranchChanged,
      })),
    }));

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
      .slice(0, 12);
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
        <span className="text-caption text-muted-foreground">{"正在加载 Git 状态…"}</span>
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
  const totalOverlapAlerts = conflictCount + scopeOverlaps.length;
  const activeSeat = activeWorktree ? seatByWorktreeId.get(activeWorktree.id) ?? null : null;

  return (
    <div className="pj-subpage" data-project-git={project.id}>
      <div className="pj-subbar" data-project-git-nav>
        <Segmented
          size="compact"
          value={subView}
          onChange={next => onSubViewChange(next as GitSubView)}
          aria-label="Git 功能视图"
          items={[
            { value: "graph", label: "提交图谱", count: git.commits.length },
            { value: "changes", label: "工作区改动", count: totalDirty },
            {
              value: "worktrees",
              label: "工作树与冲突",
              count: totalOverlapAlerts > 0 ? `${totalOverlapAlerts} 冲突` : git.worktrees.length,
              countTone: totalOverlapAlerts > 0 ? "danger" : undefined,
            },
          ]}
        />
        {onOpenTimeline ? (
          <button
            type="button"
            className="pj-inline-link pj-inline-link-muted"
            data-git-open-timeline
            onClick={() =>
              onOpenTimeline({
                projectId: project.id,
                projectName: project.name,
                title: activeSeat?.taskTitle || activeWorktree?.branch || project.name,
                worktreeId: activeWorktree?.id ?? null,
                branch: activeWorktree?.branch ?? branchFilter ?? null,
                prNumber: activeSeat?.prNumber ?? null,
                prUrl: activeSeat?.prUrl ?? null,
                primaryAgent: activeSeat?.primaryAgent ?? null,
              })
            }
          >
            <span>{"动态与费用"}</span>
            <IconArrowRight size={12} aria-hidden="true" />
          </button>
        ) : null}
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
                      onSubmit={val => void onReloadGit({ q: val })}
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
                  attributions={attributionBySha}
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
                          <AgentHandoffIconButton
                            label={`复制提交 ${commitDetail.shortHash} 核查单给 Agent`}
                            handoffTag="git-commit"
                            getPack={() => buildGitCommitHandoff(handoffCtx, commitDetail, selectedCommitFile, commitFileDiff)}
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
                      {(() => {
                        const attr = attributionBySha.get(commitDetail.hash);
                        if (!attr || attr.confidence === "unattributed") return null;
                        return (
                          <div className="mt-1 flex flex-wrap items-center justify-between gap-2 text-micro text-muted-foreground" data-commit-attribution>
                            <span className="inline-flex items-center gap-1.5 tabular-nums">
                              {attr.agent ? <AgentMark agent={attr.agent} variant="icon" size={14} /> : null}
                              <span className="font-medium text-foreground">{`$${attr.costUsd.toFixed(2)}`}</span>
                              <span>{`${attr.tokens.toLocaleString("zh-CN")} Token`}</span>
                            </span>
                            {onOpenTimeline ? (
                              <button
                                type="button"
                                className="pj-inline-link pj-inline-link-muted"
                                onClick={() =>
                                  onOpenTimeline({
                                    projectId: project.id,
                                    projectName: project.name,
                                    title: commitDetail.subject,
                                    worktreeId: attr.worktreeId || activeWorktree?.id || null,
                                    branch: attr.branch || activeWorktree?.branch || null,
                                    primaryAgent: attr.agent || null,
                                  })
                                }
                              >
                                <span>{"时间线"}</span>
                                <IconArrowRight size={12} aria-hidden="true" />
                              </button>
                            ) : null}
                          </div>
                        );
                      })()}
                      {commitRelatedSessions.length > 0 ? (() => {
                        const formatSessionLabel = (s: SessionRow) => {
                          const localClock = Number.isFinite(Date.parse(s.end))
                            ? new Date(s.end).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })
                            : s.end.slice(11, 16);
                          return sessionsHost.labels()[s.key]?.alias || s.title || s.subagentRole || localClock;
                        };
                        const first = commitRelatedSessions[0];
                        const firstTitle = formatSessionLabel(first);
                        const restCount = commitRelatedSessions.length - 1;
                        const sessionsListId = `pj-commit-sessions-${selectedHash ?? "current"}`;
                        return (
                          <div className="pj-commit-sessions" data-commit-sessions>
                            <div className="pj-commit-sessions-row">
                              <span className="shrink-0 text-micro text-muted-foreground">{"关联会话"}</span>
                              <button
                                type="button"
                                className="pj-wt-agent-chip pj-commit-session-lead"
                                title={"回溯对话：" + firstTitle}
                                onClick={() => openSessionInReader(first)}
                              >
                                <AgentMark agent={first.agent} variant="icon" size={12} />
                                <span className="min-w-0 truncate tabular-nums">{firstTitle}</span>
                              </button>
                              {restCount > 0 ? (
                                <button
                                  type="button"
                                  className="pj-commit-sessions-more"
                                  aria-expanded={commitSessionsOpen}
                                  aria-controls={sessionsListId}
                                  aria-label={commitSessionsOpen ? "收起其余关联会话" : `展开其余 ${restCount} 个关联会话`}
                                  onClick={() => setCommitSessionsOpen(v => !v)}
                                >
                                  <span className="tabular-nums">{`+${restCount}`}</span>
                                  <TreeChevron open={commitSessionsOpen} />
                                </button>
                              ) : null}
                            </div>
                            {commitSessionsOpen && restCount > 0 ? (
                              <div id={sessionsListId} className="pj-commit-sessions-list" data-commit-sessions-expanded>
                                {commitRelatedSessions.slice(1).map(s => {
                                  const sTitle = formatSessionLabel(s);
                                  return (
                                    <button
                                      key={s.key}
                                      type="button"
                                      className="pj-wt-agent-chip pj-commit-session-item"
                                      title={"回溯对话：" + sTitle}
                                      onClick={() => openSessionInReader(s)}
                                    >
                                      <AgentMark agent={s.agent} variant="icon" size={12} />
                                      <span className="min-w-0 truncate tabular-nums">{sTitle}</span>
                                    </button>
                                  );
                                })}
                              </div>
                            ) : null}
                          </div>
                        );
                      })() : null}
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
                      text={
                        commitFileDiff
                          ? commitFileDiff.diff
                          : (selectedCommitFile
                              ? (commitDiffByFile?.get(selectedCommitFile.replaceAll("\\", "/")) ?? commitDetail.diff)
                              : commitDetail.diff)
                      }
                      resetKey={`${commitDetail.hash}:${selectedCommitFile ?? ""}`}
                      filePath={selectedCommitFile}
                      added={selectedCommitFileEntry?.added}
                      removed={selectedCommitFileEntry?.removed}
                      title={selectedCommitFile ?? `${commitDetail.shortHash} · Diff`}
                      truncated={commitFileDiff ? commitFileDiff.truncated : commitDetail.truncated}
                      actions={selectedCommitFile ? (
                        <span className="inline-flex shrink-0 items-center gap-1">
                          <AgentHandoffIconButton
                            label={`预览 ${selectedCommitFile} 提交 Diff 核查单`}
                            mode="preview"
                            handoffTag="git-commit-diff"
                            getPack={() => buildGitCommitHandoff(handoffCtx, commitDetail, selectedCommitFile, commitFileDiff)}
                          />
                          <OpenWithMenu
                            targetKind="file"
                            onOpen={appId => openFileInApp(appId, selectedCommitFile, {
                              line: firstDiffLine(commitFileDiff ? commitFileDiff.diff : (commitDiffByFile?.get(selectedCommitFile.replaceAll("\\", "/")) ?? commitDetail.diff)),
                            })}
                          />
                        </span>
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
                {changesPaneMode === "changes" && totalDirty > 0 ? (
                  <AgentHandoffIconButton
                    label="预览全部未提交改动核查单（可切换精简 / 完整）"
                    mode="preview"
                    handoffTag="git-changes-all"
                    getPack={() => buildGitWorkingChangesHandoff(handoffCtx, git.changes, fileDiff)}
                  />
                ) : null}
              </div>
              <div className="pj-pane-scroll p-2">
                {changesPaneMode === "changes" && governance?.liveViolations?.length ? (
                  <div className="pj-narrow-violation-card mb-2" data-git-changes-violation>
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-caption font-semibold text-foreground">
                        {`改动越界提醒 (${governance.liveViolations.length})`}
                      </span>
                      <span className="pj-pill pj-pill-error shrink-0">{"已拦截"}</span>
                    </div>
                    <p className="truncate font-mono text-micro text-muted-foreground" title={governance.liveViolations.map(v => v.path).join("、")}>
                      {governance.liveViolations.slice(0, 3).map(v => v.path).join("、")}
                    </p>
                    <div className="flex flex-wrap items-center justify-end gap-1.5 pt-1">
                      <AgentHandoffButton
                        variant="ghost"
                        label="复制越界报告"
                        copiedLabel="已复制"
                        handoffTag="git-changes-violations"
                        getPack={() => buildGovernanceViolationHandoff(handoffCtx)}
                      />
                      {onOpenGovernance ? (
                        <Button variant="secondary" size="compact" onClick={onOpenGovernance}>
                          {"处理越界"}
                        </Button>
                      ) : null}
                    </div>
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
                    <EmptyState message="当前工作树暂无未提交改动。" />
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
                  resetKey={`${fileDiff.path}:${selectedFile?.staged ? 1 : 0}`}
                  filePath={fileDiff.path}
                  added={selectedWorkingChange?.added}
                  removed={selectedWorkingChange?.removed}
                  title={fileDiff.path}
                  truncated={fileDiff.truncated}
                  actions={
                    <span className="inline-flex shrink-0 items-center gap-1">
                      <AgentHandoffIconButton
                        label={`预览 ${fileDiff.path} 改动 Diff 核查单（可切换精简 / 完整）`}
                        mode="preview"
                        handoffTag="git-changes-diff"
                        getPack={() => buildGitWorkingChangesHandoff(handoffCtx, git.changes, fileDiff)}
                      />
                      <OpenWithMenu
                        targetKind="file"
                        onOpen={appId => openFileInApp(appId, fileDiff.path, { line: firstDiffLine(fileDiff.diff) })}
                      />
                    </span>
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
          ariaLabel="调整并行工作树与冲突检测宽度"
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
                <div className="flex min-w-56 flex-1 items-center justify-end gap-1.5">
                  <div className="min-w-0 flex-1">
                    <SearchField
                      value={wtQuery}
                      onChange={setWtQuery}
                      placeholder="筛选分支…"
                      variant="filled"
                      aria-label="搜索工作树"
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
                        ? `移除前该工作树含约 ${formatBytes(removedWtHint.bytes)} 构建或依赖产物，可前往「空间与产物」检查清理。`
                        : "可前往「空间与产物」确认是否有残留的构建产物。"}
                    </Banner>
                  </div>
                ) : null}
                {filteredWorktrees.length ? (
                  <div className="pj-wt-list">
                    {filteredWorktrees.map(wt => {
                      const wtSessions = matchWorktreeSessions(wt.path, allSessions).slice(0, 3);
                      const dirtyTotal = wt.dirtyFiles.length;
                      const seat = seatByWorktreeId.get(wt.id) ?? null;
                      const contract = contractByWorktreeId.get(wt.id) ?? null;
                      const hasConflict =
                        wt.unmergedFiles.length > 0 ||
                        git.conflicts.some(c => c.worktreeIds.includes(wt.id) && c.severity === "error");
                      const seatTone = seat
                        ? seat.status === "needs_you"
                          ? "err"
                          : seat.status === "in_review"
                            ? "warn"
                            : seat.status === "ready" || seat.status === "merged_cleanup"
                              ? "ok"
                              : "work"
                        : hasConflict
                          ? "err"
                          : dirtyTotal > 0
                            ? "warn"
                            : "ok";
                      const shortPath = wt.path.replace(/\\/g, "/");
                      const uniqueSessionAgents = [...new Set(wtSessions.map(s => s.agent))];

                      return (
                        <div
                          key={wt.id}
                          className="pj-wt-row"
                          data-active={activeWorktree?.id === wt.id || undefined}
                          data-worktree-card={wt.id}
                          onClick={event => {
                            if ((event.target as Element).closest("button, a, [role='menuitem']")) return;
                            if (activeWorktree?.id !== wt.id) {
                              onWorktreeChange(wt.id);
                              void onReloadGit({ wtId: wt.id });
                            }
                          }}
                        >
                          {/* Row 1: Status + Title + concise state badges + cost */}
                          <div className="flex min-w-0 items-center justify-between gap-2">
                            <div className="flex min-w-0 flex-1 items-center gap-2">
                              <span className="pj-seat-dot" data-tone={seatTone} aria-hidden="true" />
                              <Marquee
                                text={seat?.taskTitle || contract?.title || wt.branch || wt.name}
                                className="min-w-0 flex-1 text-caption font-semibold text-foreground"
                              />
                              {wt.isMain ? (
                                <span className="pj-pill pj-pill-neutral shrink-0">{"主"}</span>
                              ) : null}
                              {seat?.prNumber ? (
                                <span className="pj-pill pj-pill-neutral shrink-0 tabular-nums">{`#${seat.prNumber}`}</span>
                              ) : null}
                            </div>

                            <div className="flex shrink-0 items-center gap-1.5">
                              {governance && wt.id === governance.worktreeId ? (
                                governance.liveViolations.length > 0 ? (
                                  <button
                                    type="button"
                                    className="pj-pill pj-pill-error shrink-0 cursor-pointer tabular-nums"
                                    onClick={onOpenGovernance}
                                    title="前往代码检查处理越界改动"
                                  >
                                    {`越界 ${governance.liveViolations.length}`}
                                  </button>
                                ) : governance.latestRun && governance.latestRun.overallStatus !== "pass" ? (
                                  <button
                                    type="button"
                                    className={`pj-pill ${statusPillClass(governance.latestRun.overallStatus)} shrink-0 cursor-pointer`}
                                    onClick={onOpenGovernance}
                                    title="前往代码检查查看详情"
                                  >
                                    {formatWorktreeGatePill(governance.latestRun)}
                                  </button>
                                ) : null
                              ) : null}

                              {wt.unmergedFiles.length ? (
                                <span className="pj-pill pj-pill-error shrink-0 tabular-nums">{`${wt.unmergedFiles.length} 冲突`}</span>
                              ) : dirtyTotal ? (
                                <span className="pj-pill pj-pill-warn shrink-0 tabular-nums">{`${dirtyTotal} 改`}</span>
                              ) : seat?.cleanupReady ? (
                                <span className="pj-pill pj-pill-ok shrink-0">{"可清理"}</span>
                              ) : (
                                <span className="shrink-0 text-micro text-muted-foreground">{"干净"}</span>
                              )}

                              {seat && seat.estimatedCostUsd > 0 ? (
                                <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                                  {`$${seat.estimatedCostUsd.toFixed(2)}`}
                                </span>
                              ) : null}
                            </div>
                          </div>

                          {/* Row 2: Branch / SHA / Path / Scope */}
                          <div className="flex min-w-0 items-center gap-2 pl-4 text-micro text-muted-foreground">
                            <span className="inline-flex max-w-36 min-w-0 shrink-0 items-center gap-1 font-mono text-foreground">
                              <IconGitBranch size={11} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                              <span className="truncate">{wt.detached ? "detached" : wt.branch || "unknown"}</span>
                            </span>
                            <code className="shrink-0 font-mono tabular-nums">{wt.head ? wt.head.slice(0, 7) : "HEAD"}</code>
                            {wt.ahead || wt.behind ? (
                              <span className="shrink-0 font-mono tabular-nums">{`↑${wt.ahead} ↓${wt.behind}`}</span>
                            ) : null}
                            <span className="min-w-0 flex-1 truncate font-mono" title={wt.path}>
                              {shortPath}
                            </span>
                            {storageByWorktreeId && typeof storageByWorktreeId[wt.id] === "number" ? (
                              <button
                                type="button"
                                data-worktree-storage-pill={wt.id}
                                className="pj-pill pj-pill-neutral shrink-0 cursor-pointer tabular-nums"
                                onClick={() => onOpenStorage?.(wt.id)}
                                title="查看并清理该工作树的构建产物"
                              >
                                <IconDatabase size={11} className="shrink-0" aria-hidden="true" />
                                <span>{formatBytes(storageByWorktreeId[wt.id])}</span>
                              </button>
                            ) : null}
                          </div>

                          {contract?.allowedPaths.length ? (
                            <div className="flex flex-wrap items-center gap-1 pl-4" data-worktree-scope-chips={wt.id}>
                              {contract.allowedPaths.slice(0, 3).map(pattern => (
                                <span key={pattern} className="pj-pill pj-pill-neutral font-mono">
                                  {pattern}
                                </span>
                              ))}
                              {contract.allowedPaths.length > 3 ? (
                                <span className="text-micro text-muted-foreground tabular-nums">{`+${contract.allowedPaths.length - 3}`}</span>
                              ) : null}
                            </div>
                          ) : null}

                          {/* Row 3: Quiet inline actions + compact session stack (zero clutter) */}
                          <div className="flex min-w-0 items-center justify-between gap-2 pl-4 pt-0.5">
                            <div className="flex min-w-0 items-center gap-2">
                              <button
                                type="button"
                                className="pj-inline-link"
                                onClick={() => {
                                  onWorktreeChange(wt.id);
                                  onSubViewChange("changes");
                                  void onReloadGit({ wtId: wt.id });
                                }}
                              >
                                {"看变更"}
                              </button>
                              <button
                                type="button"
                                className="pj-inline-link pj-inline-link-muted"
                                onClick={() => {
                                  onWorktreeChange(wt.id);
                                  onBranchFilterChange(wt.branch);
                                  onSubViewChange("graph");
                                  void onReloadGit({ wtId: wt.id, br: wt.branch });
                                }}
                              >
                                {"提交树"}
                              </button>
                              {onOpenTimeline ? (
                                <button
                                  type="button"
                                  className="pj-inline-link pj-inline-link-muted"
                                  onClick={() =>
                                    onOpenTimeline({
                                      projectId: project.id,
                                      projectName: project.name,
                                      title: contract?.title || wt.branch || wt.name,
                                      worktreeId: wt.id,
                                      branch: wt.branch,
                                      prNumber: seat?.prNumber ?? null,
                                      prUrl: seat?.prUrl ?? null,
                                      primaryAgent: seat?.primaryAgent ?? null,
                                    })
                                  }
                                >
                                  {"时间线"}
                                </button>
                              ) : null}
                              {seat?.cleanupReady && !wt.isMain ? (
                                <button
                                  type="button"
                                  className="pj-inline-link pj-st-ok"
                                  data-worktree-cleanup-trigger={wt.id}
                                  onClick={() => setConfirmRemoveWt(wt)}
                                >
                                  {"清理"}
                                </button>
                              ) : null}
                            </div>

                            <div className="flex shrink-0 items-center gap-1.5">
                              {wtSessions.length ? (
                                <button
                                  type="button"
                                  className="pj-wt-session-btn"
                                  onClick={() => openSessionInReader(wtSessions[0])}
                                  title={`打开最近会话：${wtSessions[0].title || wtSessions[0].id || ""}`}
                                >
                                  <AgentAvatarStack
                                    items={uniqueSessionAgents.map(ag => ({ id: ag, agent: ag, label: ag }))}
                                    size={16}
                                    max={3}
                                  />
                                  <span className="tabular-nums">{`${wtSessions.length} 会话`}</span>
                                </button>
                              ) : null}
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
                                  onClick={() => setConfirmRemoveWt(wt)}
                                />
                              ) : null}
                            </div>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <EmptyState message="没有匹配的工作树。" />
                )}
              </div>
            </div>
          }
          second={
            <div className="pj-pane">
              <div className="pj-subbar">
                <div className="flex min-w-0 items-center gap-2">
                  <span className="text-caption font-semibold text-foreground">{"冲突检测"}</span>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <span className="text-micro text-muted-foreground tabular-nums">
                    {conflictMatrix.fileRows.length
                      ? `${conflictMatrix.fileRows.length} 个冲突文件`
                      : git.conflicts.length
                        ? `${git.conflicts.length} 项提醒`
                        : "暂无冲突"}
                  </span>
                  {visibleMatrixRows.length > 0 || conflictMatrix.anomalies.length > 0 ? (
                    <AgentHandoffButton
                      variant="secondary"
                      label="复制冲突报告"
                      copiedLabel="已复制"
                      withPreview
                      previewIconOnly
                      handoffTag="git-conflicts-all"
                      getPack={() =>
                        buildGitConflictsHandoff(handoffCtx, {
                          rows: toConflictRows(visibleMatrixRows),
                          anomalies: conflictMatrix.anomalies,
                        })
                      }
                    />
                  ) : null}
                </div>
              </div>

              <div className="pj-matrix-inline-bar" aria-label="冲突检测汇总指标">
                <span className="tabular-nums">{`同时改动 ${conflictMatrix.fileRows.length}`}</span>
                <span aria-hidden="true">·</span>
                <span className={"tabular-nums " + (conflictMatrix.directCount > 0 ? "font-medium text-destructive" : "")}>
                  {`工作区重叠 ${conflictMatrix.directCount}`}
                </span>
                <span aria-hidden="true">·</span>
                <span className={"tabular-nums " + (conflictMatrix.branchCount > 0 ? "font-medium pj-tone-warn" : "")}>
                  {`分支交叉 ${conflictMatrix.branchCount}`}
                </span>
              </div>

              {conflictMatrix.pairs.length > 1 ? (
                <div className="px-3 pt-2 overflow-x-auto" data-matrix-pairs>
                  <Segmented
                    size="compact"
                    value={selectedPairKey}
                    onChange={setSelectedPairKey}
                    aria-label="按工作树组合筛选冲突文件"
                    items={[
                      { value: "all", label: "全部冲突文件", count: conflictMatrix.fileRows.length },
                      ...conflictMatrix.pairs.map(pair => ({
                        value: pair.key,
                        label: pair.label,
                        count: pair.fileCount,
                        countTone: (pair.severity === "error" ? "danger" : "warn") as "danger" | "warn",
                      })),
                    ]}
                  />
                </div>
              ) : null}

              <div className="pj-pane-scroll">
                {scopeOverlaps.length > 0 ? (
                  <div className="flex flex-col gap-2 px-3 pt-3" data-scope-overlap-section>
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-caption font-semibold text-foreground">
                        {`目录范围重叠 (${scopeOverlaps.length})`}
                      </span>
                      <AgentHandoffButton
                        variant="ghost"
                        label="复制重叠事实"
                        copiedLabel="已复制"
                        withPreview
                        previewIconOnly
                        handoffTag="git-scope-overlaps"
                        getPack={() => buildScopeOverlapHandoff(handoffCtx, scopeOverlaps)}
                      />
                    </div>
                    {scopeOverlaps.map((ov, idx) => (
                      <div key={ov.worktreeIds.join("-") + idx} className="pj-overlap-card" data-scope-overlap-row>
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="flex min-w-0 items-center gap-2 text-caption font-medium text-foreground">
                            <span className="pj-seat-dot" data-tone="warn" aria-hidden="true" />
                            <span className="truncate font-mono">{ov.branches.join(" ↔ ")}</span>
                          </span>
                          <span className="pj-pill pj-pill-warn shrink-0">{"范围重叠"}</span>
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {ov.overlappingPatterns.map(pat => (
                            <code key={pat} className="pj-pill pj-pill-neutral font-mono">{pat}</code>
                          ))}
                        </div>
                      </div>
                    ))}
                  </div>
                ) : null}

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
                            <span className="min-w-0 flex-1 truncate font-mono text-caption font-semibold text-foreground" title={row.file}>
                              {row.file}
                            </span>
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
                            <AgentHandoffIconButton
                              label={`复制「${row.file}」冲突报告给 Agent`}
                              handoffTag="git-conflict-file"
                              getPack={() =>
                                buildGitConflictsHandoff(handoffCtx, {
                                  rows: toConflictRows([row]),
                                  targetFile: row.file,
                                })
                              }
                            />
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
                                <span
                                  className="min-w-0 flex-1 truncate text-micro font-medium text-foreground"
                                  title={cell.wt.name + (cell.wt.branch ? ` · ${cell.wt.branch}` : "")}
                                >
                                  {cell.wt.name + (cell.wt.branch ? ` · ${cell.wt.branch}` : "")}
                                </span>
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
                ) : scopeOverlaps.length === 0 ? (
                  <div className="flex flex-col items-start gap-2.5 p-5">
                    <EmptyState
                      message="各并行工作树文件互不重叠，暂无冲突。"
                      action={
                        onOpenBoard ? (
                          <Button variant="ghost" size="compact" trailingIcon={IconArrowRight} onClick={onOpenBoard}>
                            {"去协同看板编排多 Agent"}
                          </Button>
                        ) : undefined
                      }
                    />
                  </div>
                ) : null}
              </div>
            </div>
          }
        />
      ) : null}

      <Sheet
        open={Boolean(confirmRemoveWt)}
        onOpenChange={next => {
          if (!next) setConfirmRemoveWt(null);
        }}
        title={confirmRemoveWt ? `确认移除工作树「${confirmRemoveWt.name}」` : "确认移除工作树"}
        description="确认后将移除该工作树，不影响主工作树和远端分支。"
      >
        {confirmRemoveWt ? (
          <div className="flex flex-col gap-3">
            <div className="rounded-xl bg-surface-1 p-3 text-caption text-foreground">
              <div className="font-mono text-micro text-muted-foreground">{confirmRemoveWt.path}</div>
              <div className="pt-1.5">
                {confirmRemoveWt.dirtyFiles.length > 0
                  ? `检测到 ${confirmRemoveWt.dirtyFiles.length} 处未提交改动。安全移除会拒绝覆盖未提交文件；如需强制移除请谨慎确认。`
                  : "工作树当前干净，可以安全移除。"}
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-end gap-2">
              {onOpenStorage ? (
                <Button
                  variant="ghost"
                  size="compact"
                  leadingIcon={IconDatabase}
                  onClick={() => {
                    const id = confirmRemoveWt.id;
                    setConfirmRemoveWt(null);
                    onOpenStorage(id);
                  }}
                >
                  {"先查看构建产物"}
                </Button>
              ) : null}
              <Button variant="ghost" size="compact" onClick={() => setConfirmRemoveWt(null)}>
                {"取消"}
              </Button>
              <Button
                variant="primary"
                size="compact"
                loading={removingWt}
                onClick={async () => {
                  const target = confirmRemoveWt;
                  setRemovingWt(true);
                  try {
                    await handleRemoveWorktree(target, false);
                  } finally {
                    setRemovingWt(false);
                    setConfirmRemoveWt(null);
                  }
                }}
              >
                {"确认移除工作树"}
              </Button>
            </div>
          </div>
        ) : null}
      </Sheet>
      <PageAgentSurface
        page="projects.git"
        projectId={project.id}
        className="pj-page-surface-dock mx-3 mb-3 rounded-xl border border-border/50 bg-card px-4 py-3"
      />
    </div>
  );
}
