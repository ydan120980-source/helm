import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  IconAlertTriangle,
  IconChartBar,
  IconChevronDown,
  IconDatabase,
  IconDots,
  IconFileText,
  IconFolder,
  IconGitBranch,
  IconGitFork,
  IconGitMerge,
  IconPlus,
  IconRefresh,
  IconRobot,
  IconShieldCheck,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentAvatarStack,
  AgentConcentricSpinner,
  AgentMark,
  AgentShimmerText,
  Banner,
  Button,
  Disclosure,
  DropdownPanel,
  EmptyState,
  Form,
  IconButton,
  Menu,
  SearchField,
  Segmented,
  Select,
  Sheet,
  SideRow,
  SplitPane,
  StyleProfileProvider,
  TextArea,
  TextField,
  formatBytes,
  playSurfaceReveal,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  governanceErrorMessage,
  normalizePathKey,
  projectErrorMessage,
  projectNavigation,
  showView,
  useProjectSelection,
  useSessionsHost,
  useViewActive,
  type ActionBoardSnapshot,
  type DerivedWorktreeSeat,
  type GateTier,
  type GitState,
  type GovernanceProgressEvent,
  type MeshSnapshot,
  type PlaybookEntry,
  type ProjectCollaborationState,
  type ProjectGovernanceState,
  type ProjectOverview,
  type ProjectTab,
  type ReviewProfile,
  type ReviewSession,
  type StorageScanResult,
  type StyleProfile,
} from "@ui/data";
import { useGithub } from "@ui/data/github-host";
import { OverviewTab } from "./overview-tab";
import { GitTab, type GitSubView } from "./git-tab";
import { GithubTab } from "./github-tab";
import { summarizeGovernanceState, type GovernanceTone } from "./governance-copy";
import { GovernanceTab } from "./governance-tab";
import { SessionsBudgetTab } from "./sessions-budget-tab";
import { StorageTab } from "./storage-tab";
import { AgentBoard } from "./agent-board";
import { McpConnectSheet } from "./mcp-connect-sheet";
import { PlaybookLibrarySheet } from "./playbook-library-sheet";
import { ReviewDrawer } from "./review-drawer";
import { UnconnectedAgentPrompt } from "./agent-review-section";
import { copyPlainText } from "./governance-panels";
import { TimelineSheet, type TimelineSheetTarget } from "./timeline-sheet";
import {
  aggregateWorktreeConflicts,
  buildGitConflictsHandoff,
  buildGitWorkingChangesHandoff,
  buildGovernanceContractBriefHandoff,
  buildGovernanceRunHandoff,
  buildGovernanceToolGapHandoff,
  buildGovernanceViolationHandoff,
  buildProjectSnapshotHandoff,
  buildScopeOverlapHandoff,
  sanitizePromptText,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffSheet, closeAgentHandoff, copyAgentHandoffPack, openAgentHandoff } from "./agent-handoff-ui";

const LOCAL_BRANCH_INITIAL_LIMIT = 20;
const OVERVIEW_CACHE_TTL_MS = 15_000;
const GIT_CACHE_TTL_MS = 10_000;
const PROJECT_CACHE_MAX = 3;

const MemoOverviewTab = memo(OverviewTab);
const MemoGitTab = memo(GitTab);
const MemoGithubTab = memo(GithubTab);
const MemoGovernanceTab = memo(GovernanceTab);
const MemoSessionsBudgetTab = memo(SessionsBudgetTab);
const MemoStorageTab = memo(StorageTab);
const MemoAgentBoard = memo(AgentBoard);

// Freeze hidden kept-alive tab subtrees so switching tabs never reconciles hidden tabs or their inline callbacks.
const FrozenTabPane = memo(
  function FrozenTabPane({ children }: { active: boolean; children: ReactNode }) {
    return <>{children}</>;
  },
  (prev, next) => !prev.active && !next.active,
);

const moduleProjectCache = new Map<string, { overview: ProjectOverview | null; git: GitState | null; overviewAt: number; gitAt: number }>();
const moduleStorageCache = new Map<string, StorageScanResult>();
const moduleGovernanceCache = new Map<string, ProjectGovernanceState>();
const moduleCollabCache = new Map<string, ProjectCollaborationState>();

// Release cached Git graphs, governance logs, and storage trees whenever the shell trims memory.
if (typeof window !== "undefined") {
  window.addEventListener("helm-trim-caches", () => {
    moduleProjectCache.clear();
    moduleStorageCache.clear();
    moduleGovernanceCache.clear();
    moduleCollabCache.clear();
  });
}

function setBoundedMap<V>(map: Map<string, V>, key: string, value: V, max = PROJECT_CACHE_MAX) {
  map.delete(key);
  map.set(key, value);
  while (map.size > max) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
}

function touchProjectCache(
  id: string,
  entry: { overview: ProjectOverview | null; git: GitState | null; overviewAt: number; gitAt: number },
) {
  moduleProjectCache.delete(id);
  moduleProjectCache.set(id, entry);
  while (moduleProjectCache.size > PROJECT_CACHE_MAX) {
    const oldest = moduleProjectCache.keys().next().value;
    if (oldest === undefined) break;
    moduleProjectCache.delete(oldest);
  }
}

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

// Persist lightweight workspace selection & filter state across view eviction.
let savedProjectsUi: {
  viewMode: "workbench" | "board";
  boardScopeProjectId: string | null;
  boardQuery: string;
  projectQuery: string;
  railQuery: string;
  showAllLocalBranches: boolean;
  gitSubView: GitSubView;
  worktreeId: string | null;
  branchFilter: string | null;
  gitQuery: string;
  storageScope: "project" | "all";
} = {
  viewMode: "workbench",
  boardScopeProjectId: null,
  boardQuery: "",
  projectQuery: "",
  railQuery: "",
  showAllLocalBranches: false,
  gitSubView: "graph",
  worktreeId: null,
  branchFilter: null,
  gitQuery: "",
  storageScope: "project",
};

