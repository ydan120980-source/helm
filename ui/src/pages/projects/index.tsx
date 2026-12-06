import { Activity as ReactActivity, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconAlertTriangle,
  IconChartBar,
  IconChevronDown,
  IconDatabase,
  IconFileText,
  IconFolder,
  IconGitBranch,
  IconGitFork,
  IconGitMerge,
  IconPlus,
  IconRefresh,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentMark,
  Banner,
  Button,
  Disclosure,
  DropdownPanel,
  EmptyState,
  Form,
  IconButton,
  OpenWithMenu,
  SearchField,
  Select,
  Sheet,
  SideRow,
  SplitPane,
  TextField,
  formatBytes,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  governanceErrorMessage,
  normalizePathKey,
  projectErrorMessage,
  projectNavigation,
  useProjectSelection,
  useSessionsHost,
  useViewActive,
  type GateTier,
  type GitState,
  type ProjectGovernanceState,
  type ProjectOverview,
  type StorageScanResult,
} from "@ui/data";
import { useGithub } from "@ui/data/github-host";
import { OverviewTab } from "./overview-tab";
import { GitTab, type GitSubView } from "./git-tab";
import { GithubTab } from "./github-tab";
import { GovernanceTopbarPill } from "./governance-panels";
import { SessionsBudgetTab } from "./sessions-budget-tab";
import { StorageTab } from "./storage-tab";

const LOCAL_BRANCH_INITIAL_LIMIT = 20;
const OVERVIEW_CACHE_TTL_MS = 15_000;
const GIT_CACHE_TTL_MS = 10_000;

function overviewFingerprint(ov: ProjectOverview | null): string {
  if (!ov) return "";
  return `${ov.projectId}|${ov.totalFiles}|${ov.docs.length}|${ov.plans.length}|${ov.stack.length}|${ov.tests.length}|${ov.description ?? ""}`;
}

function gitFingerprint(g: GitState | null): string {
  if (!g) return "";
  const head = g.commits[0]?.hash ?? "";
  const wtSig = g.worktrees.map(w => `${w.id}:${w.branch ?? ""}:${w.head}:${w.dirtyFiles.length}:${w.ahead}:${w.behind}`).join(",");
  return `${g.projectId}|${g.activeWorktreeId ?? ""}|${g.baseBranch ?? ""}|${head}|${g.branches.length}|${g.tags.length}|${g.changes.length}|${g.conflicts.length}|${wtSig}`;
}