export function ProjectsPage() {
  const active = useViewActive("projects");
  const bridge = getProjectBridge();
  const sel = useProjectSelection();
  const { state: ghAccount } = useGithub();
  const sessionsHost = useSessionsHost(active);
  const allSessions = (sessionsHost.get().all ?? sessionsHost.get().list)?.sessions ?? [];

  const [viewMode, setViewMode] = useState<"workbench" | "board">(() => {
    if (typeof window !== "undefined" && window.__helmPendingOpenBoard) {
      window.__helmPendingOpenBoard = false;
      return "board";
    }
    return savedProjectsUi.viewMode;
  });
  const [openCompareSeq, setOpenCompareSeq] = useState(0);
  const workbenchRef = useRef<HTMLDivElement>(null);
  const prevProjectsPaneRef = useRef<{ mode: "workbench" | "board"; tab: string }>({ mode: viewMode, tab: sel.tab });
  useLayoutEffect(() => {
    const prev = prevProjectsPaneRef.current;
    if (prev.mode === viewMode && prev.tab === sel.tab) return;
    const modeChanged = prev.mode !== viewMode;
    prevProjectsPaneRef.current = { mode: viewMode, tab: sel.tab };
    if (!active || !workbenchRef.current) return;
    const selector = modeChanged
      ? (viewMode === "board" ? "[data-board-stage]" : "[data-workbench-stage]")
      : `[data-project-tab-pane="${CSS.escape(sel.tab)}"]`;
    playSurfaceReveal(workbenchRef.current.querySelector<HTMLElement>(selector), "pane");
  }, [active, viewMode, sel.tab]);
  const [visitedTabs, setVisitedTabs] = useState<Partial<Record<typeof sel.tab, boolean>>>(() => ({ [sel.tab]: true }));
  if (viewMode === "workbench" && !visitedTabs[sel.tab]) {
    setVisitedTabs(prev => (prev[sel.tab] ? prev : { ...prev, [sel.tab]: true }));
  }
  const [visitedBoard, setVisitedBoard] = useState(() => viewMode === "board");
  if (viewMode === "board" && !visitedBoard) {
    setVisitedBoard(true);
  }

  const initialProjectId = sel.projects.find(p => p.id === sel.selectedId)?.id ?? sel.projects[0]?.id ?? null;
  const initialCachedProject = initialProjectId ? moduleProjectCache.get(initialProjectId) : undefined;

  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [boardScopeProjectId, setBoardScopeProjectId] = useState<string | null>(() => savedProjectsUi.boardScopeProjectId);
  const [boardQuery, setBoardQuery] = useState(() => savedProjectsUi.boardQuery);
  const [boardSnapshot, setBoardSnapshot] = useState<ActionBoardSnapshot | null>(null);
  const [boardLoading, setBoardLoading] = useState(false);
  const [meshSnapshot, setMeshSnapshot] = useState<MeshSnapshot | null>(null);
  const [meshLoading, setMeshLoading] = useState(false);
  const [connectOpen, setConnectOpen] = useState(false);
  const [libraryState, setLibraryState] = useState<{ open: boolean; tab: "playbooks" | "visual" | "style" }>({ open: false, tab: "playbooks" });
  const [selectedReviewId, setSelectedReviewId] = useState<string | null>(null);
  const [unconnectedPrompt, setUnconnectedPrompt] = useState<{ title: string; manualCopy: () => Promise<void> } | null>(null);
  const lastMeshRevisionRef = useRef<string | null>(null);
  const [collaboration, setCollaboration] = useState<ProjectCollaborationState | null>(() => (initialProjectId ? moduleCollabCache.get(initialProjectId) ?? null : null));
  const [timelineTarget, setTimelineTarget] = useState<TimelineSheetTarget | null>(null);
  const [projectQuery, setProjectQuery] = useState(() => savedProjectsUi.projectQuery);
  const [railQuery, setRailQuery] = useState(() => savedProjectsUi.railQuery);
  const [showAllLocalBranches, setShowAllLocalBranches] = useState(() => savedProjectsUi.showAllLocalBranches);
  const switcherRef = useRef<HTMLDivElement>(null);

  const [overview, setOverview] = useState<ProjectOverview | null>(() => initialCachedProject?.overview ?? null);
  const [overviewLoading, setOverviewLoading] = useState(false);
  const [overviewError, setOverviewError] = useState("");

  const [git, setGit] = useState<GitState | null>(() => initialCachedProject?.git ?? null);
  const [gitLoading, setGitLoading] = useState(false);
  const [gitError, setGitError] = useState("");
  const [gitSubView, setGitSubView] = useState<GitSubView>(() => savedProjectsUi.gitSubView);
  const [worktreeId, setWorktreeId] = useState<string | null>(() => savedProjectsUi.worktreeId);
  const [branchFilter, setBranchFilter] = useState<string | null>(() => savedProjectsUi.branchFilter);
  const [gitQuery, setGitQuery] = useState(() => savedProjectsUi.gitQuery);
  const [fetching, setFetching] = useState(false);

  const [createWtOpen, setCreateWtOpen] = useState(false);
  const [newBranch, setNewBranch] = useState("");
  const [newBaseBranch, setNewBaseBranch] = useState("");
  const [newDirSuffix, setNewDirSuffix] = useState("");
  const [newTaskTitle, setNewTaskTitle] = useState("");
  const [newAllowedPaths, setNewAllowedPaths] = useState("");
  const [newForbiddenPaths, setNewForbiddenPaths] = useState("");
  const [creatingWt, setCreatingWt] = useState(false);
  const collabSeqRef = useRef(0);
  const boardSeqRef = useRef(0);
  const meshSeqRef = useRef(0);

  const [storageScope, setStorageScope] = useState<"project" | "all">(() => savedProjectsUi.storageScope);
  useEffect(() => {
    savedProjectsUi = {
      viewMode,
      boardScopeProjectId,
      boardQuery,
      projectQuery,
      railQuery,
      showAllLocalBranches,
      gitSubView,
      worktreeId,
      branchFilter,
      gitQuery,
      storageScope,
    };
  }, [viewMode, boardScopeProjectId, boardQuery, projectQuery, railQuery, showAllLocalBranches, gitSubView, worktreeId, branchFilter, gitQuery, storageScope]);
  const [storageFocusWorktreeId, setStorageFocusWorktreeId] = useState<string | null>(null);
  const [storageResult, setStorageResult] = useState<StorageScanResult | null>(() => (initialProjectId ? moduleStorageCache.get(initialProjectId) ?? null : null));
  const [storageLoading, setStorageLoading] = useState(false);
  const [storageError, setStorageError] = useState("");
  const [governance, setGovernance] = useState<ProjectGovernanceState | null>(() => (initialProjectId ? moduleGovernanceCache.get(initialProjectId) ?? null : null));
  const [governanceLoading, setGovernanceLoading] = useState(false);
  const [governanceRunning, setGovernanceRunning] = useState(false);
  const [governanceProgress, setGovernanceProgress] = useState<GovernanceProgressEvent[]>([]);
  const [governanceError, setGovernanceError] = useState<string | null>(null);
  const [focusDocSignal, setFocusDocSignal] = useState<{ projectId: string; path: string; seq: number } | null>(null);
  const govSeqRef = useRef(0);
  const govRunSeqRef = useRef(0);
  const govRunScopeRef = useRef<{ projectId: string; worktreeId: string | null } | null>(null);
  const governanceRef = useRef<ProjectGovernanceState | null>(null);
  governanceRef.current = governance;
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
  const projectCacheRef = useRef(moduleProjectCache);
  const storageCacheRef = useRef(moduleStorageCache);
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
    try {
      const ovReply = await bridge.overview(projectId, force ? { force: true } : undefined);
      if (overviewSeqRef.current !== reqSeq || prevProjectIdRef.current !== projectId) return;
      setOverviewLoading(false);
      if (ovReply.ok) {
        setOverview(ovReply.overview);
        const prev = projectCacheRef.current.get(projectId);
        touchProjectCache(projectId, {
          overview: ovReply.overview,
          git: prev?.git ?? null,
          overviewAt: Date.now(),
          gitAt: prev?.gitAt ?? 0,
        });
      } else {
        setOverviewError(projectErrorMessage(ovReply.error));
      }
    } catch (err) {
      if (overviewSeqRef.current !== reqSeq || prevProjectIdRef.current !== projectId) return;
      setOverviewLoading(false);
      setOverviewError(projectErrorMessage(err instanceof Error ? err.message : null));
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
    try {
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
        touchProjectCache(projectId, {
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
    } catch (err) {
      if (gitSeqRef.current !== reqSeq || prevProjectIdRef.current !== projectId) return;
      setGitLoading(false);
      setGitError(projectErrorMessage(err instanceof Error ? err.message : null));
    }
  }, [bridge]);

  const selectedProjectId = selectedProject?.id ?? null;

  const loadCollaboration = useCallback(async (projectId: string) => {
    if (!bridge?.collaborationState) {
      setCollaboration(null);
      return;
    }
    const seq = ++collabSeqRef.current;
    try {
      const reply = await bridge.collaborationState(projectId);
      if (collabSeqRef.current !== seq || prevProjectIdRef.current !== projectId) return;
      if (reply.ok) {
        setBoundedMap(moduleCollabCache, projectId, reply);
        setCollaboration(reply);
      }
    } catch {
      // keep previous collaboration snapshot if transient error occurs
    }
  }, [bridge]);

  const handleGithubCollaborationSync = useCallback(() => {
    if (selectedProjectId) void loadCollaboration(selectedProjectId);
  }, [selectedProjectId, loadCollaboration]);

  const loadBoard = useCallback(async (scopeId: string | null) => {
    if (!bridge?.boardSnapshot) {
      setBoardSnapshot(null);
      return;
    }
    const seq = ++boardSeqRef.current;
    setBoardLoading(true);
    try {
      const reply = await bridge.boardSnapshot(scopeId);
      if (boardSeqRef.current !== seq) return;
      setBoardLoading(false);
      if (reply.ok) setBoardSnapshot(reply);
    } catch {
      if (boardSeqRef.current === seq) setBoardLoading(false);
    }
  }, [bridge]);

  const loadMesh = useCallback(async (scopeId: string | null, focusId?: string | null) => {
    if (!bridge?.meshSnapshot) {
      setMeshSnapshot(null);
      return;
    }
    const seq = ++meshSeqRef.current;
    setMeshLoading(true);
    try {
      const resolvedFocusId = focusId !== undefined ? focusId : (scopeId ?? selectedProjectId);
      const reply = await bridge.meshSnapshot(scopeId, resolvedFocusId);
      if (meshSeqRef.current !== seq) return;
      setMeshLoading(false);
      if (reply.ok) {
        setMeshSnapshot(reply);
        if (reply.revision) lastMeshRevisionRef.current = reply.revision;
      }
    } catch {
      if (meshSeqRef.current === seq) setMeshLoading(false);
    }
  }, [bridge, selectedProjectId]);

  useEffect(() => {
    const onOpenBoard = () => {
      if (typeof window !== "undefined") window.__helmPendingOpenBoard = false;
      setSwitcherOpen(false);
      setViewMode("board");
    };
    window.addEventListener("projects-open-board", onOpenBoard);
    if (typeof window !== "undefined" && window.__helmPendingOpenBoard) {
      window.__helmPendingOpenBoard = false;
      setViewMode("board");
    }
    return () => window.removeEventListener("projects-open-board", onOpenBoard);
  }, []);

  // Load mesh snapshot whenever viewing Board, Code Checks, or Storage so Agent reviews,
  // orphan caches, custom surfaces, and style profiles stay synchronized everywhere.
  const meshSurfaceActive =
    active && (viewMode === "board" || sel.tab === "governance" || sel.tab === "storage");

  useEffect(() => {
    if (!meshSurfaceActive) return;
    const scopeId = viewMode === "board" ? boardScopeProjectId : null;
    const focusId = viewMode === "board" ? boardScopeProjectId : selectedProjectId;
    void loadMesh(scopeId, focusId);
    if (viewMode === "board") {
      void loadBoard(boardScopeProjectId);
    }
  }, [meshSurfaceActive, viewMode, boardScopeProjectId, selectedProjectId, loadBoard, loadMesh]);

  // Strict foreground-focused revision check so external MCP writes appear automatically
  // within seconds while holding zero timers whenever blurred, hidden, or inactive.
  useEffect(() => {
    if (!meshSurfaceActive || !bridge?.meshRevision) return;
    let disposed = false;
    let inFlight = false;
    let timer: ReturnType<typeof setInterval> | null = null;
    const stopTimer = () => {
      if (timer) {
        clearInterval(timer);
        timer = null;
      }
    };
    const check = async () => {
      if (disposed || inFlight || document.visibilityState !== "visible" || !document.hasFocus()) return;
      inFlight = true;
      try {
        const res = await bridge.meshRevision?.();
        if (disposed || !res || !res.ok) return;
        if (lastMeshRevisionRef.current === null || res.revision !== lastMeshRevisionRef.current) {
          lastMeshRevisionRef.current = res.revision;
          const scopeId = viewMode === "board" ? boardScopeProjectId : null;
          const focusId = viewMode === "board" ? boardScopeProjectId : selectedProjectId;
          void loadMesh(scopeId, focusId);
          if (viewMode === "board") void loadBoard(boardScopeProjectId);
          window.dispatchEvent(new CustomEvent("helm-mesh-changed", { detail: { origin: "projects-poll" } }));
        }
      } catch {
        /* Ignore transient IPC errors during focus transitions. */
      } finally {
        inFlight = false;
      }
    };
    const startTimer = () => {
      if (disposed || timer || document.visibilityState !== "visible" || !document.hasFocus()) return;
      timer = setInterval(() => void check(), 4000);
    };
    const onFocusOrVisible = () => {
      if (document.visibilityState !== "visible" || !document.hasFocus()) {
        stopTimer();
        return;
      }
      // Run lightweight revision stamp check on refocus instead of unconditional full reloads.
      void check();
      startTimer();
    };
    const onBlur = () => stopTimer();
    const onMeshChanged = (event: Event) => {
      const detail = (event as CustomEvent<{ origin?: string }>).detail;
      if (detail?.origin === "projects-poll" || detail?.origin === "projects-refresh") return;
      const scopeId = viewMode === "board" ? boardScopeProjectId : null;
      const focusId = viewMode === "board" ? boardScopeProjectId : selectedProjectId;
      void loadMesh(scopeId, focusId);
      if (viewMode === "board") void loadBoard(boardScopeProjectId);
    };
    startTimer();
    window.addEventListener("focus", onFocusOrVisible);
    window.addEventListener("blur", onBlur);
    window.addEventListener("helm-mesh-changed", onMeshChanged);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    return () => {
      disposed = true;
      stopTimer();
      window.removeEventListener("focus", onFocusOrVisible);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("helm-mesh-changed", onMeshChanged);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [meshSurfaceActive, bridge, viewMode, boardScopeProjectId, selectedProjectId, loadMesh, loadBoard]);

  useEffect(() => {
    if (!active || !selectedProjectId) return;
    void loadCollaboration(selectedProjectId);
  }, [active, selectedProjectId, loadCollaboration]);

  const applyGovernanceState = useCallback((next: ProjectGovernanceState) => {
    if (next.projectId !== prevProjectIdRef.current) return;
    if (activeWorktreeIdRef.current && next.worktreeId !== activeWorktreeIdRef.current) return;
    setGovernanceError(null);
    setBoundedMap(moduleGovernanceCache, next.projectId, next);
    setGovernance(next);
    setGovernanceRunning(next.running);
    void loadCollaboration(next.projectId);
  }, [loadCollaboration]);

  const loadGovernance = useCallback(async (
    projectId: string,
    wtId?: string | null,
    opts?: { forceSpinner?: boolean },
  ) => {
    if (!bridge?.governanceState) {
      setGovernance(null);
      setGovernanceRunning(false);
      setGovernanceError(null);
      return;
    }
    const reqSeq = ++govSeqRef.current;
    const expectedWt = wtId ?? null;
    const hasWarmState = Boolean(
      governanceRef.current &&
      governanceRef.current.projectId === projectId &&
      governanceRef.current.worktreeId === expectedWt,
    );
    if (opts?.forceSpinner || !hasWarmState) setGovernanceLoading(true);
    setGovernanceError(null);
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
        setGovernanceError(null);
        setBoundedMap(moduleGovernanceCache, projectId, reply.state);
        setGovernance(reply.state);
        setGovernanceRunning(reply.state.running);
      } else {
        const msg = governanceErrorMessage(reply.error);
        setGovernanceError(msg);
        if (governanceRef.current) {
          toast.show(msg, { tone: "warn" });
        }
      }
    } catch (err) {
      if (
        govSeqRef.current === reqSeq &&
        prevProjectIdRef.current === projectId &&
        activeWorktreeIdRef.current === expectedWt
      ) {
        setGovernanceLoading(false);
        const msg = governanceErrorMessage(err instanceof Error ? err.message : null);
        setGovernanceError(msg);
        if (governanceRef.current) {
          toast.show(msg, { tone: "warn" });
        }
      }
    }
  }, [bridge]);

  const handleRunGovernance = useCallback(async (tier: GateTier) => {
    if (!bridge?.governanceRun || !selectedProjectId) return;
    const targetProjectId = selectedProjectId;
    const targetWtId = activeWorktreeIdRef.current;
    const runSeq = ++govRunSeqRef.current;
    govRunScopeRef.current = { projectId: targetProjectId, worktreeId: targetWtId };
    setGovernanceProgress([]);
    setGovernanceRunning(true);
    try {
      const reply = await bridge.governanceRun(targetProjectId, { worktreeId: targetWtId, tier });
      const stillCurrent =
        govRunSeqRef.current === runSeq &&
        prevProjectIdRef.current === targetProjectId &&
        activeWorktreeIdRef.current === targetWtId;
      if (!stillCurrent) return;
      govRunScopeRef.current = null;
      setGovernanceRunning(false);
      setGovernanceProgress([]);
      if (!reply.ok) {
        if (reply.error !== "GOVERNANCE_CANCELED") {
          toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        }
        void loadGovernance(targetProjectId, targetWtId);
        return;
      }
      setGovernance(reply.state);
      void loadCollaboration(targetProjectId);
      const nextSummary = summarizeGovernanceState(reply.state, false);
      toast.show(nextSummary.headline, {
        tone: reply.run.overallStatus === "fail" || reply.run.overallStatus === "blocked" ? "warn" : undefined,
      });
    } catch (err) {
      if (
        govRunSeqRef.current === runSeq &&
        prevProjectIdRef.current === targetProjectId &&
        activeWorktreeIdRef.current === targetWtId
      ) {
        govRunScopeRef.current = null;
        setGovernanceRunning(false);
        setGovernanceProgress([]);
        toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
      }
    }
  }, [bridge, selectedProjectId, loadGovernance, loadCollaboration]);

  const handleCancelGovernance = useCallback(async () => {
    if (!bridge?.governanceCancel || !selectedProjectId) return;
    govRunSeqRef.current += 1;
    govRunScopeRef.current = null;
    setGovernanceRunning(false);
    setGovernanceProgress([]);
    await bridge.governanceCancel(selectedProjectId, activeWorktreeIdRef.current);
  }, [bridge, selectedProjectId]);

  // Stream live per-check progress & guaranteed done notification from Rust governance_host.
  useEffect(() => {
    if (!bridge) return;
    const stopProgress = bridge.onGovernanceProgress?.(ev => {
      const curProject = prevProjectIdRef.current;
      const curWt = activeWorktreeIdRef.current;
      if (!curProject || ev.projectId !== curProject) return;
      if (curWt && ev.worktreeId && ev.worktreeId !== curWt) return;
      setGovernanceRunning(true);
      setGovernanceProgress(prev => (ev.phase === "prepare" ? [ev] : [...prev.slice(-63), ev]));
    });
    const stopDone = bridge.onGovernanceDone?.(ev => {
      const curProject = prevProjectIdRef.current;
      const curWt = activeWorktreeIdRef.current;
      if (!curProject || ev.projectId !== curProject) return;
      if (curWt && ev.worktreeId && ev.worktreeId !== curWt) return;
      govRunScopeRef.current = null;
      setGovernanceRunning(false);
      setGovernanceProgress([]);
      void loadGovernance(curProject, curWt);
      void loadCollaboration(curProject);
    });
    return () => {
      stopProgress?.();
      stopDone?.();
    };
  }, [bridge, loadGovernance, loadCollaboration]);

  // Safety self-healing poll: if a run finished while the view was evicted or missed an event, recover cleanly.
  useEffect(() => {
    if (!active || !governanceRunning || !selectedProjectId || !bridge?.governanceState) return;
    const pid = selectedProjectId;
    const timer = window.setInterval(() => {
      const wt = activeWorktreeIdRef.current;
      void bridge.governanceState!(pid, wt).then(reply => {
        if (!reply.ok) return;
        if (prevProjectIdRef.current !== pid || activeWorktreeIdRef.current !== wt) return;
        if (!reply.state.running) {
          govRunScopeRef.current = null;
          setGovernanceRunning(false);
          setGovernanceProgress([]);
          setBoundedMap(moduleGovernanceCache, pid, reply.state);
          setGovernance(reply.state);
        }
      }).catch(() => {});
    }, 3500);
    return () => window.clearInterval(timer);
  }, [active, governanceRunning, selectedProjectId, bridge]);

  useEffect(() => {
    if (!active || !selectedProjectId) return;
    const onRefreshRequest = () => {
      void loadOverviewOnly(selectedProjectId, true);
      void loadGitOnly(selectedProjectId, undefined, true);
      void loadGovernance(selectedProjectId, activeWorktreeIdRef.current);
      void loadCollaboration(selectedProjectId);
      if (viewMode === "board") {
        void loadBoard(boardScopeProjectId);
        void loadMesh(boardScopeProjectId, boardScopeProjectId);
      }
    };
    window.addEventListener("projects-refresh-request", onRefreshRequest);
    return () => window.removeEventListener("projects-refresh-request", onRefreshRequest);
  }, [active, selectedProjectId, loadOverviewOnly, loadGitOnly, loadGovernance, loadCollaboration, loadBoard, loadMesh, viewMode, boardScopeProjectId]);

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
      setFocusDocSignal(null);
      setGovernanceError(null);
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
          touchProjectCache(selectedProjectId, {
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
      }).catch(err => {
        if (loadSeqRef.current !== reqSeq) return;
        setOverviewLoading(false);
        setOverviewError(projectErrorMessage(err instanceof Error ? err.message : null));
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
            touchProjectCache(selectedProjectId, {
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
      }).catch(err => {
        if (loadSeqRef.current !== reqSeq) return;
        setGitLoading(false);
        setGitError(projectErrorMessage(err instanceof Error ? err.message : null));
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

  const hasGit = Boolean(git);
  useEffect(() => {
    if (!active || !selectedProjectId) return;
    // Wait for initial gitState on git projects so loadGovernance runs once with the resolved activeWorktreeId.
    if (selectedProject?.isGit && !hasGit && gitLoading) return;
    const inFlightSameScope = Boolean(
      govRunScopeRef.current &&
      govRunScopeRef.current.projectId === selectedProjectId &&
      govRunScopeRef.current.worktreeId === activeWorktreeId,
    );
    const sameScope = inFlightSameScope || Boolean(
      governanceRef.current &&
      governanceRef.current.projectId === selectedProjectId &&
      governanceRef.current.worktreeId === activeWorktreeId,
    );
    if (!sameScope) {
      govRunSeqRef.current += 1;
      govRunScopeRef.current = null;
      setGovernanceRunning(false);
      setGovernanceProgress([]);
    }
    setGovernance(prev => (prev && prev.projectId === selectedProjectId ? prev : null));
    void loadGovernance(selectedProjectId, activeWorktreeId);
  }, [active, selectedProjectId, selectedProject?.isGit, hasGit, gitLoading, activeWorktreeId, loadGovernance]);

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
    const parseLines = (raw: string) =>
      raw
        .split(/[\n,]+/)
        .map(s => s.trim())
        .filter(Boolean);
    const title = newTaskTitle.trim();
    const allowed = parseLines(newAllowedPaths);
    const forbidden = parseLines(newForbiddenPaths);
    const contractInput = title
      ? {
          title,
          goal: title,
          stage: "implement" as const,
          allowedPaths: allowed,
          forbiddenPaths: forbidden,
          acceptance: [],
        }
      : null;

    let worktreePath = "";
    let createdWtId: string | null = null;
    let createdBranch = newBranch.trim();
    let createdContract: ProjectGovernanceState["contract"] = null;
    let overlapCount = 0;
    if (bridge.worktreeCreateWithTask) {
      const reply = await bridge.worktreeCreateWithTask(
        selectedProject.id,
        {
          branch: newBranch.trim(),
          baseBranch: newBaseBranch || git?.baseBranch || null,
          dirName: newDirSuffix.trim() || null,
        },
        contractInput,
      );
      setCreatingWt(false);
      if (!reply.ok) {
        toast.show(projectErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      worktreePath = reply.worktreePath;
      createdWtId = reply.worktreeId;
      createdBranch = reply.branch || createdBranch;
      createdContract = reply.contract ?? null;
      overlapCount = reply.scopeOverlaps.length;
    } else {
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
      worktreePath = reply.worktreePath;
    }

    toast.show(
      overlapCount > 0
        ? `已创建工作树（注意：检测到 ${overlapCount} 处目录范围重叠预警）`
        : contractInput
          ? `已分配工作树并冻结任务范围：${title}`
          : "已创建工作树：" + worktreePath,
      overlapCount > 0 ? { tone: "warn" } : undefined,
    );
    setCreateWtOpen(false);
    setNewBranch("");
    setNewDirSuffix("");
    setNewTaskTitle("");
    setNewAllowedPaths("");
    setNewForbiddenPaths("");
    invalidateStorageCache(selectedProject.id);
    setStorageResult(null);
    if (createdWtId) {
      activeWorktreeIdRef.current = createdWtId;
      setWorktreeId(createdWtId);
    }
    await loadGitOnly(selectedProject.id, createdWtId ? { wtId: createdWtId } : undefined, true);
    void loadCollaboration(selectedProject.id);
    if (viewMode === "board") {
      void loadBoard(boardScopeProjectId);
      void loadMesh(boardScopeProjectId, boardScopeProjectId);
    }
    void projectNavigation.refreshList();
    if (contractInput) {
      let freshGov: ProjectGovernanceState | null = null;
      if (createdWtId && bridge.governanceState) {
        const reqSeq = ++govSeqRef.current;
        try {
          const govReply = await bridge.governanceState(selectedProject.id, createdWtId);
          if (
            govReply.ok &&
            govSeqRef.current === reqSeq &&
            prevProjectIdRef.current === selectedProject.id &&
            activeWorktreeIdRef.current === createdWtId
          ) {
            freshGov = govReply.state;
            setGovernance(govReply.state);
          }
        } catch {
          // fallback below uses newly created contract
        }
      }
      if (!freshGov && governance && createdContract) {
        freshGov = {
          ...governance,
          worktreeId: createdWtId ?? governance.worktreeId,
          worktreePath: worktreePath || governance.worktreePath,
          branch: createdBranch,
          contract: createdContract,
        };
      }
      const createdWorktree = createdWtId
        ? {
            id: createdWtId,
            path: worktreePath,
            name: worktreePath.split(/[\\/]/).filter(Boolean).pop() || createdBranch,
            branch: createdBranch,
            head: "",
            detached: false,
            isMain: false,
            locked: false,
            prunable: false,
            dirtyFiles: [],
            stagedCount: 0,
            unstagedCount: 0,
            untrackedCount: 0,
            unmergedFiles: [],
            ahead: 0,
            behind: 0,
            baseChangedFiles: [],
          }
        : activeWorktree;
      openAgentHandoff(
        buildGovernanceContractBriefHandoff({
          project: selectedProject,
          git,
          worktree: createdWorktree,
          overview,
          governance: freshGov,
        }),
      );
    }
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
        setBoundedMap(storageCacheRef.current, cacheKey, reply.storage);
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

  const seatByWorktreeId = useMemo(() => {
    const map = new Map<string, DerivedWorktreeSeat>();
    for (const s of collaboration?.seats ?? []) map.set(s.worktreeId, s);
    return map;
  }, [collaboration]);

  const scopeOverlapCount = collaboration?.scopeOverlaps.length ?? 0;
  const totalConflictAlerts = conflictCount + scopeOverlapCount;
  const gitRailTail = git?.isGit
    ? totalConflictAlerts > 0
      ? `${totalConflictAlerts} 冲突`
      : dirtyCount > 0
        ? `${dirtyCount} 改`
        : String(git.worktrees.length)
    : undefined;
  const gitRailTone: GovernanceTone | undefined = totalConflictAlerts > 0 ? "error" : undefined;

  const githubPrAlertCount = useMemo(
    () =>
      (collaboration?.seats ?? []).reduce(
        (sum, s) => sum + (s.ciFailedCount > 0 || s.unresolvedReviewCount > 0 ? 1 : 0),
        0,
      ),
    [collaboration],
  );

  const openGovernanceView = useCallback(() => {
    toast.dismiss();
    projectNavigation.setTab("governance");
  }, []);

  const openGovernanceDoc = useCallback((relPath: string) => {
    if (!selectedProjectId) return;
    void loadOverviewOnly(selectedProjectId, true);
    projectNavigation.setTab("overview");
    setFocusDocSignal(prev => ({ projectId: selectedProjectId, path: relPath, seq: (prev?.seq ?? 0) + 1 }));
  }, [selectedProjectId, loadOverviewOnly]);

  const clearFocusDocSignal = useCallback(() => {
    setFocusDocSignal(null);
  }, []);

  const openGovernanceFile = useCallback(async (appId: string, relPath: string, line?: number | null) => {
    if (!selectedProjectId) return;
    if (!bridge?.openWith) {
      if (appId === "explorer") void bridge?.openFolder(selectedProjectId, activeWorktreeIdRef.current);
      else toast.show("请在桌面端中使用本机编辑器打开方式", { tone: "warn" });
      return;
    }
    const reply = await bridge.openWith(selectedProjectId, appId, {
      relPath,
      worktreeId: activeWorktreeIdRef.current,
      line: line ?? null,
    });
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error, "无法使用该方式打开文件"), { tone: "warn" });
    }
  }, [bridge, selectedProjectId]);

  const openMeshFile = useCallback(async (
    projectId: string,
    wtId: string | null,
    appId: string,
    relPath: string,
    line?: number | null,
  ) => {
    if (!projectId) return;
    if (!bridge?.openWith) {
      if (appId === "explorer") void bridge?.openFolder(projectId, wtId);
      else toast.show("请在桌面端中使用本机编辑器打开方式", { tone: "warn" });
      return;
    }
    const reply = await bridge.openWith(projectId, appId, {
      relPath,
      worktreeId: wtId,
      line: line ?? null,
    });
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error, "无法使用该方式打开文件"), { tone: "warn" });
    }
  }, [bridge]);

  const govSummary = useMemo(
    () => summarizeGovernanceState(governance, governanceRunning),
    [governance, governanceRunning],
  );

  const navItems: {
    key: string;
    label: string;
    selected: boolean;
    icon: typeof IconFileText;
    tail?: string;
    tailTone?: GovernanceTone;
    onClick: () => void;
  }[] = [
    {
      key: "overview",
      label: "概览与文档",
      selected: sel.tab === "overview",
      icon: IconFileText,
      tail: overview ? String(overview.docs.length) : undefined,
      onClick: () => {
        toast.dismiss();
        projectNavigation.setTab("overview");
      },
    },
    {
      key: "git",
      label: "Git 与工作树",
      selected: sel.tab === "git",
      icon: IconGitFork,
      tail: gitRailTail,
      tailTone: gitRailTone,
      onClick: () => {
        toast.dismiss();
        projectNavigation.setTab("git");
      },
    },
    ...(bridge?.governanceState
      ? [
          {
            key: "governance",
            label: "代码检查",
            selected: sel.tab === "governance",
            icon: IconShieldCheck,
            tail: govSummary.railTail || undefined,
            tailTone: govSummary.railTone,
            onClick: openGovernanceView,
          },
        ]
      : []),
    {
      key: "storage",
      label: "空间与产物",
      selected: sel.tab === "storage",
      icon: IconDatabase,
      tail: currentProjectStorageBytes !== null ? formatBytes(currentProjectStorageBytes) : undefined,
      onClick: () => {
        toast.dismiss();
        setStorageFocusWorktreeId(null);
        projectNavigation.setTab("storage");
      },
    },
    {
      key: "github",
      label: "GitHub",
      selected: sel.tab === "github",
      icon: IconGitMerge,
      tail: githubPrAlertCount > 0
        ? `${githubPrAlertCount} 待办`
        : ghAccount.connection.status === "connected" && ghAccount.repoCatalog
          ? String(ghAccount.repoCatalog.length)
          : undefined,
      tailTone: githubPrAlertCount > 0 ? "error" : undefined,
      onClick: () => {
        toast.dismiss();
        projectNavigation.setTab("github");
      },
    },
    {
      key: "sessions",
      label: "会话与预算",
      selected: sel.tab === "sessions",
      icon: IconChartBar,
      onClick: () => {
        toast.dismiss();
        projectNavigation.setTab("sessions");
      },
    },
  ];

  const reloadSelectedGit = async (opts?: { wtId?: string | null; br?: string | null; q?: string }) => {
    if (!selectedProject) return;
    await loadGitOnly(selectedProject.id, opts, !opts);
  };

  useEffect(() => {
    if (!active) {
      closeAgentHandoff();
      setTimelineTarget(null);
    }
  }, [active]);

  useEffect(() => {
    closeAgentHandoff();
    setTimelineTarget(null);
  }, [selectedProjectId, activeWorktreeId, viewMode]);

  useEffect(() => () => closeAgentHandoff(), []);

  const topbarHandoffCtx: ProjectHandoffContext | null = useMemo(
    () =>
      selectedProject
        ? {
            project: selectedProject,
            git,
            worktree: activeWorktree,
            overview,
            governance,
          }
        : null,
    [selectedProject, git, activeWorktree, overview, governance],
  );

  const topbarHandoffItems = useMemo(() => {
    if (!topbarHandoffCtx) return [];
    const items: { label: string; onSelect: () => void }[] = [
      {
        label: "复制项目全貌快照（精简）",
        onSelect: () => {
          void copyAgentHandoffPack(buildProjectSnapshotHandoff(topbarHandoffCtx), { detail: "compact" });
        },
      },
      {
        label: "预览项目快照（精简 / 完整）",
        onSelect: () => {
          openAgentHandoff(buildProjectSnapshotHandoff(topbarHandoffCtx));
        },
      },
    ];
    if (governance) {
      items.push({
        label: "预览代码检查报告",
        onSelect: () => {
          openAgentHandoff(buildGovernanceRunHandoff(topbarHandoffCtx));
        },
      });
      if (governance.liveViolations.length > 0) {
        items.push({
          label: `复制实时越界报告（${governance.liveViolations.length} 处）`,
          onSelect: () => {
            void copyAgentHandoffPack(buildGovernanceViolationHandoff(topbarHandoffCtx));
          },
        });
      }
      const ignoredSet = new Set(governance.ignoredTools ?? []);
      const missingTools = governance.doctor.tools.filter(
        t => t.applicable && t.id !== "lefthook" && !t.installed && !ignoredSet.has(t.id),
      );
      if (missingTools.length > 0) {
        items.push({
          label: `复制缺失工具报告（${missingTools.length} 项）`,
          onSelect: () => {
            void copyAgentHandoffPack(buildGovernanceToolGapHandoff(topbarHandoffCtx, missingTools));
          },
        });
      }
    }
    if (git?.conflicts.length) {
      items.push({
        label: `复制工作树冲突报告（${git.conflicts.length} 项）`,
        onSelect: () => {
          const aggregated = aggregateWorktreeConflicts(git);
          void copyAgentHandoffPack(
            buildGitConflictsHandoff(topbarHandoffCtx, {
              rows: aggregated.rows,
              anomalies: aggregated.anomalies,
            }),
          );
        },
      });
    }
    if (collaboration?.scopeOverlaps.length) {
      items.push({
        label: `复制目录重叠预警（${collaboration.scopeOverlaps.length} 组）`,
        onSelect: () => {
          void copyAgentHandoffPack(
            buildScopeOverlapHandoff(topbarHandoffCtx, collaboration.scopeOverlaps),
          );
        },
      });
    }
    if (git?.changes.length) {
      items.push({
        label: `复制工作区改动核查单（${git.changes.length} 文件）`,
        onSelect: () => {
          void copyAgentHandoffPack(buildGitWorkingChangesHandoff(topbarHandoffCtx, git.changes));
        },
      });
    }
    return items;
  }, [topbarHandoffCtx, governance, git, collaboration?.scopeOverlaps]);

  const handleOpenBoardSeat = useCallback((seat: DerivedWorktreeSeat) => {
    setTimelineTarget(null);
    setViewMode("workbench");
    if (seat.targetTab === "git") setGitSubView("worktrees");
    projectNavigation.focusProject({
      projectId: seat.projectId,
      tab: seat.targetTab,
      worktreeId: seat.worktreeId,
    });
  }, []);

  const handleOpenBoardSeatTab = useCallback(
    (seat: DerivedWorktreeSeat, tab: ProjectTab, subView?: GitSubView) => {
      setTimelineTarget(null);
      setViewMode("workbench");
      if (tab === "git") setGitSubView(subView ?? "changes");
      projectNavigation.focusProject({
        projectId: seat.projectId,
        tab,
        worktreeId: seat.worktreeId,
      });
    },
    [],
  );

  const handleCopySeatHandoff = useCallback(async (seat: DerivedWorktreeSeat) => {
    const summaryLines = sanitizePromptText([
      `[Helm 工作树状态交接 | ${seat.projectName}]`,
      `工作树与分支：${seat.worktreeName} · \`${seat.branch ?? "detached"}\` (\`${seat.worktreePath}\`)`,
      `当前状态：${seat.statusLabel} — ${seat.statusDetail}`,
      ...(seat.taskTitle ? [`任务范围：${seat.taskTitle}`] : []),
      ...(seat.allowedPaths.length ? [`允许路径：${seat.allowedPaths.join(", ")}`] : []),
      ...(seat.prNumber ? [`关联 PR：#${seat.prNumber}${seat.prUrl ? ` (${seat.prUrl})` : ""}`] : []),
      "说明：以下内容由 Helm 本地状态观测生成，仅陈述观测到的事实与边界，不包含预设解决方案。",
    ].join("\n")).text;
    try {
      if (window.usageBridge?.copyText) {
        await window.usageBridge.copyText(summaryLines);
      } else if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(summaryLines);
      } else {
        toast.show("当前环境不支持剪贴板写入", { tone: "warn" });
        return;
      }
      toast.show(`已复制「${seat.branch || seat.worktreeName}」事实交接单`);
    } catch {
      toast.show("复制到剪贴板失败，请重试", { tone: "warn" });
    }
  }, []);

  const moreMenuItems = useMemo(() => {
    const items: { label: string; onSelect: () => void }[] = [];
    if (selectedProject?.isGit) {
      items.push({
        label: fetching ? "正在拉取远端…" : "拉取远端分支与状态",
        onSelect: () => void handleFetch(),
      });
    }
    if (selectedProject && bridge?.openWith) {
      items.push({
        label: "在 VS Code 中打开",
        onSelect: () => {
          void bridge.openWith!(selectedProject.id, "vscode", { worktreeId: activeWorktree?.id ?? null }).then(reply => {
            if (!reply.ok) toast.show(projectErrorMessage(reply.error, "未能打开 VS Code"), { tone: "warn" });
          });
        },
      });
    }
    if (selectedProject) {
      items.push({
        label: "打开本地目录",
        onSelect: () => {
          void bridge?.openFolder(selectedProject.id, activeWorktree?.id).then(reply => {
            if (reply && !reply.ok) toast.show(projectErrorMessage((reply as { error?: string }).error, "未能打开本地目录"), { tone: "warn" });
          }).catch(() => {
            toast.show("未能打开本地目录，请检查目录是否存在", { tone: "warn" });
          });
        },
      });
      items.push({
        label: "查看动态与费用",
        onSelect: () =>
          setTimelineTarget({
            projectId: selectedProject.id,
            projectName: selectedProject.name,
            title: activeWorktree?.branch || selectedProject.name,
            worktreeId: activeWorktree?.id ?? null,
            branch: activeWorktree?.branch ?? null,
          }),
      });
    }
    if (bridge) {
      items.push({
        label: "添加本地项目…",
        onSelect: () => void projectNavigation.addProject(),
      });
    }
    return items;
  }, [selectedProject, activeWorktree, fetching, bridge]);

  const hasPagePrimary = viewMode === "workbench" && (sel.tab === "governance" || sel.tab === "storage");
  const boardScopeLabel = boardScopeProjectId
    ? (sel.projects.find(p => p.id === boardScopeProjectId)?.name ?? "当前项目")
    : `全部项目 (${sel.projects.length})`;

  const hasActiveConnectProject = Boolean(
    viewMode === "board" ? boardScopeProjectId : selectedProject?.id,
  );
  const connectedAgentCount = (meshSnapshot?.agents ?? []).filter(
    a =>
      !(a.scope === "project" && !hasActiveConnectProject) &&
      a.mcpConnected &&
      a.health !== "stale_path" &&
      a.health !== "shadow_config",
  ).length;
  const effectiveStyleProfile: StyleProfile | null = useMemo(() => {
    const cfg = meshSnapshot?.styleConfig;
    if (!cfg) return null;
    const scopePid = viewMode === "board" ? boardScopeProjectId : selectedProject?.id ?? null;
    if (scopePid && cfg.projects?.[scopePid]) return cfg.projects[scopePid];
    return cfg.global ?? null;
  }, [meshSnapshot?.styleConfig, viewMode, boardScopeProjectId, selectedProject?.id]);

  const selectedReviewSession: ReviewSession | null = useMemo(
    () => (meshSnapshot?.sessions ?? []).find(s => s.sessionId === selectedReviewId) ?? null,
    [meshSnapshot?.sessions, selectedReviewId],
  );

  const refreshActiveMesh = useCallback(async () => {
    const scopeId = viewMode === "board" ? boardScopeProjectId : null;
    const focusId = viewMode === "board" ? boardScopeProjectId : selectedProjectId;
    await Promise.allSettled([
      loadMesh(scopeId, focusId),
      viewMode === "board" ? loadBoard(boardScopeProjectId) : Promise.resolve(),
    ]);
    window.dispatchEvent(new CustomEvent("helm-mesh-changed", { detail: { origin: "projects-refresh" } }));
  }, [viewMode, boardScopeProjectId, selectedProjectId, loadMesh, loadBoard]);

  const executeOpenReview = useCallback(
    async (profile: ReviewProfile, playbook?: PlaybookEntry, overrideProjectId?: string | null) => {
      const targetProj =
        (overrideProjectId ? sel.projects.find(p => p.id === overrideProjectId) : null) ??
        selectedProject ??
        sel.projects[0] ??
        null;
      if (!targetProj || !bridge?.meshOpenReview) {
        toast.show("请先选择一个本地项目", { tone: "warn" });
        return;
      }
      const res = await bridge.meshOpenReview(targetProj.id, {
        worktreeId: overrideProjectId && overrideProjectId !== selectedProject?.id ? null : activeWorktreeIdRef.current,
        profile,
        playbookId: playbook?.id ?? null,
        title: playbook?.title ?? null,
      });
      if (!res.ok) {
        toast.show("创建审查单失败，请重试", { tone: "warn" });
        return;
      }
      await copyPlainText(
        res.directive.shortPrompt,
        `已生成「${res.session.title}」并复制交接指令，粘贴给外部 Agent 即可开始`,
      );
      setViewMode("workbench");
      projectNavigation.focusProject({ projectId: targetProj.id, tab: "governance" });
      await refreshActiveMesh();
    },
    [selectedProject, sel.projects, bridge, refreshActiveMesh],
  );

  const requestAgentReview = useCallback(
    (profile: ReviewProfile, playbook?: PlaybookEntry, overrideProjectId?: string | null) => {
      const label =
        playbook?.title ??
        (profile === "frontend"
          ? "前端界面与动效审查"
          : profile === "backend"
            ? "后端与接口审查"
            : profile === "release"
              ? "发版全量终审"
              : "当前改动快速审查");
      if (connectedAgentCount === 0) {
        setUnconnectedPrompt({
          title: label,
          manualCopy: () => executeOpenReview(profile, playbook, overrideProjectId),
        });
        return;
      }
      void executeOpenReview(profile, playbook, overrideProjectId);
    },
    [connectedAgentCount, executeOpenReview],
  );

  const executeCopyCleanup = useCallback(async () => {
    const targetProj = selectedProject ?? sel.projects[0] ?? null;
    if (!targetProj || !bridge?.meshCleanupDirective) return;
    const res = await bridge.meshCleanupDirective(targetProj.id);
    if (res.ok) {
      await copyPlainText(res.directive.shortPrompt, "已复制空间体检指令（两步确认，不删源码）");
    }
  }, [selectedProject, sel.projects, bridge]);

  const requestAgentCleanup = useCallback(() => {
    if (connectedAgentCount === 0) {
      setUnconnectedPrompt({
        title: "Agent 空间体检",
        manualCopy: executeCopyCleanup,
      });
      return;
    }
    void executeCopyCleanup();
  }, [connectedAgentCount, executeCopyCleanup]);

  const handleNavigateSurfacePage = useCallback((target: string) => {
    switch (target) {
      case "projects.compare":
        setViewMode("board");
        setOpenCompareSeq(n => n + 1);
        return;
      case "projects.board":
        setViewMode("board");
        return;
      case "projects.governance":
        setViewMode("workbench");
        projectNavigation.setTab("governance");
        return;
      case "projects.storage":
        setViewMode("workbench");
        projectNavigation.setTab("storage");
        return;
      case "projects.overview":
        setViewMode("workbench");
        projectNavigation.setTab("overview");
        return;
      case "projects.git":
        setViewMode("workbench");
        projectNavigation.setTab("git");
        return;
      case "projects.github":
        setViewMode("workbench");
        projectNavigation.setTab("github");
        return;
      case "projects.budget":
        setViewMode("workbench");
        projectNavigation.setTab("sessions");
        return;
      case "overview":
        showView("quota");
        return;
      case "stats":
        showView("stats");
        return;
      case "sessions":
        showView("sessions");
        return;
      case "sources":
        showView("sources");
        return;
      case "settings":
        showView("settings");
        return;
      default:
        return;
    }
  }, []);

  const handleSurfaceRunGovernance = useCallback(
    (tier: GateTier) => {
      setViewMode("workbench");
      projectNavigation.setTab("governance");
      void handleRunGovernance(tier);
    },
    [handleRunGovernance],
  );

  return (
      <StyleProfileProvider
        profile={effectiveStyleProfile}
        globalProfile={meshSnapshot?.styleConfig?.global}
        className="h-full min-h-0"
      >
      <div ref={workbenchRef} className="pj-workbench" data-projects-page data-view-mode={viewMode}>
        <header className="pj-topbar" aria-label="项目工作台工具栏" data-unified-topbar>
          <div className="pj-topbar-l">
            <div data-view-mode-switch data-mode={viewMode} className="shrink-0">
              <Segmented
                size="compact"
                value={viewMode}
                onChange={next => {
                  setSwitcherOpen(false);
                  setViewMode(next);
                }}
                aria-label="视图切换"
                items={[
                  { value: "workbench" as const, label: "工作台" },
                  { value: "board" as const, label: "看板" },
                ]}
              />
            </div>

            <div ref={switcherRef} className="relative min-w-0 shrink-0">
              <button
                type="button"
                className="pj-switcher-trigger"
                aria-expanded={switcherOpen}
                aria-haspopup="listbox"
                data-project-switcher
                onClick={() => setSwitcherOpen(open => !open)}
                title={viewMode === "board" ? "切换看板项目范围" : (selectedProject?.root ?? "选择或添加本地项目")}
              >
                {viewMode === "workbench" && conflictCount > 0 ? (
                  <IconAlertTriangle size={14} className="shrink-0 text-destructive" aria-hidden="true" />
                ) : (
                  <IconGitFork size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                )}
                <span className="min-w-0 truncate font-semibold text-foreground">
                  {viewMode === "board"
                    ? boardScopeLabel
                    : selectedProject
                      ? selectedProject.name
                      : sel.loading
                        ? "加载项目中…"
                        : "选择项目"}
                </span>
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
                      {viewMode === "board" ? (
                        <SideRow
                          selected={boardScopeProjectId === null}
                          onClick={() => {
                            setBoardScopeProjectId(null);
                            setSwitcherOpen(false);
                          }}
                          lead={<IconGitFork size={14} className="text-muted-foreground" aria-hidden="true" />}
                          tail={String(sel.projects.length)}
                        >
                          <span className="block truncate font-medium">{"全部项目"}</span>
                        </SideRow>
                      ) : null}
                      {filteredProjects.map(project => {
                        const isSelected = viewMode === "board"
                          ? boardScopeProjectId === project.id
                          : selectedProject?.id === project.id;
                        const agents = agentsForProject([project.root, ...project.worktreePaths, ...(project.aliasPaths ?? [])]);
                        return (
                          <SideRow
                            key={project.id}
                            selected={isSelected}
                            onClick={() => {
                              if (viewMode === "board") {
                                setBoardScopeProjectId(project.id);
                              } else {
                                projectNavigation.selectProject(project.id);
                              }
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
                            tail={project.worktreeCount > 1 ? `工作树 ${project.worktreeCount}` : project.dirtyCount ? `${project.dirtyCount} 改` : undefined}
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
              <div className="pj-wt-select min-w-0" data-topbar-wt-picker>
                <Select
                  size="compact"
                  aria-label="选择活动工作树"
                  value={activeWorktree?.id ?? git.worktrees[0].id}
                  onChange={nextId => {
                    setWorktreeId(nextId);
                    void loadGitOnly(selectedProject.id, { wtId: nextId });
                  }}
                  options={git.worktrees.map(wt => ({
                    value: wt.id,
                    label: `${wt.branch || wt.name}${wt.dirtyFiles.length ? ` · ${wt.dirtyFiles.length} 改` : ""}`,
                  }))}
                />
              </div>
            ) : null}
          </div>

          <div className="pj-topbar-r">
            {viewMode === "board" ? (
              <div className="pj-topbar-search" data-board-search>
                <SearchField
                  value={boardQuery}
                  onChange={setBoardQuery}
                  placeholder="搜索会话、项目或分支…"
                  variant="filled"
                  aria-label="搜索 Agent 协同看板"
                />
              </div>
            ) : selectedProject && topbarHandoffItems.length ? (
              <>
                <span className="pj-handoff-btn-full shrink-0" data-topbar-agent-handoff>
                  <Menu
                    align="end"
                    trigger={
                      <Button variant="secondary" size="compact" leadingIcon={IconRobot} onClick={() => {}}>
                        {"交给 Agent"}
                      </Button>
                    }
                    items={topbarHandoffItems}
                  />
                </span>
                <span className="pj-handoff-btn-compact shrink-0" data-topbar-agent-handoff-compact>
                  <Menu
                    align="end"
                    trigger={
                      <button
                        type="button"
                        className="pj-handoff-icon-secondary"
                        aria-label="交给 Agent（复制项目事实交接单）"
                        title="交给 Agent（复制项目事实交接单）"
                      >
                        <IconRobot size={14} aria-hidden="true" />
                      </button>
                    }
                    items={topbarHandoffItems}
                  />
                </span>
              </>
            ) : null}

            {selectedProject?.isGit ? (
              <>
                <span className="pj-wt-btn-full shrink-0" data-topbar-new-wt>
                  <Button
                    variant={hasPagePrimary ? "secondary" : "primary"}
                    size="compact"
                    leadingIcon={IconPlus}
                    onClick={() => setCreateWtOpen(true)}
                  >
                    {"分配新工作树"}
                  </Button>
                </span>
                <span className="pj-wt-btn-compact shrink-0">
                  <button
                    type="button"
                    className={hasPagePrimary ? "pj-handoff-icon-secondary" : "pj-wt-icon-primary"}
                    aria-label="分配新工作树"
                    title="分配并行工作树与任务范围"
                    onClick={() => setCreateWtOpen(true)}
                  >
                    <IconPlus size={14} aria-hidden="true" />
                  </button>
                </span>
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

            <span className="shrink-0" data-topbar-refresh>
              <IconButton
                icon={IconRefresh}
                label={viewMode === "board" ? "刷新协同看板" : "刷新当前项目"}
                size="compact"
                loading={
                  viewMode === "board"
                    ? boardLoading || meshLoading
                    : sel.loading
                      || (sel.tab === "overview" && overviewLoading)
                      || (sel.tab === "git" && gitLoading)
                      || (sel.tab === "governance" && governanceLoading)
                      || (sel.tab === "storage" && storageLoading)
                }
                onClick={() => {
                  if (viewMode === "board") {
                    return Promise.allSettled([
                      loadBoard(boardScopeProjectId),
                      loadMesh(boardScopeProjectId, boardScopeProjectId),
                    ]);
                  }
                  const tasks: Promise<unknown>[] = [projectNavigation.refreshList()];
                  if (selectedProject) {
                    if (sel.tab === "overview") {
                      tasks.push(loadOverviewOnly(selectedProject.id, true));
                    } else if (sel.tab === "git") {
                      tasks.push(loadGitOnly(selectedProject.id, undefined, true), loadCollaboration(selectedProject.id));
                    } else if (sel.tab === "governance") {
                      tasks.push(loadGovernance(selectedProject.id, activeWorktreeIdRef.current), loadCollaboration(selectedProject.id));
                    } else if (sel.tab === "storage") {
                      tasks.push(loadStorage({ projectId: selectedProject.id, scope: storageScope, force: true }));
                    } else if (sel.tab === "github") {
                      window.dispatchEvent(new Event("projects-github-refresh-request"));
                    } else {
                      tasks.push(loadGitOnly(selectedProject.id, undefined, true), loadCollaboration(selectedProject.id));
                    }
                  } else if (sel.tab === "storage" && storageScope === "all") {
                    tasks.push(loadStorage({ projectId: null, scope: "all", force: true }));
                  } else if (sel.tab === "github") {
                    window.dispatchEvent(new Event("projects-github-refresh-request"));
                  }
                  return Promise.allSettled(tasks);
                }}
              />
            </span>

            {moreMenuItems.length > 0 ? (
              <span className="shrink-0" data-topbar-more>
                <Menu
                  align="end"
                  trigger={
                    <IconButton
                      icon={IconDots}
                      label="更多项目操作"
                      size="compact"
                      onClick={() => {}}
                    />
                  }
                  items={moreMenuItems}
                />
              </span>
            ) : null}
          </div>
        </header>

        {sel.error ? (
          <div className="px-3 pt-2">
            <Banner tone="error" animate={false}>{sel.error}</Banner>
          </div>
        ) : null}

        <div className="pj-workbench-body">
          {visitedBoard ? (
            <div className="pj-stage-layer" hidden={viewMode !== "board"} data-board-stage>
              <FrozenTabPane active={active && viewMode === "board"}>
                <MemoAgentBoard
                  openCompareSeq={openCompareSeq}
                  project={
                    boardScopeProjectId
                      ? (sel.projects.find(p => p.id === boardScopeProjectId) ?? null)
                      : null
                  }
                  projects={sel.projects}
                  meshSnapshot={meshSnapshot}
                  meshLoading={meshLoading}
                  boardSnapshot={boardSnapshot}
                  boardLoading={boardLoading}
                  query={boardQuery}
                  onRefreshMesh={refreshActiveMesh}
                  onOpenConnect={() => setConnectOpen(true)}
                  onOpenLibrary={() => setLibraryState({ open: true, tab: "playbooks" })}
                  onOpenStylePanel={() => setLibraryState({ open: true, tab: "style" })}
                  onOpenSeat={handleOpenBoardSeat}
                  onOpenSeatTab={handleOpenBoardSeatTab}
                  onOpenTimeline={setTimelineTarget}
                  onCopySeatHandoff={handleCopySeatHandoff}
                  onOpenCreateWorktree={selectedProject?.isGit ? () => setCreateWtOpen(true) : undefined}
                  onStartReview={(pid, profile) => requestAgentReview(profile, undefined, pid)}
                  onInspectReview={sess => setSelectedReviewId(sess.sessionId)}
                  onNavigateStorage={() => {
                    setViewMode("workbench");
                    projectNavigation.setTab("storage");
                  }}
                  onNavigateGovernance={() => {
                    setViewMode("workbench");
                    projectNavigation.setTab("governance");
                  }}
                  onNavigatePage={handleNavigateSurfacePage}
                  onRunGovernanceTier={handleSurfaceRunGovernance}
                  onOpenFile={(projectId, wtId, appId, relPath, line) => void openMeshFile(projectId, wtId, appId, relPath, line)}
                  onOpenFolder={(projectId, wtId) => void bridge?.openFolder(projectId, wtId)}
                  onOpenUrl={url => void bridge?.openUrl(url)}
                />
              </FrozenTabPane>
            </div>
          ) : null}

          <div className="pj-tab-pane" hidden={viewMode !== "workbench"} data-workbench-stage>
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
                          <span
                            className="pj-nav-tail shrink-0 text-micro text-muted-foreground tabular-nums"
                            data-tone={item.tailTone && item.tailTone !== "neutral" ? item.tailTone : undefined}
                          >
                            {item.tail}
                          </span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>

                {selectedProject?.isGit && !git && gitLoading ? (
                  <div className="pj-skeleton" aria-busy="true" aria-label="正在加载工作树与分支列表">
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
                        placeholder="筛选工作树 / 分支…"
                        variant="filled"
                        aria-label="筛选分支与工作树"
                      />
                    </div>

                    <Disclosure
                      defaultOpen
                      summary={<span className="pj-rail-section-label">{"并行工作树 (" + visibleWorktrees.length + ")"}</span>}
                    >
                      <div className="flex flex-col gap-0.5">
                        {visibleWorktrees.map(wt => {
                          const seat = seatByWorktreeId.get(wt.id) ?? null;
                          const uniqueAgents = seat?.activeAgents.length
                            ? seat.activeAgents.slice(0, 3)
                            : (worktreeAgentsById.get(wt.id) ?? []);
                          const wtConflict = git.conflicts.some(c => c.worktreeIds.includes(wt.id));
                          const dotTone = seat
                            ? seat.status === "needs_you"
                              ? "err"
                              : seat.status === "in_review"
                                ? "warn"
                                : seat.status === "ready" || seat.status === "merged_cleanup"
                                  ? "ok"
                                  : "work"
                            : wtConflict
                              ? "err"
                              : wt.dirtyFiles.length
                                ? "warn"
                                : "ok";
                          const seatStatusText = seat?.statusLabel || (wt.dirtyFiles.length ? `${wt.dirtyFiles.length} 处改动` : (wt.branch || "(detached)"));
                          const seatCostText = seat && seat.estimatedCostUsd > 0 ? `$${seat.estimatedCostUsd.toFixed(2)}` : undefined;
                          return (
                            <SideRow
                              key={wt.id}
                              selected={activeWorktree?.id === wt.id}
                              onClick={() => {
                                setWorktreeId(wt.id);
                                if (sel.tab !== "git" && sel.tab !== "governance" && sel.tab !== "sessions" && sel.tab !== "github") {
                                  projectNavigation.setTab("git");
                                }
                                void loadGitOnly(selectedProject.id, { wtId: wt.id });
                              }}
                              lead={
                                dotTone === "work" ? (
                                  <AgentConcentricSpinner size={13} tone="accent" />
                                ) : (
                                  <span className="pj-seat-dot" data-tone={dotTone} aria-hidden="true" />
                                )
                              }
                              tail={seatCostText ?? (wt.dirtyFiles.length ? String(wt.dirtyFiles.length) : undefined)}
                              below={
                                <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-micro text-muted-foreground">
                                  <AgentShimmerText
                                    text={seatStatusText}
                                    active={dotTone === "work"}
                                    className="min-w-0 flex-1 truncate"
                                  />
                                  {uniqueAgents.length > 1 ? (
                                    <AgentAvatarStack
                                      items={uniqueAgents.map(ag => ({ id: ag, agent: ag, label: ag }))}
                                      size={18}
                                      max={3}
                                    />
                                  ) : uniqueAgents.length === 1 ? (
                                    <span className="flex shrink-0 items-center">
                                      <AgentMark agent={uniqueAgents[0]} variant="icon" size={14} />
                                    </span>
                                  ) : null}
                                </span>
                              }
                              title={wt.path}
                            >
                              <span className="block truncate">{wt.branch || (wt.isMain ? `${wt.name} (主)` : wt.name)}</span>
                            </SideRow>
                          );
                        })}
                      </div>
                    </Disclosure>

                    <Disclosure
                      defaultOpen
                      summary={<span className="pj-rail-section-label">{"本地分支 (" + localBranches.length + ")"}</span>}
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
                {visitedTabs.storage ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "storage"} data-project-tab-pane="storage">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "storage"}>
                    <MemoStorageTab
                      project={selectedProject}
                      git={git}
                      governance={governance}
                      collaboration={collaboration}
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
                      onOpenWorktreeCleanup={wtId => {
                        setWorktreeId(wtId);
                        openGitView("worktrees");
                        if (selectedProject) void loadGitOnly(selectedProject.id, { wtId });
                      }}
                      meshSnapshot={meshSnapshot}
                      onRefreshMesh={refreshActiveMesh}
                      onRequestAgentCleanup={requestAgentCleanup}
                      onOpenStylePanel={() => setLibraryState({ open: true, tab: "style" })}
                      onNavigatePage={handleNavigateSurfacePage}
                      onRunGovernanceTier={handleSurfaceRunGovernance}
                      onOpenFile={(pid, wtId, relPath, line) => void openMeshFile(pid, wtId, "system", relPath, line)}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}

                {visitedTabs.sessions ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "sessions"} data-project-tab-pane="sessions">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "sessions"}>
                    <MemoSessionsBudgetTab
                      project={selectedProject}
                      git={git}
                      overview={overview}
                      governance={governance}
                      worktreeId={activeWorktreeId}
                      onGovernanceStateChange={applyGovernanceState}
                      onOpenGovernance={openGovernanceView}
                      active={active && viewMode === "workbench" && sel.tab === "sessions"}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}

                {visitedTabs.github ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "github"} data-project-tab-pane="github">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "github"}>
                    <MemoGithubTab
                      project={selectedProject}
                      git={git}
                      governance={governance}
                      collaboration={collaboration}
                      onOpenGovernance={openGovernanceView}
                      onOpenTimeline={setTimelineTarget}
                      onFocusWorktree={wtId => {
                        setWorktreeId(wtId);
                        openGitView("worktrees");
                        if (selectedProject) void loadGitOnly(selectedProject.id, { wtId });
                      }}
                      onCollaborationSync={handleGithubCollaborationSync}
                      onJumpCommit={sha => {
                        if (!selectedProject) return;
                        setGitSubView("graph");
                        projectNavigation.focusProject({
                          projectId: selectedProject.id,
                          tab: "git",
                          commitHash: sha,
                        });
                      }}
                      active={active && viewMode === "workbench" && sel.tab === "github"}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}

                {(sel.tab === "overview" || sel.tab === "governance" || sel.tab === "git") && sel.loading && !selectedProject ? (
                  <div className="pj-skeleton" data-projects-loading aria-busy="true" aria-label="正在加载本地项目与 Git 工作树">
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-grid">
                      <div className="pj-skeleton-block" />
                      <div className="pj-skeleton-block" />
                    </div>
                    <span className="text-caption text-muted-foreground">{"正在加载项目信息…"}</span>
                  </div>
                ) : null}

                {(sel.tab === "overview" || sel.tab === "governance" || sel.tab === "git") && !sel.loading && !selectedProject ? (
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
                ) : null}

                {selectedProject && visitedTabs.overview ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "overview"} data-project-tab-pane="overview">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "overview"}>
                    <MemoOverviewTab
                      project={selectedProject}
                      git={git}
                      overview={overview}
                      loading={overviewLoading}
                      error={overviewError}
                      worktreeId={activeWorktreeId}
                      governance={governance}
                      collaboration={collaboration}
                      governanceRunning={governanceRunning}
                      focusDocSignal={focusDocSignal}
                      onConsumeFocusDoc={clearFocusDocSignal}
                      onOpenGovernance={openGovernanceView}
                      onOpenGithub={() => projectNavigation.setTab("github")}
                      onOpenStorage={() => projectNavigation.setTab("storage")}
                      onRefresh={() => void loadOverviewOnly(selectedProject.id, true)}
                      onOpenGit={() => openGitView("graph")}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}

                {selectedProject && visitedTabs.governance ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "governance"} data-project-tab-pane="governance">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "governance"}>
                    <MemoGovernanceTab
                      active={active && viewMode === "workbench" && sel.tab === "governance"}
                      project={selectedProject}
                      git={git}
                      overview={overview}
                      collaboration={collaboration}
                      worktreeId={activeWorktreeId}
                      state={governance}
                      loading={governanceLoading}
                      error={governanceError}
                      running={governanceRunning}
                      progressEvents={governanceProgress}
                      onRun={tier => void handleRunGovernance(tier)}
                      onCancel={() => void handleCancelGovernance()}
                      onRefresh={() => void loadGovernance(selectedProject.id, activeWorktreeId, { forceSpinner: true })}
                      onStateChange={applyGovernanceState}
                      onGitChanged={() => {
                        void loadGitOnly(selectedProject.id, { wtId: activeWorktreeIdRef.current }, true);
                      }}
                      onOpenDoc={openGovernanceDoc}
                      onOpenFile={(appId, relPath, line, overrideWorktreeId) => {
                        if (overrideWorktreeId && selectedProject) {
                          void openMeshFile(selectedProject.id, overrideWorktreeId, appId, relPath, line);
                        } else {
                          void openGovernanceFile(appId, relPath, line);
                        }
                      }}
                      meshSnapshot={meshSnapshot}
                      onRefreshMesh={refreshActiveMesh}
                      onStartAgentReview={profile => requestAgentReview(profile)}
                      onInspectReview={sess => setSelectedReviewId(sess.sessionId)}
                      onOpenLibrary={() => setLibraryState({ open: true, tab: "playbooks" })}
                      onOpenStylePanel={() => setLibraryState({ open: true, tab: "style" })}
                      onNavigatePage={handleNavigateSurfacePage}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}

                {selectedProject && visitedTabs.git ? (
                  <div className="pj-tab-pane" hidden={viewMode !== "workbench" || sel.tab !== "git"} data-project-tab-pane="git">
                    <FrozenTabPane active={active && viewMode === "workbench" && sel.tab === "git"}>
                    <MemoGitTab
                      active={active && viewMode === "workbench" && sel.tab === "git"}
                      project={selectedProject}
                      git={git}
                      overview={overview}
                      governance={governance}
                      collaboration={collaboration}
                      onOpenGovernance={openGovernanceView}
                      onOpenTimeline={setTimelineTarget}
                      onOpenBoard={() => setViewMode("board")}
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
                        void loadCollaboration(selectedProject.id);
                      }}
                    />
                    </FrozenTabPane>
                  </div>
                ) : null}
              </div>
            }
          />
          </div>
        </div>

        <Sheet
          open={createWtOpen}
          onOpenChange={setCreateWtOpen}
          title="分配新并行工作树"
          description="为并行 Agent 分配独立分支与目录，可选设定允许或禁止修改的目录范围。"
        >
          {createWtOpen ? (
            <Form onSubmit={() => void handleCreateWorktree()} aria-label="创建工作树">
              <TextField
                label="分支名称"
                value={newBranch}
                onChange={setNewBranch}
                placeholder="例如 feat/agent-handoff"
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
              <div className="flex flex-col gap-2.5 rounded-xl bg-surface-1 p-3">
                <span className="text-caption font-semibold text-foreground">{"任务范围（可选）"}</span>
                <TextField
                  label="任务标题"
                  value={newTaskTitle}
                  onChange={setNewTaskTitle}
                  placeholder="填写后自动设定任务范围，例如：修复 PR 审查意见"
                />
                <TextArea
                  label="允许修改路径（每行或逗号分隔）"
                  value={newAllowedPaths}
                  onChange={setNewAllowedPaths}
                  rows={3}
                  placeholder="例如 ui/src/pages/projects/**"
                />
                <TextArea
                  label="禁止修改路径（可选）"
                  value={newForbiddenPaths}
                  onChange={setNewForbiddenPaths}
                  rows={3}
                  placeholder="例如 src/core/**"
                />
                {(() => {
                  const existing = (collaboration?.contracts ?? []).filter(c => c.contract.allowedPaths.length > 0);
                  if (!existing.length) return null;
                  const typed = newAllowedPaths
                    .split(/[\n,]+/)
                    .map(s => s.trim().toLowerCase())
                    .filter(Boolean);
                  const overlapHits = typed.length
                    ? existing.filter(c =>
                        c.contract.allowedPaths.some(p => {
                          const lp = p.toLowerCase();
                          return typed.some(t => t === lp || t.startsWith(lp.replace(/\*+$/, "")) || lp.startsWith(t.replace(/\*+$/, "")));
                        }),
                      )
                    : [];
                  return (
                    <div className="flex flex-col gap-1 text-micro text-muted-foreground">
                      <span>{`当前并行工作树已占目录：${existing.map(c => `${c.branch || c.worktreeId} (${c.contract.allowedPaths.slice(0, 2).join(", ")})`).join("；")}`}</span>
                      {overlapHits.length > 0 ? (
                        <span className="pj-st-warn">
                          {`注意：与 ${overlapHits.map(c => c.branch || c.worktreeId).join("、")} 的允许目录可能存在交集`}
                        </span>
                      ) : null}
                    </div>
                  );
                })()}
              </div>
              <div className="flex justify-end gap-2 pt-2">
                <Button variant="ghost" onClick={() => setCreateWtOpen(false)}>{"取消"}</Button>
                <Button variant="primary" type="submit" loading={creatingWt}>{"创建并分配"}</Button>
              </div>
            </Form>
          ) : null}
        </Sheet>

        <TimelineSheet
          target={timelineTarget}
          project={selectedProject}
          onClose={() => setTimelineTarget(null)}
        />

        {(() => {
          const connectProject =
            viewMode === "board"
              ? (boardScopeProjectId ? (sel.projects.find(p => p.id === boardScopeProjectId) ?? null) : null)
              : selectedProject;
          return (
        <McpConnectSheet
          open={connectOpen}
          onOpenChange={setConnectOpen}
          mcpBinary={meshSnapshot?.mcpBinary ?? "helm.exe"}
          agents={meshSnapshot?.agents ?? []}
          builtinSkills={meshSnapshot?.builtinSkills}
          skillTargets={meshSnapshot?.skillTargets}
          cliShim={meshSnapshot?.cliShim ?? null}
          projectName={connectProject?.name ?? null}
          onToggleMcp={async (agent, connect) => {
            if (!bridge?.meshConnectMcp) return;
            const res = await bridge.meshConnectMcp(agent, connect, connectProject?.id ?? null);
            if (res.ok) {
              const label = meshSnapshot?.agents.find(a => a.agent === agent)?.label ?? agent;
              toast.show(`${connect ? "已接入" : "已断开"} ${label}`);
              await refreshActiveMesh();
            } else {
              const msg =
                res.error === "MCP_CONFIG_INVALID_JSON"
                  ? "目标配置文件语法异常，已跳过写入以保护原文件"
                  : res.error === "MCP_MANUAL_ONLY"
                    ? "该工具需先指定配置文件或手动复制片段"
                    : "配置更新失败，请检查文件权限";
              toast.show(msg, { tone: "warn" });
            }
          }}
          onToggleHooks={async (agent, connect) => {
            if (!bridge?.meshConnectHooks) return;
            if (!connectProject) {
              toast.show("请先在顶栏选中具体项目后再切换项目级护栏", { tone: "warn" });
              return;
            }
            const res = await bridge.meshConnectHooks(agent, connectProject.id, connect);
            if (res.ok) {
              toast.show(`${connect ? "已开启" : "已关闭"}项目级越界护栏`);
              await refreshActiveMesh();
            } else {
              toast.show("更新护栏失败", { tone: "warn" });
            }
          }}
          onPickConfig={
            bridge?.meshPickMcpConfig
              ? async agent => {
                  const res = await bridge.meshPickMcpConfig!(agent, connectProject?.id ?? null);
                  if (res.ok) {
                    toast.show("已更新该工具配置文件路径");
                    await refreshActiveMesh();
                  } else if (!res.canceled) {
                    const msg =
                      res.error === "MCP_CUSTOM_PATH_FORBIDDEN_SENSITIVE"
                        ? "安全限制：不允许指向认证或凭据文件"
                        : "无效的配置文件路径";
                    toast.show(msg, { tone: "warn" });
                  }
                }
              : undefined
          }
          onResetConfigOverride={
            bridge?.meshResetMcpConfigOverride
              ? async agent => {
                  const res = await bridge.meshResetMcpConfigOverride!(agent, connectProject?.id ?? null);
                  if (res.ok) {
                    toast.show("已恢复自动识别配置路径");
                    await refreshActiveMesh();
                  }
                }
              : undefined
          }
          onPickCustomFile={
            bridge?.meshPickCustomAgentFile
              ? async () => {
                  const res = await bridge.meshPickCustomAgentFile!();
                  return res.ok ? res.path : null;
                }
              : undefined
          }
          onUpsertCustomAgent={
            bridge?.meshUpsertCustomAgent
              ? async (label, configPath, format) => {
                  const res = await bridge.meshUpsertCustomAgent!(
                    label,
                    configPath,
                    format,
                    connectProject?.id ?? null,
                  );
                  if (res.ok) {
                    toast.show(`已添加自定义工具 ${label}`);
                    await refreshActiveMesh();
                    return true;
                  }
                  const msg =
                    res.error === "MCP_CUSTOM_PATH_FORBIDDEN_SENSITIVE"
                      ? "安全限制：不允许指向认证或凭据文件"
                      : res.error === "MCP_CUSTOM_PATH_UNSUPPORTED_EXT"
                        ? "仅支持 .json / .jsonc / .toml / .yaml 配置文件"
                        : "添加失败，请检查名称与绝对路径";
                  toast.show(msg, { tone: "warn" });
                  return false;
                }
              : undefined
          }
          onRemoveCustomAgent={
            bridge?.meshRemoveCustomAgent
              ? async agent => {
                  const res = await bridge.meshRemoveCustomAgent!(agent, connectProject?.id ?? null);
                  if (res.ok) {
                    toast.show("已移除自定义工具");
                    await refreshActiveMesh();
                  }
                }
              : undefined
          }
          onSyncSkills={
            bridge?.meshSyncSkills
              ? async (targetId, forceOverwrite) => {
                  const res = await bridge.meshSyncSkills!(targetId, {
                    projectId: connectProject?.id ?? null,
                    forceOverwrite: Boolean(forceOverwrite),
                  });
                  if (res.ok) {
                    const { written, skippedModified } = res.report;
                    if (skippedModified.length > 0 && written.length === 0) {
                      toast.show(`已跳过 ${skippedModified.length} 处本地修改的技能`, { tone: "warn" });
                    } else {
                      toast.show(`已同步 ${written.length} 项官方技能`);
                    }
                    await refreshActiveMesh();
                  } else {
                    toast.show("同步官方技能失败，请检查目标目录权限", { tone: "warn" });
                  }
                }
              : undefined
          }
          onInstallCliShim={
            bridge?.meshInstallCliShim
              ? async () => {
                  const res = await bridge.meshInstallCliShim!();
                  if (res.ok) {
                    toast.show("已生成本地 helm.cmd 命令行包装器");
                    await refreshActiveMesh();
                  } else {
                    toast.show("生成 helm.cmd 失败", { tone: "warn" });
                  }
                }
              : undefined
          }
        />
          );
        })()}

        <PlaybookLibrarySheet
          open={libraryState.open}
          onOpenChange={open => setLibraryState(prev => ({ ...prev, open }))}
          initialTab={libraryState.tab}
          playbooks={meshSnapshot?.playbooks ?? []}
          playbooksDir={meshSnapshot?.playbooksDir ?? ""}
          domProbeJs={meshSnapshot?.visualRubric.domProbeJs ?? ""}
          styleConfig={meshSnapshot?.styleConfig ?? null}
          activeProjectId={selectedProject?.id ?? null}
          onOpenPlaybooksDir={() => void bridge?.meshOpenPlaybooksDir?.()}
          onStartPlaybookReview={pb => {
            const prof: ReviewProfile =
              pb.id === "review-frontend-visual" || pb.category === "visual"
                ? "frontend"
                : pb.id === "review-release"
                  ? "release"
                  : pb.id === "review-backend"
                    ? "backend"
                    : pb.id === "review-fast"
                      ? "fast"
                      : "custom";
            requestAgentReview(prof, pb);
          }}
          onSaveStyle={async (profile, pid) => {
            if (!bridge?.meshStyleSet) return;
            try {
              const res = await bridge.meshStyleSet(profile, pid);
              if (res.ok) {
                toast.show("界面风格已更新");
                window.dispatchEvent(new Event("helm-style-changed"));
                await refreshActiveMesh();
              } else {
                toast.show("保存界面风格失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("保存界面风格失败，请重试", { tone: "warn" });
            }
          }}
          onResetStyle={async pid => {
            if (!bridge?.meshStyleReset) return;
            try {
              const res = await bridge.meshStyleReset(pid);
              if (res.ok) {
                toast.show("已恢复 Helm 原生风格");
                window.dispatchEvent(new Event("helm-style-changed"));
                await refreshActiveMesh();
              } else {
                toast.show("恢复原生风格失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("恢复原生风格失败，请重试", { tone: "warn" });
            }
          }}
          onResolveStyleProposal={async (proposalId, apply, pid) => {
            if (!bridge?.meshStyleApplyProposal) return;
            try {
              const res = await bridge.meshStyleApplyProposal(proposalId, apply, pid ?? null);
              if (res.ok) {
                toast.show(apply ? "已应用建议风格" : "已忽略该建议");
                window.dispatchEvent(new Event("helm-style-changed"));
                await refreshActiveMesh();
              } else {
                toast.show("处理风格建议失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("处理风格建议失败，请重试", { tone: "warn" });
            }
          }}
        />

        <ReviewDrawer
          session={selectedReviewSession}
          onClose={() => setSelectedReviewId(null)}
          onAdvanceRound={async sess => {
            if (!bridge?.meshOpenReview) return;
            try {
              const res = await bridge.meshOpenReview(sess.projectId, {
                worktreeId: sess.worktreeId,
                profile: sess.profile,
                playbookId: sess.playbookId,
                sessionId: sess.sessionId,
              });
              if (res.ok) {
                await copyPlainText(res.directive.shortPrompt, "已开启下一轮复验并复制交接指令");
                await refreshActiveMesh();
              } else {
                toast.show("开启复验失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("开启复验失败，请重试", { tone: "warn" });
            }
          }}
          onCancelSession={async sess => {
            if (!bridge?.meshCancelReview) return;
            try {
              const res = await bridge.meshCancelReview(sess.projectId, sess.sessionId, "已取消");
              if (res.ok) {
                toast.show(`已取消「${sess.title}」`);
                await refreshActiveMesh();
              } else {
                toast.show("取消审查失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("取消审查失败，请重试", { tone: "warn" });
            }
          }}
          onDeleteSession={async sess => {
            if (!bridge?.meshDeleteReview) return;
            try {
              const res = await bridge.meshDeleteReview(sess.projectId, sess.sessionId);
              if (res.ok) {
                toast.show("已移除审查记录");
                await refreshActiveMesh();
              } else {
                toast.show("移除审查记录失败，请重试", { tone: "warn" });
              }
            } catch {
              toast.show("移除审查记录失败，请重试", { tone: "warn" });
            }
          }}
          onLaunchTerminal={async (sess, agent) => {
            if (!bridge?.meshLaunchAgentTerminal) return;
            const res = await bridge.meshLaunchAgentTerminal(sess.projectId, agent, {
              worktreeId: sess.worktreeId,
            });
            if (res.ok) toast.show(res.message);
            else toast.show("无法打开终端，请检查本机环境", { tone: "warn" });
          }}
          onOpenFile={(pid, wtId, appId, relPath, line) => void openMeshFile(pid, wtId, appId, relPath, line)}
        />

        <UnconnectedAgentPrompt
          open={Boolean(unconnectedPrompt)}
          actionTitle={unconnectedPrompt?.title ?? "Agent 协同"}
          onOpenChange={open => {
            if (!open) setUnconnectedPrompt(null);
          }}
          onOpenConnect={() => setConnectOpen(true)}
          onProceedManualCopy={async () => {
            if (unconnectedPrompt) await unconnectedPrompt.manualCopy();
          }}
        />

        <AgentHandoffSheet />
      </div>
      </StyleProfileProvider>
  );
}