export function ProjectsPage() {
  const active = useViewActive("projects");
  const bridge = getProjectBridge();
  const sel = useProjectSelection();
  const { state: ghAccount } = useGithub();
  const sessionsHost = useSessionsHost(active);
  const allSessions = (sessionsHost.get().all ?? sessionsHost.get().list)?.sessions ?? [];

  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [projectQuery, setProjectQuery] = useState("");
  const [railQuery, setRailQuery] = useState("");
  const [showAllLocalBranches, setShowAllLocalBranches] = useState(false);
  const switcherRef = useRef<HTMLDivElement>(null);

  const [overview, setOverview] = useState<ProjectOverview | null>(null);
  const [overviewLoading, setOverviewLoading] = useState(false);
  const [overviewError, setOverviewError] = useState("");

  const [git, setGit] = useState<GitState | null>(null);
  const [gitLoading, setGitLoading] = useState(false);
  const [gitError, setGitError] = useState("");
  const [gitSubView, setGitSubView] = useState<GitSubView>("graph");
  const [worktreeId, setWorktreeId] = useState<string | null>(null);
  const [branchFilter, setBranchFilter] = useState<string | null>(null);
  const [gitQuery, setGitQuery] = useState("");
  const [fetching, setFetching] = useState(false);

  const [createWtOpen, setCreateWtOpen] = useState(false);
  const [newBranch, setNewBranch] = useState("");
  const [newBaseBranch, setNewBaseBranch] = useState("");
  const [newDirSuffix, setNewDirSuffix] = useState("");
  const [creatingWt, setCreatingWt] = useState(false);

  const [storageScope, setStorageScope] = useState<"project" | "all">("project");
  const [storageFocusWorktreeId, setStorageFocusWorktreeId] = useState<string | null>(null);
  const [storageResult, setStorageResult] = useState<StorageScanResult | null>(null);
  const [storageLoading, setStorageLoading] = useState(false);
  const [storageError, setStorageError] = useState("");
  const [governance, setGovernance] = useState<ProjectGovernanceState | null>(null);
  const [governanceLoading, setGovernanceLoading] = useState(false);
  const [governanceRunning, setGovernanceRunning] = useState(false);
  const [overviewSubTabSignal, setOverviewSubTabSignal] = useState<{ tab: "docs" | "stack" | "plans"; seq: number } | null>(null);
  const govSeqRef = useRef(0);
  const govRunSeqRef = useRef(0);
  const activeWorktreeIdRef = useRef<string | null>(null);

  const wtRef = useRef(worktreeId);
  wtRef.current = worktreeId;
  const branchRef = useRef(branchFilter);
  branchRef.current = branchFilter;
  const queryRef = useRef(gitQuery);
  queryRef.current = gitQuery;
  const storageScopeRef = useRef(storageScope);
  storageScopeRef.current = storageScope;
  const selTabRef = useRef(sel.tab);
  selTabRef.current = sel.tab;
  const loadSeqRef = useRef(0);
  const overviewSeqRef = useRef(0);
  const gitSeqRef = useRef(0);
  const storageSeqRef = useRef(0);
  const prevProjectIdRef = useRef<string | null>(null);
  const lastHandledSeqRef = useRef(0);
  const prevProjectsKeyRef = useRef<string>("");
  const projectCacheRef = useRef(
    new Map<string, { overview: ProjectOverview | null; git: GitState | null; overviewAt: number; gitAt: number }>(),
  );
  const storageCacheRef = useRef(new Map<string, StorageScanResult>());
  const storageDisplayedKeyRef = useRef<string | null>(null);

  const invalidateStorageCache = useCallback((projectId?: string | null) => {
    storageSeqRef.current += 1;
    storageCacheRef.current.delete("__all__");
    if (projectId) storageCacheRef.current.delete(projectId);
    else storageCacheRef.current.clear();
  }, []);

  const projectsKey = useMemo(() => [...sel.projects.map(p => p.id)].sort().join(","), [sel.projects]);
  useEffect(() => {
    if (prevProjectsKeyRef.current && prevProjectsKeyRef.current !== projectsKey) {
      invalidateStorageCache();
      setStorageResult(null);
      setStorageLoading(false);
    }
    prevProjectsKeyRef.current = projectsKey;
  }, [projectsKey, invalidateStorageCache]);

  useEffect(() => {
    if (!active) return;
    void sessionsHost.ensure("all");
    void projectNavigation.ensureList();
  }, [active, sessionsHost]);

  useEffect(() => {
    if (!active) setSwitcherOpen(false);
  }, [active]);

  useEffect(() => {
    if (!switcherOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!switcherRef.current?.contains(e.target as Node)) setSwitcherOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setSwitcherOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [switcherOpen]);

  const selectedProject = useMemo(
    () => sel.projects.find(p => p.id === sel.selectedId) ?? sel.projects[0] ?? null,
    [sel.projects, sel.selectedId],
  );

  const loadOverviewOnly = useCallback(async (projectId: string, force = false) => {
    if (!bridge) return;
    const reqSeq = ++overviewSeqRef.current;
    setOverviewLoading(true);
    setOverviewError("");
    const ovReply = await bridge.overview(projectId, force ? { force: true } : undefined);
    if (overviewSeqRef.current !== reqSeq || prevProjectIdRef.current !== projectId) return;
    setOverviewLoading(false);
    if (ovReply.ok) {
      setOverview(ovReply.overview);
      const prev = projectCacheRef.current.get(projectId);
      projectCacheRef.current.set(projectId, {
        overview: ovReply.overview,
        git: prev?.git ?? null,
        overviewAt: Date.now(),
        gitAt: prev?.gitAt ?? 0,
      });
    } else {
      setOverviewError(projectErrorMessage(ovReply.error));
    }
  }, [bridge]);

  const loadGitOnly = useCallback(async (
    projectId: string,
    opts?: { wtId?: string | null; br?: string | null; q?: string },
    force = false,
  ) => {
    if (!bridge) return;
    const reqSeq = ++gitSeqRef.current;
    const nextWt = opts && "wtId" in opts ? (opts.wtId ?? null) : wtRef.current;
    const nextBr = opts && "br" in opts ? (opts.br ?? null) : branchRef.current;
    const nextQ = opts && "q" in opts ? (opts.q ?? "") : queryRef.current;
    setGitLoading(true);
    setGitError("");
    const reply = await bridge.gitState(projectId, {
      worktreeId: nextWt,
      branch: nextBr,
      query: nextQ || null,
      limit: 120,
      ...(force ? { force: true } : {}),
    });
    if (gitSeqRef.current !== reqSeq || prevProjectIdRef.current !== projectId) return;
    setGitLoading(false);
    if (!reply.ok) {
      setGitError(projectErrorMessage(reply.error));
      return;
    }
    setGit(reply.git);
    projectNavigation.setActiveGit(reply.git);
    const isDefaultWorktree = !nextWt || reply.git.worktrees.find(w => w.id === nextWt)?.isMain === true;
    if (!nextBr && !nextQ && isDefaultWorktree) {
      const prev = projectCacheRef.current.get(projectId);
      projectCacheRef.current.set(projectId, {
        overview: prev?.overview ?? null,
        git: reply.git,
        overviewAt: prev?.overviewAt ?? 0,
        gitAt: Date.now(),
      });
    }
    if (reply.git.activeWorktreeId && nextWt !== reply.git.activeWorktreeId) {
      setWorktreeId(reply.git.activeWorktreeId);
    }
    if (reply.git.baseBranch) {
      setNewBaseBranch(prevBr => prevBr || reply.git.baseBranch || "");
    }
  }, [bridge]);

  const selectedProjectId = selectedProject?.id ?? null;

  const applyGovernanceState = useCallback((next: ProjectGovernanceState) => {
    if (next.projectId !== prevProjectIdRef.current) return;
    if (activeWorktreeIdRef.current && next.worktreeId !== activeWorktreeIdRef.current) return;
    setGovernance(next);
    setGovernanceRunning(next.running);
  }, []);

  const loadGovernance = useCallback(async (projectId: string, wtId?: string | null) => {
    if (!bridge?.governanceState) {
      setGovernance(null);
      setGovernanceRunning(false);
      return;
    }
    const reqSeq = ++govSeqRef.current;
    const expectedWt = wtId ?? null;
    setGovernanceLoading(true);
    try {
      const reply = await bridge.governanceState(projectId, expectedWt);
      if (
        govSeqRef.current !== reqSeq ||
        prevProjectIdRef.current !== projectId ||
        activeWorktreeIdRef.current !== expectedWt
      ) {
        return;
      }
      setGovernanceLoading(false);
      if (reply.ok) {
        setGovernance(reply.state);
        setGovernanceRunning(reply.state.running);
      }
    } catch {
      if (govSeqRef.current === reqSeq) setGovernanceLoading(false);
    }
  }, [bridge]);

  const handleRunGovernance = useCallback(async (tier: GateTier) => {
    if (!bridge?.governanceRun || !selectedProjectId) return;
    const targetProjectId = selectedProjectId;
    const targetWtId = activeWorktreeIdRef.current;
    const runSeq = ++govRunSeqRef.current;
    setGovernanceRunning(true);
    try {
      const reply = await bridge.governanceRun(targetProjectId, { worktreeId: targetWtId, tier });
      const stillCurrent =
        govRunSeqRef.current === runSeq &&
        prevProjectIdRef.current === targetProjectId &&
        activeWorktreeIdRef.current === targetWtId;
      if (!stillCurrent) return;
      setGovernanceRunning(false);
      if (!reply.ok) {
        if (reply.error !== "GOVERNANCE_CANCELED") {
          toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        }
        void loadGovernance(targetProjectId, targetWtId);
        return;
      }
      setGovernance(reply.state);
      toast.show(reply.run.verdictLabel, {
        tone: reply.run.overallStatus === "fail" || reply.run.overallStatus === "blocked" ? "warn" : undefined,
      });
    } catch (err) {
      if (
        govRunSeqRef.current === runSeq &&
        prevProjectIdRef.current === targetProjectId &&
        activeWorktreeIdRef.current === targetWtId
      ) {
        setGovernanceRunning(false);
        toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
      }
    }
  }, [bridge, selectedProjectId, loadGovernance]);

  const handleCancelGovernance = useCallback(async () => {
    if (!bridge?.governanceCancel || !selectedProjectId) return;
    govRunSeqRef.current += 1;
    setGovernanceRunning(false);
    await bridge.governanceCancel(selectedProjectId, activeWorktreeIdRef.current);
  }, [bridge, selectedProjectId]);

  useEffect(() => {
    if (!active || !selectedProjectId) return;
    const onRefreshRequest = () => {
      void loadOverviewOnly(selectedProjectId, true);
      void loadGitOnly(selectedProjectId, undefined, true);
      void loadGovernance(selectedProjectId, activeWorktreeIdRef.current);
    };
    window.addEventListener("projects-refresh-request", onRefreshRequest);
    return () => window.removeEventListener("projects-refresh-request", onRefreshRequest);
  }, [active, selectedProjectId, loadOverviewOnly, loadGitOnly, loadGovernance]);

  useEffect(() => {
    if (!active || !selectedProjectId || !bridge) return;
    const reqSeq = ++loadSeqRef.current;
    overviewSeqRef.current += 1;
    gitSeqRef.current += 1;
    const isSwitch = prevProjectIdRef.current !== selectedProjectId;
    const explicitFocus = sel.seq !== lastHandledSeqRef.current;
    prevProjectIdRef.current = selectedProjectId;
    lastHandledSeqRef.current = sel.seq;

    const initialWt = sel.focusWorktreeId ?? (isSwitch ? null : wtRef.current);
    if (isSwitch || sel.focusWorktreeId) {
      setWorktreeId(initialWt);
      setBranchFilter(null);
      setGitQuery("");
      setNewBaseBranch("");
      setShowAllLocalBranches(false);
    }
    if (sel.focusCommitHash) setGitSubView("graph");

    const cached = projectCacheRef.current.get(selectedProjectId);
    const now = Date.now();
    const overviewFresh = Boolean(cached?.overview) && now - (cached?.overviewAt ?? 0) < OVERVIEW_CACHE_TTL_MS;
    const gitFresh = Boolean(cached?.git) && !sel.focusWorktreeId && now - (cached?.gitAt ?? 0) < GIT_CACHE_TTL_MS;

    if (isSwitch) {
      setOverview(cached?.overview ?? null);
      setGit(cached?.git ?? null);
      if (cached?.git) projectNavigation.setActiveGit(cached.git);
      setStorageFocusWorktreeId(null);
      if (storageScopeRef.current === "project") {
        storageSeqRef.current += 1;
        setStorageLoading(false);
        setStorageResult(storageCacheRef.current.get(selectedProjectId) ?? null);
        setStorageError("");
      }
    }

    const needOverview = explicitFocus || !overviewFresh;
    const needGit = explicitFocus || !gitFresh;

    setOverviewError("");
    setGitError("");
    if (needOverview) {
      setOverviewLoading(!cached?.overview);
      const prevOvFp = overviewFingerprint(cached?.overview ?? null);
      void bridge.overview(selectedProjectId).then(ovReply => {
        if (loadSeqRef.current !== reqSeq) return;
        setOverviewLoading(false);
        if (ovReply.ok) {
          const nextFp = overviewFingerprint(ovReply.overview);
          const prevCache = projectCacheRef.current.get(selectedProjectId);
          projectCacheRef.current.set(selectedProjectId, {
            overview: ovReply.overview,
            git: prevCache?.git ?? null,
            overviewAt: Date.now(),
            gitAt: prevCache?.gitAt ?? 0,
          });
          if (isSwitch || !prevOvFp || nextFp !== prevOvFp) {
            setOverview(ovReply.overview);
          }
        } else {
          if (isSwitch && !cached?.overview) setOverview(null);
          setOverviewError(projectErrorMessage(ovReply.error));
        }
      });
    } else {
      setOverviewLoading(false);
    }

    if (needGit) {
      setGitLoading(!cached?.git);
      const prevGitFp = gitFingerprint(cached?.git ?? null);
      void bridge.gitState(selectedProjectId, { worktreeId: initialWt, limit: 120 }).then(gitReply => {
        if (loadSeqRef.current !== reqSeq) return;
        setGitLoading(false);
        if (gitReply.ok) {
          const nextFp = gitFingerprint(gitReply.git);
          const isDefaultWorktree = !initialWt || gitReply.git.worktrees.find(w => w.id === initialWt)?.isMain === true;
          if (isDefaultWorktree) {
            const prevCache = projectCacheRef.current.get(selectedProjectId);
            projectCacheRef.current.set(selectedProjectId, {
              overview: prevCache?.overview ?? null,
              git: gitReply.git,
              overviewAt: prevCache?.overviewAt ?? 0,
              gitAt: Date.now(),
            });
          }
          if (isSwitch || !prevGitFp || nextFp !== prevGitFp) {
            setGit(gitReply.git);
            projectNavigation.setActiveGit(gitReply.git);
            if (gitReply.git.activeWorktreeId) setWorktreeId(gitReply.git.activeWorktreeId);
            if (gitReply.git.baseBranch) setNewBaseBranch(gitReply.git.baseBranch);
          }
        } else {
          if (isSwitch && !cached?.git) {
            setGit(null);
            projectNavigation.setActiveGit(null);
          }
          setGitError(projectErrorMessage(gitReply.error));
        }
      });
    } else {
      setGitLoading(false);
    }
  }, [active, selectedProjectId, sel.seq, sel.focusWorktreeId, sel.focusCommitHash, bridge]);

  const filteredProjects = useMemo(() => {
    if (!switcherOpen) return [];
    const q = projectQuery.trim().toLowerCase();
    if (!q) return sel.projects;
    return sel.projects.filter(p =>
      p.name.toLowerCase().includes(q) ||
      p.root.toLowerCase().includes(q) ||
      (p.branch ?? "").toLowerCase().includes(q) ||
      (p.remoteRepo ?? "").toLowerCase().includes(q),
    );
  }, [switcherOpen, sel.projects, projectQuery]);

  const normalizedSessions = useMemo(
    () => allSessions
      .map(s => ({ key: normalizePathKey(s.cwd), agent: s.agent }))
      .filter(item => Boolean(item.key)),
    [allSessions],
  );

  const agentsForProject = useCallback((worktreePaths: string[]) => {
    const roots = worktreePaths.map(normalizePathKey).filter(Boolean);
    if (!roots.length || !normalizedSessions.length) return [];
    const seen = new Set<string>();
    for (const s of normalizedSessions) {
      if (roots.some(r => s.key === r || s.key.startsWith(r + "/"))) {
        seen.add(s.agent);
        if (seen.size >= 4) break;
      }
    }
    return [...seen];
  }, [normalizedSessions]);

  const activeWorktree = useMemo(
    () => git?.worktrees.find(w => w.id === (worktreeId ?? git.activeWorktreeId)) ?? git?.worktrees[0] ?? null,
    [git, worktreeId],
  );
  const activeWorktreeId = activeWorktree?.id ?? null;
  activeWorktreeIdRef.current = activeWorktreeId;

  useEffect(() => {
    if (!active || !selectedProjectId) return;
    govRunSeqRef.current += 1;
    setGovernanceRunning(false);
    setGovernance(prev => (
      prev && prev.projectId === selectedProjectId && (!activeWorktreeId || prev.worktreeId === activeWorktreeId)
        ? prev
        : null
    ));
    void loadGovernance(selectedProjectId, activeWorktreeId);
  }, [active, selectedProjectId, activeWorktreeId, loadGovernance]);

  const railNeedle = railQuery.trim().toLowerCase();
  const visibleWorktrees = useMemo(() => {
    const list = git?.worktrees ?? [];
    if (!railNeedle) return list;
    return list.filter(w => w.name.toLowerCase().includes(railNeedle) || (w.branch ?? "").toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const worktreeAgentsById = useMemo(() => {
    const map = new Map<string, string[]>();
    if (!visibleWorktrees.length || !normalizedSessions.length) return map;
    for (const wt of visibleWorktrees) {
      const key = normalizePathKey(wt.path);
      if (!key) continue;
      const seen = new Set<string>();
      for (const s of normalizedSessions) {
        if (s.key === key || s.key.startsWith(key + "/")) {
          seen.add(s.agent);
          if (seen.size >= 3) break;
        }
      }
      if (seen.size) map.set(wt.id, [...seen]);
    }
    return map;
  }, [visibleWorktrees, normalizedSessions]);

  const localBranches = useMemo(() => {
    const list = (git?.branches ?? []).filter(b => !b.remote);
    if (!railNeedle) return list;
    return list.filter(b => b.shortName.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const displayedLocalBranches = useMemo(
    () => (railNeedle || showAllLocalBranches ? localBranches : localBranches.slice(0, LOCAL_BRANCH_INITIAL_LIMIT)),
    [localBranches, railNeedle, showAllLocalBranches],
  );

  const remoteBranches = useMemo(() => {
    const list = (git?.branches ?? []).filter(b => b.remote);
    if (!railNeedle) return list;
    return list.filter(b => b.shortName.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const visibleTags = useMemo(() => {
    const list = git?.tags ?? [];
    if (!railNeedle) return list;
    return list.filter(t => t.name.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const conflictCount = git?.conflicts.length ?? selectedProject?.conflictCount ?? 0;
  const dirtyCount = git?.changes.length ?? selectedProject?.dirtyCount ?? 0;

  const handleFetch = async () => {
    if (!bridge || !selectedProject) return;
    setFetching(true);
    const reply = await bridge.gitFetch(selectedProject.id);
    setFetching(false);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    toast.show("已同步远程仓库状态");
    await loadGitOnly(selectedProject.id, undefined, true);
  };

  const handleCreateWorktree = async () => {
    if (!bridge || !selectedProject || !newBranch.trim()) return;
    setCreatingWt(true);
    const reply = await bridge.worktreeCreate(selectedProject.id, {
      branch: newBranch.trim(),
      baseBranch: newBaseBranch || git?.baseBranch || null,
      dirName: newDirSuffix.trim() || null,
    });
    setCreatingWt(false);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    toast.show("已创建工作树：" + reply.worktreePath);
    setCreateWtOpen(false);
    setNewBranch("");
    setNewDirSuffix("");
    invalidateStorageCache(selectedProject.id);
    setStorageResult(null);
    await loadGitOnly(selectedProject.id, undefined, true);
    void projectNavigation.refreshList();
  };

  const loadStorage = useCallback(async (opts?: { projectId?: string | null; scope?: "project" | "all"; force?: boolean }) => {
    if (!bridge?.storageInspect) return;
    const nextScope = opts?.scope ?? storageScope;
    const targetProjectId = nextScope === "all" ? null : (opts?.projectId ?? selectedProjectId);
    if (nextScope === "project" && !targetProjectId) return;
    const cacheKey = nextScope === "all" ? "__all__" : targetProjectId!;
    if (!opts?.force) {
      const cached = storageCacheRef.current.get(cacheKey);
      if (cached) {
        storageSeqRef.current += 1;
        storageDisplayedKeyRef.current = cacheKey;
        setStorageLoading(false);
        setStorageResult(cached);
        setStorageError("");
        return;
      }
    }
    const reqSeq = ++storageSeqRef.current;
    // Clear stale single-project or previous-scope data immediately so switching to 全部项目
    // never lingers on the old page while scanning.
    if (storageDisplayedKeyRef.current !== cacheKey) {
      storageDisplayedKeyRef.current = null;
      setStorageResult(null);
    }
    setStorageLoading(true);
    setStorageError("");
    try {
      const reply = await bridge.storageInspect({
        projectId: targetProjectId,
        scope: nextScope,
      });
      if (storageSeqRef.current !== reqSeq) return;
      setStorageLoading(false);
      if (reply.ok) {
        storageCacheRef.current.set(cacheKey, reply.storage);
        storageDisplayedKeyRef.current = cacheKey;
        setStorageResult(reply.storage);
      } else {
        const msg = projectErrorMessage(reply.error);
        setStorageError(msg);
        if (selTabRef.current !== "storage") {
          toast.show(msg, { tone: "warn" });
        }
      }
    } catch (err) {
      if (storageSeqRef.current !== reqSeq) return;
      setStorageLoading(false);
      const msg = projectErrorMessage(err instanceof Error ? err.message : "PROJECT_STORAGE_UNAVAILABLE");
      setStorageError(msg);
      if (selTabRef.current !== "storage") {
        toast.show(msg, { tone: "warn" });
      }
    }
  }, [bridge, storageScope, selectedProjectId]);

  useEffect(() => {
    if (!active || sel.tab !== "storage") return;
    if (storageScope === "project" && !selectedProjectId) return;
    void loadStorage({ projectId: selectedProjectId, scope: storageScope });
  }, [active, sel.tab, storageScope, selectedProjectId, loadStorage]);

  const currentProjectStorageBytes = useMemo(() => {
    if (!selectedProjectId) return null;
    const cached = storageCacheRef.current.get(selectedProjectId);
    if (cached) return cached.totalBytes;
    if (storageResult) {
      const matching = storageResult.groups.filter(g => g.projectId === selectedProjectId);
      if (matching.length > 0 || (storageResult.scope === "project" && storageResult.scannedProjects > 0)) {
        return matching.reduce((sum, g) => sum + g.totalBytes, 0);
      }
    }
    return null;
  }, [selectedProjectId, storageResult]);

  const storageByWorktreeId = useMemo(() => {
    if (!selectedProjectId) return null;
    const source = storageCacheRef.current.get(selectedProjectId) ?? storageResult;
    if (!source) return null;
    const matching = source.groups.filter(g => g.projectId === selectedProjectId);
    if (!matching.length) return null;
    const map: Record<string, number> = {};
    for (const g of matching) {
      map[g.worktreeId] = g.totalBytes;
    }
    return map;
  }, [selectedProjectId, storageResult]);

  const openGitView = (view: GitSubView) => {
    setGitSubView(view);
    projectNavigation.setTab("git");
  };

  const gitRailTail = git?.isGit
    ? conflictCount > 0
      ? `⚠${conflictCount}`
      : dirtyCount > 0
        ? `${dirtyCount}改`
        : String(git.worktrees.length)
    : undefined;

  const navItems: {
    key: string;
    label: string;
    selected: boolean;
    icon: typeof IconFileText;
    tail?: string;
    onClick: () => void;
  }[] = [
    {
      key: "overview",
      label: "概览与文档",
      selected: sel.tab === "overview",
      icon: IconFileText,
      tail: overview ? String(overview.docs.length) : undefined,
      onClick: () => projectNavigation.setTab("overview"),
    },
    {
      key: "git",
      label: "Git 与工作树",
      selected: sel.tab === "git",
      icon: IconGitFork,
      tail: gitRailTail,
      onClick: () => projectNavigation.setTab("git"),
    },
    {
      key: "storage",
      label: "空间与产物",
      selected: sel.tab === "storage",
      icon: IconDatabase,
      tail: currentProjectStorageBytes !== null ? formatBytes(currentProjectStorageBytes) : undefined,
      onClick: () => {
        setStorageFocusWorktreeId(null);
        projectNavigation.setTab("storage");
      },
    },
    {
      key: "github",
      label: "GitHub",
      selected: sel.tab === "github",
      icon: IconGitMerge,
      tail: ghAccount.connection.status === "connected" && ghAccount.repoCatalog ? String(ghAccount.repoCatalog.length) : undefined,
      onClick: () => projectNavigation.setTab("github"),
    },
    {
      key: "sessions",
      label: "会话与预算",
      selected: sel.tab === "sessions",
      icon: IconChartBar,
      onClick: () => projectNavigation.setTab("sessions"),
    },
  ];

  const reloadSelectedGit = async (opts?: { wtId?: string | null; br?: string | null; q?: string }) => {
    if (!selectedProject) return;
    await loadGitOnly(selectedProject.id, opts, !opts);
  };

  return (
    <ReactActivity mode={active ? "visible" : "hidden"}>
      <div className="pj-workbench" data-projects-page>
        <header className="pj-topbar" aria-label="项目工作台工具栏">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <div ref={switcherRef} className="relative min-w-0 shrink-0">
              <button
                type="button"
                className="pj-switcher-trigger"
                aria-expanded={switcherOpen}
                aria-haspopup="listbox"
                data-project-switcher
                onClick={() => setSwitcherOpen(open => !open)}
                title={selectedProject?.root ?? "选择或添加本地项目"}
              >
                {conflictCount > 0 ? (
                  <IconAlertTriangle size={14} className="shrink-0 text-destructive" aria-hidden="true" />
                ) : (
                  <IconGitFork size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                )}
                <span className="min-w-0 truncate font-semibold text-foreground">
                  {selectedProject ? selectedProject.name : sel.loading ? "发现项目中…" : "选择项目"}
                </span>
                {selectedProject && selectedProject.worktreeCount > 1 ? (
                  <span className="pj-pill pj-pill-neutral shrink-0">{"WT " + selectedProject.worktreeCount}</span>
                ) : null}
                <IconChevronDown size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
              </button>

              <DropdownPanel open={switcherOpen} className="pj-switcher-panel" role="dialog" aria-label="切换本地项目">
                {switcherOpen ? (
                  <>
                    <div className="p-2">
                      <SearchField
                        value={projectQuery}
                        onChange={setProjectQuery}
                        placeholder="筛选项目 / 分支 / 路径…"
                        variant="filled"
                        aria-label="筛选项目"
                      />
                    </div>
                    <div className="pj-switcher-list" data-project-sidebar-list role="listbox" aria-label="项目列表">
                      {filteredProjects.map(project => {
                        const isSelected = selectedProject?.id === project.id;
                        const agents = agentsForProject([project.root, ...project.worktreePaths, ...(project.aliasPaths ?? [])]);
                        return (
                          <SideRow
                            key={project.id}
                            selected={isSelected}
                            onClick={() => {
                              projectNavigation.selectProject(project.id);
                              setSwitcherOpen(false);
                            }}
                            attributes={{ "data-project-nav": project.id }}
                            lead={
                              project.conflictCount > 0 ? (
                                <IconAlertTriangle size={14} className="text-destructive" aria-label={project.conflictCount + " 项冲突风险"} />
                              ) : (
                                <IconGitFork size={14} className="text-muted-foreground" aria-hidden="true" />
                              )
                            }
                            tail={project.worktreeCount > 1 ? `WT ${project.worktreeCount}` : project.dirtyCount ? `${project.dirtyCount}改` : undefined}
                            below={
                              <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-micro text-muted-foreground">
                                <span className="min-w-0 flex-1 truncate">{project.branch || (project.isGit ? "Git" : "目录")}</span>
                                {agents.map(ag => <AgentMark key={ag} agent={ag} variant="icon" size={16} />)}
                              </span>
                            }
                            actions={
                              <span className="flex items-center gap-0.5">
                                <IconButton
                                  icon={IconFolder}
                                  label={"打开 " + project.name + " 目录"}
                                  size="compact"
                                  onClick={() => void bridge?.openFolder(project.id)}
                                />
                                {project.source !== "session" ? (
                                  <IconButton
                                    icon={IconTrash}
                                    label={"从列表移除 " + project.name}
                                    size="compact"
                                    onClick={() => void projectNavigation.removeProject(project.id)}
                                  />
                                ) : null}
                              </span>
                            }
                            title={project.root}
                          >
                            <span className="block truncate font-medium">{project.name}</span>
                          </SideRow>
                        );
                      })}
                      {!filteredProjects.length ? <EmptyState message="没有匹配的项目。" /> : null}
                    </div>
                    <div className="flex items-center justify-between gap-2 bg-surface-1 px-2.5 py-2">
                      <Button
                        variant="secondary"
                        size="compact"
                        leadingIcon={IconPlus}
                        disabled={!bridge}
                        onClick={() => {
                          setSwitcherOpen(false);
                          void projectNavigation.addProject();
                        }}
                      >
                        {"添加本地项目"}
                      </Button>
                      <div className="flex items-center gap-1.5">
                        <span className="text-micro text-muted-foreground tabular-nums">{sel.projects.length + " 个项目"}</span>
                        <Button
                          variant="ghost"
                          size="compact"
                          leadingIcon={IconRefresh}
                          onClick={() => void projectNavigation.refreshList()}
                        >
                          {"重新发现"}
                        </Button>
                      </div>
                    </div>
                  </>
                ) : null}
              </DropdownPanel>
            </div>

            {selectedProject?.isGit && git?.worktrees?.length ? (
              <div className="pj-wt-select min-w-0">
                <Select
                  size="compact"
                  aria-label="选择活动 Worktree"
                  value={activeWorktree?.id ?? git.worktrees[0].id}
                  onChange={nextId => {
                    setWorktreeId(nextId);
                    void loadGitOnly(selectedProject.id, { wtId: nextId });
                  }}
                  options={git.worktrees.map(wt => ({
                    value: wt.id,
                    label: `${wt.name}${wt.branch ? ` (${wt.branch})` : " (detached)"}${wt.dirtyFiles.length ? ` · ${wt.dirtyFiles.length}改` : ""}`,
                  }))}
                />
              </div>
            ) : null}

            {selectedProject?.isGit && activeWorktree && (activeWorktree.ahead > 0 || activeWorktree.behind > 0) ? (
              <span className="pj-pill pj-pill-neutral pj-top-extra shrink-0 tabular-nums">
                {"↑" + activeWorktree.ahead + " ↓" + activeWorktree.behind}
              </span>
            ) : null}

            {selectedProject?.isGit && conflictCount > 0 ? (
              <button
                type="button"
                data-project-conflict-pill
                className="pj-pill pj-pill-error shrink-0 cursor-pointer"
                onClick={() => openGitView("worktrees")}
                title="查看多 Agent Worktree 冲突检测矩阵"
              >
                <IconAlertTriangle size={12} aria-hidden="true" />
                <span>{conflictCount + " 冲突"}</span>
              </button>
            ) : null}

            <GovernanceTopbarPill
              state={governance}
              running={governanceRunning}
              onClick={() => {
                projectNavigation.setTab("overview");
                setOverviewSubTabSignal(prev => ({ tab: "plans", seq: (prev?.seq ?? 0) + 1 }));
              }}
            />
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {selectedProject?.isGit ? (
              <>
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconRefresh}
                  loading={fetching}
                  onClick={() => void handleFetch()}
                >
                  {"Fetch"}
                </Button>
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconPlus}
                  onClick={() => setCreateWtOpen(true)}
                >
                  <span className="pj-wt-btn-label">{"新建 Worktree"}</span>
                </Button>
              </>
            ) : (
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconPlus}
                disabled={!bridge}
                onClick={() => void projectNavigation.addProject()}
              >
                {"添加项目"}
              </Button>
            )}
            {selectedProject ? (
              <OpenWithMenu
                targetKind="dir"
                onOpen={async appId => {
                  if (!bridge?.openWith) {
                    if (appId === "explorer") void bridge?.openFolder(selectedProject.id, activeWorktree?.id);
                    else toast.show("请在桌面端中使用本机编辑器打开方式", { tone: "warn" });
                    return;
                  }
                  const reply = await bridge.openWith(selectedProject.id, appId, { worktreeId: activeWorktree?.id ?? null });
                  if (!reply.ok) toast.show(projectErrorMessage(reply.error, "打开项目失败"), { tone: "warn" });
                }}
              />
            ) : null}
            {selectedProject ? (
              <IconButton
                icon={IconFolder}
                label={"打开 " + selectedProject.name + " 目录"}
                size="compact"
                onClick={() => void bridge?.openFolder(selectedProject.id, activeWorktree?.id)}
              />
            ) : null}
            <span className="shrink-0">
              <IconButton
                icon={IconRefresh}
                label="刷新项目列表"
                size="compact"
                loading={sel.loading}
                onClick={() => void projectNavigation.refreshList()}
              />
            </span>
          </div>
        </header>

        {sel.error ? (
          <div className="px-3 pt-2">
            <Banner tone="error">{sel.error}</Banner>
          </div>
        ) : null}

        <div className="pj-workbench-body">
          <SplitPane
            direction="horizontal"
            initialSize={244}
            minFirst={204}
            minSecond={440}
            storageKey="qd.projects.rail.v1"
            ariaLabel="调整左侧项目导航与工作区宽度"
            first={
              <aside className="pj-rail overflow-hidden" aria-label="项目功能与分支导航" data-projects-rail>
                <div className="pj-nav-list shrink-0" role="tablist" aria-label="项目工作台视图">
                  {navItems.map(item => {
                    const Icon = item.icon;
                    return (
                      <button
                        key={item.key}
                        type="button"
                        role="tab"
                        aria-selected={item.selected}
                        data-selected={item.selected ? "true" : undefined}
                        className="pj-nav-item"
                        onClick={item.onClick}
                      >
                        <Icon size={15} className="shrink-0" aria-hidden="true" />
                        <span className="min-w-0 flex-1 truncate text-left">{item.label}</span>
                        {item.tail ? (
                          <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">{item.tail}</span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>

                {selectedProject?.isGit && !git && gitLoading ? (
                  <div className="pj-skeleton" aria-busy="true" aria-label="正在加载 Worktree 与分支列表">
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-bar" />
                  </div>
                ) : null}

                {selectedProject?.isGit && git?.isGit ? (
                  <div className="pj-rail-git min-h-0 flex-1 overflow-y-auto overflow-x-hidden overscroll-contain" data-projects-rail-git>
                    <div className="pj-rail-search">
                      <SearchField
                        value={railQuery}
                        onChange={setRailQuery}
                        placeholder="筛选 Worktree / 分支…"
                        variant="filled"
                        aria-label="筛选分支与工作树"
                      />
                    </div>

                    <Disclosure
                      defaultOpen
                      summary={<span className="text-micro font-semibold text-muted-foreground">{"并行 Worktrees (" + visibleWorktrees.length + ")"}</span>}
                    >
                      <div className="flex flex-col gap-0.5">
                        {visibleWorktrees.map(wt => {
                          const uniqueAgents = worktreeAgentsById.get(wt.id) ?? [];
                          const wtConflict = git.conflicts.some(c => c.worktreeIds.includes(wt.id));
                          return (
                            <SideRow
                              key={wt.id}
                              selected={activeWorktree?.id === wt.id}
                              onClick={() => {
                                setWorktreeId(wt.id);
                                if (sel.tab !== "git") projectNavigation.setTab("git");
                                void loadGitOnly(selectedProject.id, { wtId: wt.id });
                              }}
                              lead={<IconGitFork size={13} className={wtConflict ? "text-destructive" : "text-muted-foreground"} aria-hidden="true" />}
                              tail={wt.dirtyFiles.length ? String(wt.dirtyFiles.length) : undefined}
                                below={
                                  <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-micro text-muted-foreground">
                                    <span className="min-w-0 flex-1 truncate" title={wt.branch || "(detached)"}>{wt.branch || "(detached)"}</span>
                                    {uniqueAgents.length ? (
                                      <span className="flex shrink-0 items-center gap-0.5">
                                        {uniqueAgents.map(ag => (
                                          <AgentMark key={ag} agent={ag} variant="icon" size={16} />
                                        ))}
                                      </span>
                                    ) : null}
                                  </span>
                                }
                                title={wt.path}
                              >
                                <span className="block truncate">{wt.isMain ? `${wt.name} (主)` : wt.name}</span>
                              </SideRow>
                          );
                        })}
                      </div>
                    </Disclosure>

                    <Disclosure
                      defaultOpen
                      summary={<span className="text-micro font-semibold text-muted-foreground">{"本地分支 (" + localBranches.length + ")"}</span>}
                    >
                      <div className="flex flex-col gap-0.5">
                        <SideRow
                          selected={branchFilter === null}
                          onClick={() => {
                            setBranchFilter(null);
                            openGitView("graph");
                            void loadGitOnly(selectedProject.id, { br: null });
                          }}
                        >
                          {"全部分支"}
                        </SideRow>
                        {displayedLocalBranches.map(br => (
                          <SideRow
                            key={br.name}
                            selected={branchFilter === br.shortName}
                            onClick={() => {
                              setBranchFilter(br.shortName);
                              openGitView("graph");
                              void loadGitOnly(selectedProject.id, { br: br.shortName });
                            }}
                            lead={<IconGitBranch size={13} aria-hidden="true" />}
                            tail={br.ahead || br.behind ? `↑${br.ahead}↓${br.behind}` : undefined}
                            title={br.shortName}
                          >
                            <span className="block truncate">{br.shortName}</span>
                          </SideRow>
                        ))}
                        {!railNeedle && localBranches.length > displayedLocalBranches.length ? (
                          <Button
                            variant="ghost"
                            size="compact"
                            onClick={() => setShowAllLocalBranches(true)}
                          >
                            {"展开其余 " + (localBranches.length - displayedLocalBranches.length) + " 个分支"}
                          </Button>
                        ) : null}
                      </div>
                    </Disclosure>

                    {remoteBranches.length ? (
                      <Disclosure summary={<span className="text-micro font-semibold text-muted-foreground">{"远程分支 (" + remoteBranches.length + ")"}</span>}>
                        <div className="flex flex-col gap-0.5">
                          {remoteBranches.slice(0, 40).map(br => (
                            <SideRow
                              key={br.name}
                              selected={branchFilter === br.shortName}
                              onClick={() => {
                                setBranchFilter(br.shortName);
                                openGitView("graph");
                                void loadGitOnly(selectedProject.id, { br: br.shortName });
                              }}
                              title={br.shortName}
                            >
                              <span className="block truncate">{br.shortName}</span>
                            </SideRow>
                          ))}
                        </div>
                      </Disclosure>
                    ) : null}

                    {visibleTags.length ? (
                      <Disclosure summary={<span className="text-micro font-semibold text-muted-foreground">{"Tags (" + visibleTags.length + ")"}</span>}>
                        <div className="flex flex-col gap-0.5">
                          {visibleTags.slice(0, 30).map(t => (
                            <SideRow
                              key={t.name}
                              selected={branchFilter === t.name}
                              onClick={() => {
                                setBranchFilter(t.name);
                                openGitView("graph");
                                void loadGitOnly(selectedProject.id, { br: t.name });
                              }}
                              title={t.name}
                            >
                              <span className="block truncate">{t.name}</span>
                            </SideRow>
                          ))}
                        </div>
                      </Disclosure>
                    ) : null}
                  </div>
                ) : null}
              </aside>
            }
            second={
              <div className="pj-workspace">
                {sel.tab === "storage" ? (
                  <StorageTab
                    project={selectedProject}
                    projectCount={sel.projects.length}
                    storage={storageResult}
                    loading={storageLoading}
                    error={storageError}
                    scope={storageScope}
                    focusWorktreeId={storageFocusWorktreeId}
                    onScopeChange={next => {
                      storageSeqRef.current += 1;
                      setStorageLoading(false);
                      setStorageScope(next);
                      const key = next === "all" ? "__all__" : selectedProjectId;
                      setStorageResult(key ? (storageCacheRef.current.get(key) ?? null) : null);
                      setStorageError("");
                    }}
                    onClearFocusWorktree={() => setStorageFocusWorktreeId(null)}
                    onRefresh={() => void loadStorage({ projectId: selectedProjectId, scope: storageScope, force: true })}
                    onCleaned={() => {
                      storageCacheRef.current.clear();
                      void loadStorage({ projectId: selectedProjectId, scope: storageScope, force: true });
                    }}
                    onOpenFolder={(pid, wtId) => void bridge?.openFolder(pid, wtId)}
                  />
                ) : sel.tab === "sessions" ? (
                  <SessionsBudgetTab
                    project={selectedProject}
                    git={git}
                    governance={governance}
                    worktreeId={activeWorktreeId}
                    onGovernanceStateChange={applyGovernanceState}
                    onOpenGovernance={() => {
                      projectNavigation.setTab("overview");
                      setOverviewSubTabSignal(prev => ({ tab: "plans", seq: (prev?.seq ?? 0) + 1 }));
                    }}
                    active={active && sel.tab === "sessions"}
                  />
                ) : sel.tab === "github" ? (
                  <GithubTab
                    project={selectedProject}
                    git={git}
                    governance={governance}
                    onJumpCommit={sha => {
                      if (!selectedProject) return;
                      setGitSubView("graph");
                      projectNavigation.focusProject({
                        projectId: selectedProject.id,
                        tab: "git",
                        commitHash: sha,
                      });
                    }}
                  />
                ) : sel.loading && !selectedProject ? (
                  <div className="pj-skeleton" data-projects-loading aria-busy="true" aria-label="正在加载本地项目与 Git 工作树">
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-grid">
                      <div className="pj-skeleton-block" />
                      <div className="pj-skeleton-block" />
                    </div>
                    <span className="text-caption text-muted-foreground">{"正在发现本地项目、文档、Git 提交图谱与并行工作树…"}</span>
                  </div>
                ) : !selectedProject ? (
                  <div className="flex flex-1 items-center justify-center p-6">
                    <EmptyState
                      message="还没有发现本地项目，点击「添加本地项目」选择本地代码仓库根目录。"
                      action={
                        <Button variant="primary" size="compact" leadingIcon={IconPlus} disabled={!bridge} onClick={() => void projectNavigation.addProject()}>
                          {"添加本地项目"}
                        </Button>
                      }
                    />
                  </div>
                ) : (
                  <>
                    {sel.tab === "overview" ? (
                      <OverviewTab
                        project={selectedProject}
                        overview={overview}
                        loading={overviewLoading}
                        error={overviewError}
                        worktreeId={activeWorktreeId}
                        governance={governance}
                        governanceLoading={governanceLoading}
                        governanceRunning={governanceRunning}
                        focusSubTabSignal={overviewSubTabSignal}
                        onRunGovernance={tier => void handleRunGovernance(tier)}
                        onCancelGovernance={() => void handleCancelGovernance()}
                        onRefreshGovernance={() => void loadGovernance(selectedProject.id, activeWorktreeId)}
                        onGovernanceStateChange={applyGovernanceState}
                        onRefresh={() => void loadOverviewOnly(selectedProject.id, true)}
                        onOpenGit={() => openGitView("graph")}
                      />
                    ) : null}
                    {sel.tab === "git" ? (
                      <GitTab
                        active={active && sel.tab === "git"}
                        project={selectedProject}
                        git={git}
                        governance={governance}
                        onOpenGovernance={() => {
                          projectNavigation.setTab("overview");
                          setOverviewSubTabSignal(prev => ({ tab: "plans", seq: (prev?.seq ?? 0) + 1 }));
                        }}
                        loading={gitLoading}
                        error={gitError}
                        subView={gitSubView}
                        onSubViewChange={setGitSubView}
                        worktreeId={worktreeId}
                        onWorktreeChange={setWorktreeId}
                        branchFilter={branchFilter}
                        onBranchFilterChange={setBranchFilter}
                        query={gitQuery}
                        onQueryChange={setGitQuery}
                        focusCommitHash={sel.focusCommitHash}
                        onReloadGit={reloadSelectedGit}
                        onOpenFolder={wtId => void bridge?.openFolder(selectedProject.id, wtId)}
                        storageByWorktreeId={storageByWorktreeId}
                        storageScanning={storageLoading}
                        onScanStorage={bridge?.storageInspect ? () => {
                          if (selectedProject) {
                            void loadStorage({ projectId: selectedProject.id, scope: "project", force: true });
                          }
                        } : undefined}
                        onOpenStorage={wtId => {
                          setStorageScope("project");
                          setStorageFocusWorktreeId(wtId);
                          projectNavigation.setTab("storage");
                          if (wtId === null && selectedProject) {
                            void loadStorage({ projectId: selectedProject.id, scope: "project", force: true });
                          }
                        }}
                        onWorktreeRemoved={() => {
                          invalidateStorageCache(selectedProject.id);
                          setStorageResult(null);
                        }}
                      />
                    ) : null}
                  </>
                )}
              </div>
            }
          />
        </div>

        <Sheet
          open={createWtOpen}
          onOpenChange={setCreateWtOpen}
          title="新建并行 Git Worktree"
          description="为多个 Agent 分配相互独立的分支和工作目录，避免在同一目录互相覆盖文件。"
        >
          {createWtOpen ? (
            <Form onSubmit={() => void handleCreateWorktree()} aria-label="创建工作树">
              <TextField
                label="分支名称"
                value={newBranch}
                onChange={setNewBranch}
                placeholder="例如 codex/feature-git-ui"
                required
              />
              {localBranches.length ? (
                <Select
                  aria-label="基准分支"
                  value={newBaseBranch || git?.baseBranch || localBranches[0].shortName}
                  onChange={setNewBaseBranch}
                  options={localBranches.map(b => ({ value: b.shortName, label: "基于 " + b.shortName }))}
                />
              ) : null}
              <TextField
                label="目录后缀（可选）"
                value={newDirSuffix}
                onChange={setNewDirSuffix}
                placeholder="留空则按分支名生成相邻目录"
              />
              <div className="flex justify-end gap-2 pt-2">
                <Button variant="ghost" onClick={() => setCreateWtOpen(false)}>{"取消"}</Button>
                <Button variant="primary" type="submit" loading={creatingWt}>{"创建 Worktree"}</Button>
              </div>
            </Form>
          ) : null}
        </Sheet>
      </div>
    </ReactActivity>
  );
}
