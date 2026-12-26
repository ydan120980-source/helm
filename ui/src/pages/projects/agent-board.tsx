import { useEffect, useMemo, useState } from "react";
import {
  IconActivity,
  IconAlertCircle,
  IconArrowRight,
  IconBook,
  IconChecks,
  IconCopy,
  IconExternalLink,
  IconEyeCheck,
  IconFolder,
  IconGitBranch,
  IconGitCommit,
  IconGitFork,
  IconGitPullRequest,
  IconPalette,
  IconPlugConnected,
  IconPlus,
  IconRefresh,
  IconSend,
  IconShieldCheck,
  IconSparkles,
  IconTerminal2,
} from "@tabler/icons-react";
import {
  AgentAvatarStack,
  AgentConcentricSpinner,
  AgentHeatProgress,
  AgentMark,
  Button,
  DeclarativeSurfaceRenderer,
  EmptyState,
  HairlineRow,
  IconButton,
  InlineConfirmAction,
  Menu,
  OpenWithMenu,
  Segmented,
  SplitPane,
  TreeChevron,
  toast,
  type TaskAgentChip,
} from "@ui/kit";
import {
  getProjectBridge,
  type ActionBoardSnapshot,
  type DerivedWorktreeSeat,
  type MeshSnapshot,
  type ProjectEntry,
  type ProjectTab,
  type ResolvedCustomView,
  type ReviewProfile,
  type ReviewSession,
  type WorkspaceItem,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";
import { AgentSurfaceSlot, filterWorkspaceItems } from "./agent-surface-slot";
import { ContextHealthStrip } from "./context-health-strip";
import {
  BUILD_CUSTOM_VIEW_PROMPT,
  CustomViewIcon,
  CustomViewPanel,
} from "./custom-view-panel";
import { HandoffBundleSheet, SessionBloatSheet } from "./handoff-drawer";
import { LessonsPanel } from "./lessons-panel";
import { ExperienceComparePanel } from "./experience-compare-panel";
import { PerfAutopsyPanel } from "./perf-autopsy-panel";
import type { TimelineSheetTarget } from "./timeline-sheet";
import type { GitSubView } from "./git-tab";

type FleetFilter = "all" | "attention" | "active" | "collab";
type ItemFilter = "all" | "decision" | "plan_todo" | "finding" | "consensus";
type HubSelection =
  | { kind: "overview" }
  | { kind: "seat"; key: string }
  | { kind: "view"; id: string }
  | { kind: "compare" }
  | { kind: "perf" }
  | { kind: "lessons" };

const TERMINAL_AGENTS = [
  { id: "claude", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "opencode", label: "OpenCode" },
  { id: "gemini", label: "Gemini CLI" },
  { id: "qoder", label: "Qoder" },
  { id: "qwen", label: "Qwen Code" },
];

function isCancellableReview(status: ReviewSession["status"]): boolean {
  return (
    status === "waiting_for_agent" ||
    status === "open" ||
    status === "in_progress" ||
    status === "awaiting_fix" ||
    status === "awaiting_reverify" ||
    status === "escalated"
  );
}

function seatKey(seat: DerivedWorktreeSeat): string {
  return `${seat.projectId}:${seat.worktreeId}`;
}

function seatTone(seat: DerivedWorktreeSeat): "err" | "warn" | "ok" | "work" | "idle" {
  if (seat.status === "idle") return "idle";
  if (seat.status === "needs_you") return "err";
  if (seat.status === "in_review") return "warn";
  if (seat.status === "ready" || seat.status === "merged_cleanup") return "ok";
  return "work";
}

function seatProgress(seat: DerivedWorktreeSeat): number {
  if (seat.status === "ready" || seat.status === "merged_cleanup") return 100;
  if (seat.status === "in_review") return 78;
  if (seat.status === "needs_you") {
    if (seat.prNumber) return 62;
    return seat.dirtyCount > 0 ? 48 : 34;
  }
  if (seat.status === "working") {
    return seat.dirtyCount > 0 ? Math.min(72, 28 + Math.min(seat.dirtyCount, 10) * 4) : 22;
  }
  return 0;
}

function seatAgents(seat: DerivedWorktreeSeat): TaskAgentChip[] {
  const ids = seat.activeAgents?.length
    ? seat.activeAgents
    : seat.primaryAgent
      ? [seat.primaryAgent]
      : [];
  return [...new Set(ids)].map(id => ({
    id,
    agent: id,
    label: id.charAt(0).toUpperCase() + id.slice(1),
  }));
}

function compactTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "";
  if (value >= 1e9) return `${(value / 1e9).toFixed(2)}B`;
  if (value >= 1e6) return `${(value / 1e6).toFixed(1)}M`;
  if (value >= 1e3) return `${(value / 1e3).toFixed(1)}K`;
  return String(Math.round(value));
}

function seatStages(seat: DerivedWorktreeSeat) {
  const isNeedsYou = seat.status === "needs_you";
  const isReview = seat.status === "in_review";
  const isReady = seat.status === "ready" || seat.status === "merged_cleanup";
  const isWorking = seat.status === "working";
  const isIdle = seat.status === "idle";
  return [
    {
      id: "wt",
      label: seat.isMain ? "主工作树" : "隔离工作树",
      detail: seat.branch || seat.worktreeName,
      state: "done" as const,
    },
    {
      id: "edit",
      label: "工作区改动",
      detail: seat.dirtyCount > 0 ? `${seat.dirtyCount} 处未提交` : isIdle ? "工作区干净" : "已提交",
      state: isWorking ? ("active" as const) : isIdle ? ("idle" as const) : ("done" as const),
    },
    {
      id: "gate",
      label: "门禁与冲突",
      detail:
        seat.conflictCount > 0
          ? `${seat.conflictCount} 处冲突`
          : seat.governanceTripped
            ? "连续失败熔断"
            : isNeedsYou
              ? seat.statusLabel
              : "通过",
      state: isNeedsYou
        ? ("error" as const)
        : isReview || isReady
          ? ("done" as const)
          : ("idle" as const),
    },
    {
      id: "pr",
      label: "评审与合并",
      detail: seat.prNumber ? `PR #${seat.prNumber}` : isReady ? "可合并" : "待提交",
      state: isReady ? ("done" as const) : isReview ? ("active" as const) : ("idle" as const),
    },
  ];
}

export function AgentBoard({
  project,
  projects,
  openCompareSeq = 0,
  meshSnapshot,
  meshLoading,
  boardSnapshot,
  boardLoading,
  query,
  onRefreshMesh,
  onOpenConnect,
  onOpenLibrary,
  onOpenStylePanel,
  onOpenSeat,
  onOpenSeatTab,
  onOpenTimeline,
  onCopySeatHandoff,
  onOpenCreateWorktree,
  onStartReview,
  onInspectReview,
  onNavigateStorage,
  onNavigateGovernance,
  onNavigatePage,
  onRunGovernanceTier,
  onOpenFile,
  onOpenFolder,
  onOpenUrl,
}: {
  project: ProjectEntry | null;
  projects: ProjectEntry[];
  openCompareSeq?: number;
  meshSnapshot: MeshSnapshot | null;
  meshLoading: boolean;
  boardSnapshot: ActionBoardSnapshot | null;
  boardLoading: boolean;
  query: string;
  onRefreshMesh: () => Promise<void> | void;
  onOpenConnect: () => void;
  onOpenLibrary: () => void;
  onOpenStylePanel: () => void;
  onOpenSeat: (seat: DerivedWorktreeSeat) => void;
  onOpenSeatTab?: (seat: DerivedWorktreeSeat, tab: ProjectTab, gitSubView?: GitSubView) => void;
  onOpenTimeline: (target: TimelineSheetTarget) => void;
  onCopySeatHandoff: (seat: DerivedWorktreeSeat) => void;
  onOpenCreateWorktree?: () => void;
  onStartReview?: (projectId: string, profile: ReviewProfile) => void;
  onInspectReview?: (session: ReviewSession) => void;
  onNavigateStorage: () => void;
  onNavigateGovernance: () => void;
  onNavigatePage?: (page: string) => void;
  onRunGovernanceTier?: (tier: "quick" | "pre_commit" | "full") => void;
  onOpenFile?: (
    projectId: string,
    worktreeId: string | null,
    appId: string,
    relPath: string,
    line?: number | null,
  ) => void;
  onOpenFolder?: (projectId: string, worktreeId: string | null) => void;
  onOpenUrl?: (url: string) => void;
}) {
  const bridge = getProjectBridge();
  const [fleetFilter, setFleetFilter] = useState<FleetFilter>("all");
  const [itemFilter, setItemFilter] = useState<ItemFilter>("all");
  const [showClosed, setShowClosed] = useState(false);
  const [showIdle, setShowIdle] = useState(false);
  const [selection, setSelection] = useState<HubSelection>(() =>
    openCompareSeq > 0 ? { kind: "compare" } : { kind: "overview" },
  );
  useEffect(() => {
    if (openCompareSeq > 0) {
      setSelection({ kind: "compare" });
    }
  }, [openCompareSeq]);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [launchingAgent, setLaunchingAgent] = useState<string | null>(null);
  const [importingTplId, setImportingTplId] = useState<string | null>(null);
  const [activityOpen, setActivityOpen] = useState(false);
  const [bloatSessionKey, setBloatSessionKey] = useState<string | null>(null);
  const [handoffTarget, setHandoffTarget] = useState<{
    projectId: string | null;
    projectName?: string | null;
    worktreeId?: string | null;
    sessionKey?: string | null;
    sessionTitle?: string | null;
  } | null>(null);

  const activeProject = project ?? projects[0] ?? null;
  const agents = meshSnapshot?.agents ?? [];
  const connectedAgents = useMemo(
    () =>
      agents.filter(
        a => a.mcpConnected && a.health !== "stale_path" && a.health !== "shadow_config",
      ),
    [agents],
  );
  const repairCount = useMemo(
    () => agents.filter(a => a.health === "stale_path" || a.health === "shadow_config").length,
    [agents],
  );
  const connectedChips: TaskAgentChip[] = useMemo(
    () => connectedAgents.map(a => ({ id: a.agent, agent: a.agent, label: a.label })),
    [connectedAgents],
  );

  const needle = query.trim().toLowerCase();

  const matchSeat = (s: DerivedWorktreeSeat) =>
    !needle ||
    s.projectName.toLowerCase().includes(needle) ||
    (s.branch ?? "").toLowerCase().includes(needle) ||
    (s.taskTitle ?? "").toLowerCase().includes(needle) ||
    s.worktreeName.toLowerCase().includes(needle) ||
    s.statusLabel.toLowerCase().includes(needle) ||
    (s.prNumber ? String(s.prNumber).includes(needle) : false);

  const needsYouSeats = useMemo(
    () => (boardSnapshot?.lanes.needsYou ?? []).filter(matchSeat),
    [boardSnapshot?.lanes.needsYou, needle],
  );
  const workingSeats = useMemo(
    () => (boardSnapshot?.lanes.working ?? []).filter(matchSeat),
    [boardSnapshot?.lanes.working, needle],
  );
  const inReviewSeats = useMemo(
    () => (boardSnapshot?.lanes.inReview ?? []).filter(matchSeat),
    [boardSnapshot?.lanes.inReview, needle],
  );
  const readySeats = useMemo(
    () => (boardSnapshot?.lanes.ready ?? []).filter(matchSeat),
    [boardSnapshot?.lanes.ready, needle],
  );
  const idleSeats = useMemo(
    () => (boardSnapshot?.idleSeats ?? []).filter(matchSeat),
    [boardSnapshot?.idleSeats, needle],
  );

  const activeFleetSeats = useMemo(
    () => [...workingSeats, ...inReviewSeats, ...readySeats],
    [workingSeats, inReviewSeats, readySeats],
  );
  const allSeats = useMemo(
    () => [...needsYouSeats, ...activeFleetSeats, ...idleSeats],
    [needsYouSeats, activeFleetSeats, idleSeats],
  );

  const workspaceItems: WorkspaceItem[] = useMemo(() => {
    const raw = meshSnapshot?.workspaceItems ?? [];
    if (!needle) return raw;
    return raw.filter(
      it =>
        it.title.toLowerCase().includes(needle) ||
        (it.summary ?? "").toLowerCase().includes(needle) ||
        (it.projectName ?? "").toLowerCase().includes(needle) ||
        it.sourceAgent.toLowerCase().includes(needle) ||
        it.tags.some(t => t.toLowerCase().includes(needle)),
    );
  }, [meshSnapshot?.workspaceItems, needle]);

  const boardItems = useMemo(
    () =>
      filterWorkspaceItems(workspaceItems, {
        page: "projects.board",
        projectId: project?.id ?? null,
        showClosed: true,
        includeFallbackUnmounted: true,
      }),
    [workspaceItems, project?.id],
  );

  const openBoardItems = useMemo(
    () =>
      filterWorkspaceItems(workspaceItems, {
        page: "projects.board",
        projectId: project?.id ?? null,
        showClosed: false,
        includeFallbackUnmounted: true,
      }),
    [workspaceItems, project?.id],
  );

  const pendingDecisions = useMemo(
    () => openBoardItems.filter(i => i.kind === "decision" && i.status === "pending_human"),
    [openBoardItems],
  );

  const activeReviews: ReviewSession[] = useMemo(
    () =>
      (meshSnapshot?.sessions ?? []).filter(s => {
        if (project && s.projectId !== project.id) return false;
        return isCancellableReview(s.status);
      }),
    [meshSnapshot?.sessions, project],
  );

  const visibleBoardItems = useMemo(
    () =>
      filterWorkspaceItems(workspaceItems, {
        page: "projects.board",
        projectId: project?.id ?? null,
        filterKind: itemFilter,
        showClosed,
        includeFallbackUnmounted: true,
      }),
    [workspaceItems, project?.id, itemFilter, showClosed],
  );

  const activities = useMemo(() => {
    const raw = meshSnapshot?.activities ?? [];
    if (!project?.id) return raw;
    return raw.filter(a => !a.projectId || a.projectId === project.id);
  }, [meshSnapshot?.activities, project?.id]);

  const selectedSeat: DerivedWorktreeSeat | null = useMemo(() => {
    if (selection.kind !== "seat") return null;
    return allSeats.find(s => seatKey(s) === selection.key) ?? null;
  }, [selection, allSeats]);

  const customViews: ResolvedCustomView[] = useMemo(() => {
    const raw = meshSnapshot?.customViews ?? [];
    if (!needle) return raw;
    return raw.filter(
      item =>
        item.view.title.toLowerCase().includes(needle) ||
        (item.view.description ?? "").toLowerCase().includes(needle) ||
        item.view.sourceAgent.toLowerCase().includes(needle),
    );
  }, [meshSnapshot?.customViews, needle]);

  const projectViewTemplates = useMemo(
    () => meshSnapshot?.projectViewTemplates ?? [],
    [meshSnapshot?.projectViewTemplates],
  );

  const selectedCustomView: ResolvedCustomView | null = useMemo(() => {
    if (selection.kind !== "view") return null;
    return customViews.find(v => v.view.id === selection.id) ?? null;
  }, [selection, customViews]);

  const lessons = useMemo(() => meshSnapshot?.lessons ?? [], [meshSnapshot?.lessons]);
  const compareSessions = useMemo(
    () => meshSnapshot?.compareSessions ?? [],
    [meshSnapshot?.compareSessions],
  );
  const visualGatePolicy = meshSnapshot?.visualGatePolicy ?? null;
  const visualGateRules = useMemo(
    () => meshSnapshot?.visualGateRules ?? [],
    [meshSnapshot?.visualGateRules],
  );
  const perfRuns = useMemo(() => meshSnapshot?.perfRuns ?? [], [meshSnapshot?.perfRuns]);
  const perfEvidenceCards = useMemo(
    () => meshSnapshot?.perfEvidenceCards ?? [],
    [meshSnapshot?.perfEvidenceCards],
  );
  const scopedPerfCards = useMemo(
    () =>
      activeProject
        ? perfEvidenceCards.filter(c => c.projectId === activeProject.id)
        : perfEvidenceCards,
    [perfEvidenceCards, activeProject],
  );
  const regressedPerfCount = useMemo(
    () => scopedPerfCards.filter(c => c.verdict === "regressed").length,
    [scopedPerfCards],
  );
  const contextHealth = meshSnapshot?.contextHealth ?? null;

  const handleImportTemplate = async (templateId: string) => {
    if (!bridge?.meshViewImportTemplate || !activeProject) return;
    setImportingTplId(templateId);
    try {
      const res = await bridge.meshViewImportTemplate(activeProject.id, templateId);
      if (res.ok) {
        toast.show(`已导入工作面「${res.resolved.view.title}」`);
        setSelection({ kind: "view", id: res.resolved.view.id });
        await onRefreshMesh();
      } else {
        toast.show("导入模板失败，请检查 .helm/views.json", { tone: "warn" });
      }
    } finally {
      setImportingTplId(null);
    }
  };

  const selectedSeatReviews = useMemo(() => {
    if (!selectedSeat) return [];
    return (meshSnapshot?.sessions ?? []).filter(
      s => s.projectId === selectedSeat.projectId && isCancellableReview(s.status),
    );
  }, [meshSnapshot?.sessions, selectedSeat]);

  const selectedSeatItems = useMemo(() => {
    if (!selectedSeat) return [];
    return workspaceItems.filter(it => it.projectId === selectedSeat.projectId);
  }, [workspaceItems, selectedSeat]);

  const selectedSeatActivities = useMemo(() => {
    if (!selectedSeat) return [];
    return (meshSnapshot?.activities ?? []).filter(
      a => !a.projectId || a.projectId === selectedSeat.projectId,
    );
  }, [meshSnapshot?.activities, selectedSeat]);

  const escalatedReviews = useMemo(
    () => activeReviews.filter(r => r.status === "escalated"),
    [activeReviews],
  );
  const nonEscalatedReviews = useMemo(
    () => activeReviews.filter(r => r.status !== "escalated"),
    [activeReviews],
  );
  const nonPendingBoardItems = useMemo(
    () => openBoardItems.filter(i => !(i.kind === "decision" && i.status === "pending_human")),
    [openBoardItems],
  );

  const totalAttentionCount =
    needsYouSeats.length + pendingDecisions.length + escalatedReviews.length;

  const collabReviewRows = useMemo(
    () => (fleetFilter === "collab" ? activeReviews : nonEscalatedReviews).slice(0, 5),
    [fleetFilter, activeReviews, nonEscalatedReviews],
  );
  const collabItemRows = useMemo(
    () => (fleetFilter === "collab" ? openBoardItems : nonPendingBoardItems).slice(0, 8),
    [fleetFilter, openBoardItems, nonPendingBoardItems],
  );
  const collabGroupCount = collabReviewRows.length + collabItemRows.length;

  const handleCancelReview = async (session: ReviewSession) => {
    if (!bridge?.meshCancelReview) return;
    setCancellingId(session.sessionId);
    try {
      const res = await bridge.meshCancelReview(session.projectId, session.sessionId, "已取消");
      if (res.ok) {
        toast.show(`已取消「${session.title}」`);
        await onRefreshMesh();
      } else {
        toast.show("取消审查失败，请重试", { tone: "warn" });
      }
    } catch {
      toast.show("取消审查失败，请重试", { tone: "warn" });
    } finally {
      setCancellingId(null);
    }
  };

  const handleLaunchTerminal = async (seat: DerivedWorktreeSeat, agentId: string) => {
    if (!bridge?.meshLaunchAgentTerminal) {
      toast.show("当前环境暂不支持启动外部终端", { tone: "warn" });
      return;
    }
    setLaunchingAgent(agentId);
    try {
      const res = await bridge.meshLaunchAgentTerminal(seat.projectId, agentId, {
        worktreeId: seat.worktreeId,
      });
      if (res.ok) {
        toast.show(res.message || `已在 ${seat.branch || seat.worktreeName} 启动 ${agentId}`);
      } else {
        toast.show("启动终端失败，请确认该 CLI 已加入 PATH", { tone: "warn" });
      }
    } catch {
      toast.show("启动终端失败，请确认该 CLI 已加入 PATH", { tone: "warn" });
    } finally {
      setLaunchingAgent(null);
    }
  };

  const openSeatTarget = (seat: DerivedWorktreeSeat, tab: ProjectTab, gitSubView?: GitSubView) => {
    if (onOpenSeatTab) {
      onOpenSeatTab(seat, tab, gitSubView);
    } else {
      onOpenSeat(seat);
    }
  };

  const renderSeatRailRow = (seat: DerivedWorktreeSeat) => {
    const key = seatKey(seat);
    const active = selectedSeat ? seatKey(selectedSeat) === key : false;
    const tone = seatTone(seat);
    const title = seat.taskTitle || seat.branch || seat.worktreeName;
    const chips = seatAgents(seat);
    const progress = seatProgress(seat);
    const costText = seat.estimatedCostUsd > 0 ? `$${seat.estimatedCostUsd.toFixed(2)}` : "";
    const isWorking = seat.status === "working" || seat.status === "in_review";

    return (
      <button
        key={key}
        type="button"
        className="pj-hub-seat-row"
        data-active={active ? "true" : undefined}
        data-board-card={key}
        onClick={() => setSelection({ kind: "seat", key })}
      >
        <div className="flex min-w-0 items-center justify-between gap-2">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            {isWorking ? (
              <AgentConcentricSpinner size={12} tone="accent" />
            ) : (
              <span className="pj-seat-dot" data-tone={tone} aria-hidden="true" />
            )}
            <span className="truncate text-caption font-semibold text-foreground">{title}</span>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {seat.prNumber ? (
              <span className="pj-pill pj-pill-neutral tabular-nums">{`#${seat.prNumber}`}</span>
            ) : null}
            {costText ? (
              <span className="text-micro text-muted-foreground tabular-nums">{costText}</span>
            ) : null}
          </div>
        </div>

        <div className="mt-1 flex min-w-0 items-center justify-between gap-2">
          <span className="min-w-0 flex-1 truncate text-micro text-muted-foreground">
            {`${seat.projectName}${seat.branch && seat.branch !== title ? ` · ${seat.branch}` : ""}`}
            {seat.dirtyCount > 0 ? ` · ${seat.dirtyCount} 改` : ""}
          </span>
          <div className="flex shrink-0 items-center gap-1.5">
            {tone === "err" ? (
              <span className="text-micro font-medium text-destructive">{seat.statusLabel}</span>
            ) : tone === "warn" ? (
              <span className="text-micro font-medium pj-tone-warn">{seat.statusLabel}</span>
            ) : tone === "ok" && seat.cleanupReady ? (
              <span className="text-micro font-medium pj-tone-ok">{"可清理"}</span>
            ) : null}
            {chips.length > 0 ? <AgentAvatarStack items={chips} size={16} max={3} /> : null}
          </div>
        </div>

        {progress > 0 ? (
          <div className="mt-1.5">
            <AgentHeatProgress percent={progress} showPercent={false} />
          </div>
        ) : null}
      </button>
    );
  };

  const showAttentionGroup =
    (fleetFilter === "all" || fleetFilter === "attention") && totalAttentionCount > 0;
  const showActiveGroup =
    (fleetFilter === "all" || fleetFilter === "active") && activeFleetSeats.length > 0;
  const showCollabGroup =
    (fleetFilter === "all" || fleetFilter === "collab") && collabGroupCount > 0;

  return (
    <div className="pj-hub-shell" data-agent-board>
      <SplitPane
        direction="horizontal"
        initialSize={332}
        minFirst={276}
        minSecond={460}
        storageKey="qd.projects.hub.v2"
        ariaLabel="调整 Agent 介入中枢队列与工作台宽度"
        first={
          <aside className="pj-hub-rail" aria-label="Agent 介入队列与工作树" data-hub-rail>
            {/* Compact Hub Connection Pulse */}
            <div className="pj-hub-rail-head">
              <div className="flex min-w-0 items-center gap-2">
                <span
                  className="pj-status-dot"
                  data-tone={connectedAgents.length > 0 && repairCount === 0 ? "ok" : "warn"}
                  aria-hidden="true"
                />
                <span className="truncate text-caption font-semibold text-foreground tabular-nums">
                  {repairCount > 0
                    ? `${repairCount} 个连接待修复`
                    : connectedAgents.length > 0
                      ? `已接通 ${connectedAgents.length} 个 Agent`
                      : "未连接外部 Agent"}
                </span>
                {connectedChips.length > 0 ? (
                  <button
                    type="button"
                    className="kit-avatar-trigger"
                    onClick={onOpenConnect}
                    aria-label="管理 Agent 连接"
                    title="管理 Agent 连接"
                  >
                    <AgentAvatarStack items={connectedChips} size={18} max={4} />
                  </button>
                ) : null}
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <Button
                  variant={connectedAgents.length === 0 || repairCount > 0 ? "primary" : "secondary"}
                  size="compact"
                  leadingIcon={IconPlugConnected}
                  onClick={onOpenConnect}
                >
                  {repairCount > 0 ? "修复" : connectedAgents.length === 0 ? "连接" : "连接管理"}
                </Button>
                <IconButton
                  icon={IconBook}
                  size="compact"
                  label="规范剧本与界面风格"
                  onClick={onOpenLibrary}
                />
              </div>
            </div>

            {/* Filter Segmented */}
            <div className="pj-hub-rail-filter">
              <Segmented
                size="compact"
                fullWidth
                value={fleetFilter}
                onChange={v => setFleetFilter(v as FleetFilter)}
                aria-label="筛选中枢队列"
                items={[
                  { value: "all", label: "全部" },
                  {
                    value: "attention",
                    label: "需介入",
                    count: totalAttentionCount > 0 ? totalAttentionCount : undefined,
                    countTone: totalAttentionCount > 0 ? "danger" : undefined,
                  },
                  {
                    value: "active",
                    label: "活跃",
                    count: activeFleetSeats.length > 0 ? activeFleetSeats.length : undefined,
                  },
                  {
                    value: "collab",
                    label: "协同",
                    count: openBoardItems.length > 0 ? openBoardItems.length : undefined,
                  },
                ]}
              />
            </div>

            {/* Unified Orca Fleet & Attention Queue */}
            <div className="pj-hub-rail-scroll">
              {/* Overview Entry */}
              <button
                type="button"
                className="pj-hub-overview-row"
                data-active={selection.kind === "overview" ? "true" : undefined}
                aria-current={selection.kind === "overview" ? "page" : undefined}
                onClick={() => setSelection({ kind: "overview" })}
              >
                <IconSparkles size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-left text-caption font-medium text-foreground">
                  {project ? `${project.name} · 协同总览` : "全局协同总览"}
                </span>
                <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                  {openBoardItems.length > 0
                    ? `${openBoardItems.length} 项`
                    : `${needsYouSeats.length + activeFleetSeats.length} 席`}
                </span>
              </button>

              {/* Experience Compare Studio Entry */}
              <button
                type="button"
                className="pj-hub-overview-row"
                data-active={selection.kind === "compare" ? "true" : undefined}
                aria-current={selection.kind === "compare" ? "page" : undefined}
                data-hub-compare-entry
                onClick={() => setSelection({ kind: "compare" })}
              >
                <IconEyeCheck size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-left text-caption font-medium text-foreground">
                  {"体验对比台"}
                </span>
                <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                  {visualGatePolicy?.mode === "blocking" ? "硬门禁" : `${compareSessions.length} 组`}
                </span>
              </button>

              {/* Performance Autopsy Studio Entry */}
              <button
                type="button"
                className="pj-hub-overview-row"
                data-active={selection.kind === "perf" ? "true" : undefined}
                aria-current={selection.kind === "perf" ? "page" : undefined}
                data-hub-perf-entry
                onClick={() => setSelection({ kind: "perf" })}
              >
                <IconActivity size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-left text-caption font-medium text-foreground">
                  {"性能验尸台"}
                </span>
                <span
                  className={`shrink-0 text-micro tabular-nums ${
                    regressedPerfCount > 0 ? "font-medium text-destructive" : "text-muted-foreground"
                  }`}
                >
                  {regressedPerfCount > 0 ? `${regressedPerfCount} 处回退` : `${scopedPerfCards.length} 组`}
                </span>
              </button>

              {/* Project Lessons / Pitfalls Entry */}
              <button
                type="button"
                className="pj-hub-overview-row"
                data-active={selection.kind === "lessons" ? "true" : undefined}
                aria-current={selection.kind === "lessons" ? "page" : undefined}
                data-hub-lessons-entry
                onClick={() => setSelection({ kind: "lessons" })}
              >
                <IconBook size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-left text-caption font-medium text-foreground">
                  {"项目错题本"}
                </span>
                <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                  {`${lessons.length} 条`}
                </span>
              </button>

              {/* Group 1: Attention / Needs Intervention */}
              {showAttentionGroup ? (
                <section className="pj-hub-group" aria-label="需要你介入" data-hub-group="attention">
                  <div className="pj-hub-group-head">
                    <span className="pj-hub-group-title">{"需要你介入"}</span>
                    <span className="text-micro font-medium text-destructive tabular-nums">
                      {totalAttentionCount}
                    </span>
                  </div>
                  <div className="flex flex-col">
                    {pendingDecisions.map(dec => (
                      <button
                        key={dec.id}
                        type="button"
                        className="pj-hub-seat-row"
                        data-active={!selectedSeat && itemFilter === "decision" ? "true" : undefined}
                        onClick={() => {
                          setSelection({ kind: "overview" });
                          setItemFilter("decision");
                        }}
                      >
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="flex min-w-0 flex-1 items-center gap-2">
                            <span className="pj-seat-dot" data-tone="warn" aria-hidden="true" />
                            <span className="truncate text-caption font-semibold text-foreground">{dec.title}</span>
                          </span>
                          <span className="pj-pill pj-pill-warn shrink-0">{"待拍板"}</span>
                        </div>
                        <div className="mt-1 flex items-center justify-between gap-2 text-micro text-muted-foreground">
                          <span className="inline-flex min-w-0 items-center gap-1.5 truncate">
                            <AgentMark agent={dec.sourceAgent} variant="icon" size={14} />
                            <span className="truncate">{dec.projectName || dec.sourceAgent}</span>
                          </span>
                          <span className="shrink-0 tabular-nums">{formatRunWhen(dec.updatedAt)}</span>
                        </div>
                      </button>
                    ))}
                    {escalatedReviews.map(rev => (
                      <button
                        key={rev.sessionId}
                        type="button"
                        className="pj-hub-seat-row"
                        onClick={() => {
                          if (onInspectReview) onInspectReview(rev);
                          else onNavigateGovernance();
                        }}
                      >
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="flex min-w-0 flex-1 items-center gap-2">
                            <span className="pj-seat-dot" data-tone="err" aria-hidden="true" />
                            <span className="truncate text-caption font-semibold text-foreground">{rev.title}</span>
                          </span>
                          <span className="pj-pill pj-pill-error shrink-0">{"审查升级"}</span>
                        </div>
                        <div className="mt-1 flex items-center justify-between gap-2 text-micro text-muted-foreground">
                          <span className="truncate">{rev.projectName}</span>
                          <span className="shrink-0 tabular-nums">{`R${rev.currentRound}/${rev.maxRounds}`}</span>
                        </div>
                      </button>
                    ))}
                    {needsYouSeats.map(renderSeatRailRow)}
                  </div>
                </section>
              ) : null}

              {/* Group 2: Active Worktree Fleet */}
              {showActiveGroup ? (
                <section className="pj-hub-group" aria-label="活跃工作树" data-hub-group="active">
                  <div className="pj-hub-group-head">
                    <span className="pj-hub-group-title">{"活跃工作树"}</span>
                    <span className="text-micro text-muted-foreground tabular-nums">{activeFleetSeats.length}</span>
                  </div>
                  <div className="flex flex-col">{activeFleetSeats.map(renderSeatRailRow)}</div>
                </section>
              ) : null}

              {/* Group 3: Agent Collab & Active Reviews quick jump */}
              {showCollabGroup ? (
                <section className="pj-hub-group" aria-label="协同任务与审查" data-hub-group="collab">
                  <div className="pj-hub-group-head">
                    <span className="pj-hub-group-title">{"协同与审查"}</span>
                    <span className="text-micro text-muted-foreground tabular-nums">
                      {collabGroupCount}
                    </span>
                  </div>
                  <div className="flex flex-col">
                    {collabReviewRows.map(rev => (
                      <button
                        key={rev.sessionId}
                        type="button"
                        className="pj-hub-seat-row"
                        onClick={() => {
                          if (onInspectReview) onInspectReview(rev);
                          else onNavigateGovernance();
                        }}
                      >
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="flex min-w-0 flex-1 items-center gap-2">
                            <IconShieldCheck size={13} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                            <span className="truncate text-caption font-medium text-foreground">{rev.title}</span>
                          </span>
                          <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                            {`R${rev.currentRound}/${rev.maxRounds}`}
                          </span>
                        </div>
                        <div className="mt-0.5 flex items-center justify-between gap-2 text-micro text-muted-foreground">
                          <span className="truncate">{rev.projectName}</span>
                          <span className="shrink-0">
                            {rev.status === "escalated"
                              ? "需决定"
                              : rev.status === "waiting_for_agent" || rev.status === "open"
                                ? "待接单"
                                : "进行中"}
                          </span>
                        </div>
                      </button>
                    ))}
                    {collabItemRows.map(it => (
                      <button
                        key={it.id}
                        type="button"
                        className="pj-hub-seat-row"
                        onClick={() => {
                          setSelection({ kind: "overview" });
                          setItemFilter(
                            it.kind === "decision"
                              ? "decision"
                              : it.kind === "plan" || it.kind === "todo"
                                ? "plan_todo"
                                : it.kind === "finding"
                                  ? "finding"
                                  : it.kind === "consensus"
                                    ? "consensus"
                                    : "all",
                          );
                        }}
                      >
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="truncate text-caption font-medium text-foreground">{it.title}</span>
                          <span className="shrink-0 text-micro text-muted-foreground">
                            {it.kind === "decision"
                              ? "待拍板"
                              : it.kind === "plan"
                                ? "计划"
                                : it.kind === "todo"
                                  ? "待办"
                                  : it.kind === "finding"
                                    ? "发现"
                                    : it.kind === "consensus"
                                      ? "风格"
                                      : "模块"}
                          </span>
                        </div>
                        <div className="mt-0.5 flex items-center justify-between gap-2 text-micro text-muted-foreground">
                          <span className="inline-flex min-w-0 items-center gap-1 truncate">
                            <AgentMark agent={it.sourceAgent} variant="icon" size={14} />
                            <span className="truncate">{it.projectName || it.sourceAgent}</span>
                          </span>
                          <span className="shrink-0 tabular-nums">{formatRunWhen(it.updatedAt)}</span>
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Empty state when filter returns nothing */}
              {!showAttentionGroup && !showActiveGroup && !showCollabGroup && !boardLoading ? (
                <div className="px-3 py-6 text-center text-micro text-muted-foreground">
                  {needle ? "没有匹配当前关键词的席位或事项。" : "当前筛选下暂无活跃项。"}
                </div>
              ) : null}

              {/* Group 4: Custom Views (only rendered when views or project templates exist) */}
              {customViews.length > 0 || projectViewTemplates.length > 0 ? (
                <section className="pj-hub-group" aria-label="自定义工作面" data-hub-group="views">
                  <div className="pj-hub-group-head">
                    <span className="pj-hub-group-title">{"自定义工作面"}</span>
                    <span className="text-micro text-muted-foreground tabular-nums">
                      {customViews.length}
                    </span>
                  </div>
                  <div className="flex flex-col">
                    {customViews.map(cv => {
                      const active = selectedCustomView?.view.id === cv.view.id;
                      return (
                        <button
                          key={cv.view.id}
                          type="button"
                          className="pj-hub-seat-row"
                          data-active={active ? "true" : undefined}
                          data-hub-view-item={cv.view.id}
                          onClick={() => setSelection({ kind: "view", id: cv.view.id })}
                        >
                          <div className="flex min-w-0 items-center justify-between gap-2">
                            <span className="flex min-w-0 flex-1 items-center gap-2">
                              <CustomViewIcon icon={cv.view.icon} size={13} />
                              <span className="truncate text-caption font-medium text-foreground">
                                {cv.view.title}
                              </span>
                            </span>
                            {cv.view.pendingConfirm ? (
                              <span className="pj-pill pj-pill-warn shrink-0">{"待确认"}</span>
                            ) : cv.view.pinned ? (
                              <span className="shrink-0 text-micro text-muted-foreground">{"钉住"}</span>
                            ) : null}
                          </div>
                          <div className="mt-0.5 flex items-center justify-between gap-2 text-micro text-muted-foreground">
                            <span className="inline-flex min-w-0 items-center gap-1 truncate">
                              <AgentMark agent={cv.view.sourceAgent} variant="icon" size={14} />
                              <span className="truncate">{cv.view.sourceAgent}</span>
                            </span>
                            <span className="shrink-0 tabular-nums">
                              {formatRunWhen(cv.resolvedAt)}
                            </span>
                          </div>
                        </button>
                      );
                    })}
                    {projectViewTemplates.map(tpl => (
                      <div key={tpl.id} className="pj-hub-seat-row" data-hub-view-template={tpl.id}>
                        <div className="flex min-w-0 items-center justify-between gap-2">
                          <span className="flex min-w-0 flex-1 items-center gap-2">
                            <CustomViewIcon icon={tpl.icon} size={13} />
                            <span className="truncate text-caption font-medium text-foreground">
                              {tpl.title}
                            </span>
                          </span>
                          <Button
                            variant="secondary"
                            size="compact"
                            loading={importingTplId === tpl.id}
                            onClick={() => void handleImportTemplate(tpl.id)}
                          >
                            {"导入"}
                          </Button>
                        </div>
                        <div className="mt-0.5 text-micro text-muted-foreground">
                          {"项目模板 .helm/views.json（未启用）"}
                        </div>
                      </div>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Collapsible Idle Worktrees (Orca clean repos drawer) */}
              {idleSeats.length > 0 ? (
                <div className="pj-hub-idle-section">
                  <button
                    type="button"
                    className="pj-hub-idle-toggle"
                    aria-expanded={showIdle}
                    onClick={() => setShowIdle(v => !v)}
                  >
                    <TreeChevron open={showIdle} />
                    <span className="min-w-0 flex-1 truncate text-left tabular-nums">
                      {`空闲工作树 (${idleSeats.length})`}
                    </span>
                  </button>
                  {showIdle ? (
                    <div className="flex flex-col">{idleSeats.map(renderSeatRailRow)}</div>
                  ) : null}
                </div>
              ) : null}
            </div>
          </aside>
        }
        second={
          <section className="pj-hub-main" aria-label="Agent 深度介入工作台" data-hub-inspector>
            {selection.kind === "compare" ? (
              <ExperienceComparePanel
                projectId={activeProject?.id ?? null}
                projectName={activeProject?.name ?? null}
                compareSessions={compareSessions}
                workspaceItems={workspaceItems}
                visualGatePolicy={visualGatePolicy}
                visualGateRules={visualGateRules}
                onChanged={onRefreshMesh}
                onOpenPerfAutopsy={() => setSelection({ kind: "perf" })}
              />
            ) : selection.kind === "perf" ? (
              <PerfAutopsyPanel
                projectId={activeProject?.id ?? null}
                projectName={activeProject?.name ?? null}
                perfRuns={perfRuns}
                perfEvidenceCards={perfEvidenceCards}
                onChanged={onRefreshMesh}
                onOpenCompare={() => setSelection({ kind: "compare" })}
              />
            ) : selection.kind === "lessons" ? (
              <LessonsPanel
                lessons={lessons}
                projectId={activeProject?.id ?? null}
                projectName={activeProject?.name ?? null}
                onChanged={onRefreshMesh}
              />
            ) : selectedCustomView ? (
              <CustomViewPanel
                key={selectedCustomView.view.id}
                item={selectedCustomView}
                projectId={activeProject?.id ?? null}
                onChanged={onRefreshMesh}
                onDeleted={() => setSelection({ kind: "overview" })}
                onOpenFile={
                  onOpenFile
                    ? (pid, relPath, line) => onOpenFile(pid, null, "system", relPath, line)
                    : undefined
                }
                onNavigatePage={target => {
                  if (onNavigatePage) onNavigatePage(target);
                  else if (target === "projects.governance") onNavigateGovernance();
                  else if (target === "projects.storage") onNavigateStorage();
                }}
                onRunGovernanceTier={onRunGovernanceTier}
                onOpenStylePanel={onOpenStylePanel}
                onBuildHandoff={sessKey =>
                  setHandoffTarget({
                    projectId: activeProject?.id ?? null,
                    projectName: activeProject?.name ?? null,
                    sessionKey: sessKey ?? null,
                  })
                }
                onOpenAddLesson={() => setSelection({ kind: "lessons" })}
                onOpenAgentTerminal={agentId => {
                  const pid = selectedCustomView.view.projectId ?? activeProject?.id ?? null;
                  if (!pid || !bridge?.meshLaunchAgentTerminal) {
                    toast.show("请先选择一个项目再打开 Agent 终端", { tone: "warn" });
                    return;
                  }
                  void bridge.meshLaunchAgentTerminal(pid, agentId, {}).then(res => {
                    if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
                  });
                }}
              />
            ) : selectedSeat ? (
              /* === ORCA WORKTREE INTERVENTION CONSOLE === */
              <div className="pj-hub-inspector-inner" data-hub-seat-inspector={seatKey(selectedSeat)}>
                {/* Command Header */}
                <header className="pj-hub-seat-header">
                  <div className="flex flex-col gap-1">
                    <div className="flex min-w-0 flex-wrap items-center gap-2">
                      {selectedSeat.status === "working" || selectedSeat.status === "in_review" ? (
                        <AgentConcentricSpinner size={14} tone="accent" />
                      ) : (
                        <span className="pj-seat-dot" data-tone={seatTone(selectedSeat)} aria-hidden="true" />
                      )}
                      <h2 className="truncate text-subtitle font-semibold text-foreground">
                        {selectedSeat.taskTitle || selectedSeat.branch || selectedSeat.worktreeName}
                      </h2>
                      <span
                        className={
                          "pj-pill shrink-0 " +
                          (seatTone(selectedSeat) === "err"
                            ? "pj-pill-error"
                            : seatTone(selectedSeat) === "warn"
                              ? "pj-pill-warn"
                              : seatTone(selectedSeat) === "ok"
                                ? "pj-pill-ok"
                                : "pj-pill-neutral")
                        }
                      >
                        {selectedSeat.statusLabel}
                      </span>
                      {selectedSeat.prNumber ? (
                        <button
                          type="button"
                          className="pj-pill pj-pill-neutral shrink-0 cursor-pointer tabular-nums"
                          onClick={() => {
                            if (selectedSeat.prUrl && onOpenUrl) onOpenUrl(selectedSeat.prUrl);
                            else openSeatTarget(selectedSeat, "github");
                          }}
                        >
                          <IconGitPullRequest size={11} aria-hidden="true" />
                          <span>{`#${selectedSeat.prNumber}`}</span>
                          {selectedSeat.prUrl ? <IconExternalLink size={10} aria-hidden="true" /> : null}
                        </button>
                      ) : null}
                    </div>

                    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground">
                      <span className="font-medium text-foreground">{selectedSeat.projectName}</span>
                      <span aria-hidden="true">·</span>
                      <span className="inline-flex items-center gap-1 font-mono">
                        <IconGitBranch size={12} aria-hidden="true" />
                        <span>{selectedSeat.branch || "detached"}</span>
                      </span>
                      {selectedSeat.ahead || selectedSeat.behind ? (
                        <span className="font-mono tabular-nums">{`↑${selectedSeat.ahead} ↓${selectedSeat.behind}`}</span>
                      ) : null}
                      {selectedSeat.estimatedCostUsd > 0 ? (
                        <>
                          <span aria-hidden="true">·</span>
                          <span className="tabular-nums">{`$${selectedSeat.estimatedCostUsd.toFixed(2)}`}</span>
                        </>
                      ) : null}
                      {selectedSeat.totalTokens > 0 ? (
                        <span className="tabular-nums">{`${compactTokens(selectedSeat.totalTokens)} tok`}</span>
                      ) : null}
                    </div>
                    <div
                      className="max-w-full truncate font-mono text-micro text-muted-foreground"
                      title={selectedSeat.worktreePath}
                    >
                      {selectedSeat.worktreePath}
                    </div>
                  </div>

                  {/* Direct Intervention Action Cluster */}
                  <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                    <Menu
                      align="end"
                      trigger={
                        <Button
                          variant="primary"
                          size="compact"
                          leadingIcon={IconTerminal2}
                          loading={Boolean(launchingAgent)}
                          onClick={() => {}}
                        >
                          {"终端启 Agent"}
                        </Button>
                      }
                      items={TERMINAL_AGENTS.map(a => ({
                        label: `用 ${a.label} 打开此工作树`,
                        onSelect: () => void handleLaunchTerminal(selectedSeat, a.id),
                      }))}
                    />
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconGitCommit}
                      onClick={() => openSeatTarget(selectedSeat, "git", "changes")}
                    >
                      {selectedSeat.dirtyCount > 0 ? `看变更 (${selectedSeat.dirtyCount})` : "看变更"}
                    </Button>
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconShieldCheck}
                      onClick={() => openSeatTarget(selectedSeat, "governance")}
                    >
                      {"代码检查"}
                    </Button>
                    <Button
                      variant="ghost"
                      size="compact"
                      trailingIcon={IconArrowRight}
                      onClick={() =>
                        onOpenTimeline({
                          projectId: selectedSeat.projectId,
                          projectName: selectedSeat.projectName,
                          title: selectedSeat.taskTitle || selectedSeat.branch || selectedSeat.worktreeName,
                          worktreeId: selectedSeat.worktreeId,
                          branch: selectedSeat.branch,
                          prNumber: selectedSeat.prNumber,
                          prUrl: selectedSeat.prUrl,
                          primaryAgent: selectedSeat.primaryAgent,
                        })
                      }
                    >
                      {"时间线"}
                    </Button>
                    <IconButton
                      icon={IconSend}
                      size="compact"
                      label="生成该工作树无损交接包"
                      onClick={() =>
                        setHandoffTarget({
                          projectId: selectedSeat.projectId,
                          projectName: selectedSeat.projectName,
                          worktreeId: selectedSeat.worktreeId,
                        })
                      }
                    />
                    <IconButton
                      icon={IconCopy}
                      size="compact"
                      label="复制该工作树交接单给 Agent"
                      onClick={() => onCopySeatHandoff(selectedSeat)}
                    />
                    <OpenWithMenu
                      iconOnly
                      targetKind="dir"
                      title={`打开方式：${selectedSeat.worktreeName}`}
                      onOpen={appId => onOpenFile?.(selectedSeat.projectId, selectedSeat.worktreeId, appId, ".")}
                    />
                    {onOpenFolder ? (
                      <IconButton
                        icon={IconFolder}
                        size="compact"
                        label="在资源管理器中打开目录"
                        onClick={() => onOpenFolder(selectedSeat.projectId, selectedSeat.worktreeId)}
                      />
                    ) : null}
                  </div>
                </header>

                {/* Scrollable Intervention Body */}
                <div className="pj-hub-inspector-scroll">
                  {/* Blocker Callout (only when action is genuinely required) */}
                  {selectedSeat.status === "needs_you" || selectedSeat.conflictCount > 0 || selectedSeat.governanceTripped ? (
                    <div className="pj-hub-callout" data-tone="error">
                      <IconAlertCircle size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
                      <div className="min-w-0 flex-1">
                        <div className="text-caption font-semibold text-foreground">{selectedSeat.statusLabel}</div>
                        {selectedSeat.statusDetail ? (
                          <div className="mt-0.5 text-micro text-muted-foreground">{selectedSeat.statusDetail}</div>
                        ) : null}
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {selectedSeat.conflictCount > 0 ? (
                          <Button
                            variant="secondary"
                            size="compact"
                            onClick={() => openSeatTarget(selectedSeat, "git", "worktrees")}
                          >
                            {"查看冲突"}
                          </Button>
                        ) : null}
                        <Button
                          variant="primary"
                          size="compact"
                          onClick={() => openSeatTarget(selectedSeat, selectedSeat.targetTab)}
                        >
                          {"立即处理"}
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  {/* 4-Stage Orca Pipeline Strip */}
                  <section className="pj-hub-stage-strip" aria-label="工作树推进阶段">
                    {seatStages(selectedSeat).map((st, idx) => (
                      <div key={st.id} className="pj-hub-stage-step" data-state={st.state}>
                        <div className="flex items-center gap-1.5">
                          <span className="pj-hub-stage-num tabular-nums">{idx + 1}</span>
                          <span className="truncate text-caption font-medium text-foreground">{st.label}</span>
                        </div>
                        <span className="truncate text-micro text-muted-foreground tabular-nums">{st.detail}</span>
                      </div>
                    ))}
                  </section>

                  {/* Quick Signal Summary + Scope Chips */}
                  <section className="pj-hub-section">
                    <div className="pj-hub-section-head">
                      <span className="text-caption font-semibold text-foreground">{"工作区事实与快捷审查"}</span>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {onStartReview ? (
                          <>
                            <Button
                              variant="ghost"
                              size="compact"
                              onClick={() => onStartReview(selectedSeat.projectId, "fast")}
                            >
                              {"增量审查"}
                            </Button>
                            <Button
                              variant="ghost"
                              size="compact"
                              onClick={() => onStartReview(selectedSeat.projectId, "frontend")}
                            >
                              {"视觉精审"}
                            </Button>
                            <Button
                              variant="ghost"
                              size="compact"
                              onClick={() => onStartReview(selectedSeat.projectId, "release")}
                            >
                              {"发版终审"}
                            </Button>
                          </>
                        ) : null}
                      </div>
                    </div>

                    <div className="pj-hub-facts-bar">
                      <span>{`改动 ${selectedSeat.dirtyCount}`}</span>
                      <span aria-hidden="true">·</span>
                      <span className={selectedSeat.conflictCount > 0 ? "text-destructive font-medium" : undefined}>
                        {`冲突 ${selectedSeat.conflictCount}`}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className={selectedSeat.scopeOverlapCount > 0 ? "pj-tone-warn font-medium" : undefined}>
                        {`范围重叠 ${selectedSeat.scopeOverlapCount}`}
                      </span>
                      {selectedSeat.ciFailedCount > 0 || selectedSeat.ciPassedCount > 0 || selectedSeat.ciPendingCount > 0 ? (
                        <>
                          <span aria-hidden="true">·</span>
                          <span className={selectedSeat.ciFailedCount > 0 ? "text-destructive font-medium" : undefined}>
                            {`CI 通过 ${selectedSeat.ciPassedCount} / 失败 ${selectedSeat.ciFailedCount}`}
                          </span>
                        </>
                      ) : null}
                      {selectedSeat.unresolvedReviewCount > 0 ? (
                        <>
                          <span aria-hidden="true">·</span>
                          <span className="pj-tone-warn font-medium">{`未决评论 ${selectedSeat.unresolvedReviewCount}`}</span>
                        </>
                      ) : null}
                    </div>

                    {selectedSeat.allowedPaths.length > 0 ? (
                      <div className="mt-2 flex flex-wrap items-center gap-1.5">
                        <span className="text-micro text-muted-foreground">{"任务范围"}</span>
                        {selectedSeat.allowedPaths.map(p => (
                          <code key={p} className="pj-pill pj-pill-neutral font-mono">
                            {p}
                          </code>
                        ))}
                      </div>
                    ) : null}
                  </section>

                  {/* Active Reviews for this seat's project */}
                  {selectedSeatReviews.length > 0 ? (
                    <section className="pj-hub-section">
                      <div className="pj-hub-section-head">
                        <span className="text-caption font-semibold text-foreground">
                          {`进行中的独立审查 (${selectedSeatReviews.length})`}
                        </span>
                      </div>
                      <div className="flex flex-col">
                        {selectedSeatReviews.map(sess => (
                          <HairlineRow
                            key={sess.sessionId}
                            leading={<IconShieldCheck size={14} aria-hidden="true" />}
                            title={sess.title}
                            meta={`第 ${sess.currentRound}/${sess.maxRounds} 轮 · P0 ${sess.counts.p0} / P1 ${sess.counts.p1}`}
                            trailing={
                              <>
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  onClick={() => {
                                    if (onInspectReview) onInspectReview(sess);
                                    else openSeatTarget(selectedSeat, "governance");
                                  }}
                                >
                                  {"查看账本"}
                                </Button>
                                <InlineConfirmAction
                                  label="取消"
                                  confirmLabel="确认取消"
                                  busy={cancellingId === sess.sessionId}
                                  onConfirm={() => handleCancelReview(sess)}
                                />
                              </>
                            }
                          />
                        ))}
                      </div>
                    </section>
                  ) : null}

                  {/* Project-Scoped Agent Workspace Bus (Decisions / Plans / Todos / Findings / Consensus) */}
                  {selectedSeatItems.length > 0 ? (
                    <section className="pj-hub-section">
                      <AgentSurfaceSlot
                        page="projects.board"
                        items={selectedSeatItems}
                        projectId={selectedSeat.projectId}
                        showClosed={false}
                        includeFallbackUnmounted
                        onChanged={onRefreshMesh}
                        onOpenFile={
                          onOpenFile
                            ? (pid, wtId, relPath, line) => onOpenFile(pid, wtId, "system", relPath, line)
                            : undefined
                        }
                        onNavigatePage={target => {
                          if (onNavigatePage) onNavigatePage(target);
                          else if (target === "projects.governance") openSeatTarget(selectedSeat, "governance");
                          else if (target === "projects.storage") onNavigateStorage();
                        }}
                        onRunGovernanceTier={onRunGovernanceTier}
                        onOpenStylePanel={onOpenStylePanel}
                        onBuildHandoff={sessKey =>
                          setHandoffTarget({
                            projectId: selectedSeat.projectId,
                            projectName: selectedSeat.projectName,
                            worktreeId: selectedSeat.worktreeId,
                            sessionKey: sessKey ?? null,
                          })
                        }
                        onOpenAddLesson={() => setSelection({ kind: "lessons" })}
                        onOpenAgentTerminal={(agentId, pid, wtId) => {
                          if (!bridge?.meshLaunchAgentTerminal) return;
                          void bridge.meshLaunchAgentTerminal(pid, agentId, { worktreeId: wtId }).then(res => {
                            if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
                          });
                        }}
                      />
                    </section>
                  ) : null}

                  {/* Recent MCP / Hook activity for this project */}
                  {selectedSeatActivities.length > 0 ? (
                    <section className="pj-hub-section">
                      <div className="pj-hub-section-head">
                        <span className="text-caption font-semibold text-foreground">
                          {`最近动态 (${selectedSeatActivities.length})`}
                        </span>
                      </div>
                      <div className="flex flex-col">
                        {selectedSeatActivities.slice(0, 8).map(act => (
                          <div key={act.id} className="pj-mesh-activity-row">
                            <AgentMark agent={act.agent} variant="icon" size={14} />
                            <span className="min-w-0 flex-1 truncate text-micro text-foreground" title={act.summary}>
                              {act.summary}
                            </span>
                            <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                              {formatRunWhen(act.timestamp)}
                            </span>
                          </div>
                        ))}
                      </div>
                    </section>
                  ) : null}
                </div>
              </div>
            ) : (
              /* === GLOBAL AGENT INTERVENTION OVERVIEW === */
              <div className="pj-hub-inspector-inner" data-hub-overview>
                {/* Top Metrics & Toolbar Bar */}
                <header className="pj-hub-overview-bar">
                  <div className="flex min-w-0 flex-wrap items-center gap-x-5 gap-y-2">
                    <button
                      type="button"
                      className="pj-hub-stat"
                      onClick={() => {
                        setFleetFilter("attention");
                        setItemFilter("decision");
                      }}
                    >
                      <span className="text-micro text-muted-foreground">{"待你拍板"}</span>
                      <span
                        className={
                          "text-subtitle font-semibold tabular-nums " +
                          (pendingDecisions.length > 0 ? "text-destructive" : "text-foreground")
                        }
                      >
                        {pendingDecisions.length}
                      </span>
                    </button>
                    <button
                      type="button"
                      className="pj-hub-stat"
                      onClick={() => {
                        if (needsYouSeats[0]) setSelection({ kind: "seat", key: seatKey(needsYouSeats[0]) });
                        else setFleetFilter("attention");
                      }}
                    >
                      <span className="text-micro text-muted-foreground">{"需介入工作树"}</span>
                      <span
                        className={
                          "text-subtitle font-semibold tabular-nums " +
                          (needsYouSeats.length > 0 ? "text-destructive" : "text-foreground")
                        }
                      >
                        {needsYouSeats.length}
                      </span>
                    </button>
                    <button
                      type="button"
                      className="pj-hub-stat"
                      onClick={() => {
                        if (activeFleetSeats[0]) setSelection({ kind: "seat", key: seatKey(activeFleetSeats[0]) });
                        else setFleetFilter("active");
                      }}
                    >
                      <span className="text-micro text-muted-foreground">{"活跃工作树"}</span>
                      <span className="text-subtitle font-semibold text-foreground tabular-nums">
                        {activeFleetSeats.length}
                      </span>
                    </button>
                    <button type="button" className="pj-hub-stat" onClick={onOpenConnect}>
                      <span className="text-micro text-muted-foreground">{"已接通 Agent"}</span>
                      <span className="text-subtitle font-semibold text-foreground tabular-nums">
                        {connectedAgents.length}
                      </span>
                    </button>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    {activeProject ? (
                      <Button
                        variant="secondary"
                        size="compact"
                        leadingIcon={IconSend}
                        onClick={() =>
                          setHandoffTarget({
                            projectId: activeProject.id,
                            projectName: activeProject.name,
                          })
                        }
                      >
                        {"生成交接包"}
                      </Button>
                    ) : null}
                    <Button
                      variant="ghost"
                      size="compact"
                      leadingIcon={IconSparkles}
                      onClick={() =>
                        void copyPlainText(
                          BUILD_CUSTOM_VIEW_PROMPT,
                          "已复制新建自定义工作面指令，粘贴给任意 Agent 即可生成",
                        )
                      }
                    >
                      {"新建工作面"}
                    </Button>
                    <Button
                      variant="ghost"
                      size="compact"
                      leadingIcon={IconPalette}
                      onClick={onOpenStylePanel}
                    >
                      {"界面风格"}
                    </Button>
                    <IconButton
                      icon={IconRefresh}
                      size="compact"
                      label="刷新中枢状态"
                      disabled={meshLoading || boardLoading}
                      onClick={() => void onRefreshMesh()}
                    />
                  </div>
                </header>

                {/* Filter Strip */}
                <div className="pj-hub-subbar">
                  <Segmented
                    size="compact"
                    value={itemFilter}
                    onChange={v => setItemFilter(v as ItemFilter)}
                    aria-label="按协同内容类型筛选"
                    items={[
                      { value: "all", label: "全部" },
                      {
                        value: "decision",
                        label: "待拍板",
                        count: pendingDecisions.length > 0 ? String(pendingDecisions.length) : undefined,
                        countTone: pendingDecisions.length > 0 ? "danger" : undefined,
                      },
                      { value: "plan_todo", label: "计划与待办" },
                      { value: "finding", label: "新发现" },
                      { value: "consensus", label: "共识风格" },
                    ]}
                  />
                  <Button variant="ghost" size="compact" onClick={() => setShowClosed(v => !v)}>
                    {showClosed ? "隐藏已完结" : "查看已完结"}
                  </Button>
                </div>

                {/* Scrollable Overview Content */}
                <div className="pj-hub-inspector-scroll">
                  {/* Context Window Health Alert Strip (zero-noise: renders only when sessions need attention) */}
                  <ContextHealthStrip
                    summary={contextHealth}
                    onInspectBloat={item => setBloatSessionKey(item.sessionKey)}
                    onHandoff={item =>
                      setHandoffTarget({
                        projectId: activeProject?.id ?? null,
                        projectName: item.projectName ?? activeProject?.name ?? null,
                        sessionKey: item.sessionKey,
                        sessionTitle: item.title,
                      })
                    }
                  />

                  {/* Pinned page_slot custom views targeting projects.board */}
                  {customViews
                    .filter(
                      cv =>
                        cv.view.mount.kind === "page_slot" &&
                        cv.view.mount.page === "projects.board" &&
                        cv.resolvedBlocks.length > 0,
                    )
                    .map(cv => (
                      <section key={cv.view.id} className="pj-hub-section" data-hub-slot-view={cv.view.id}>
                        <div className="pj-hub-section-head">
                          <span className="inline-flex items-center gap-1.5 text-caption font-semibold text-foreground">
                            <CustomViewIcon icon={cv.view.icon} size={14} />
                            <span>{cv.view.title}</span>
                            {cv.view.pendingConfirm ? (
                              <span className="pj-pill pj-pill-warn">{"待确认"}</span>
                            ) : null}
                          </span>
                          <Button
                            variant="ghost"
                            size="compact"
                            onClick={() => setSelection({ kind: "view", id: cv.view.id })}
                          >
                            {"管理工作面"}
                          </Button>
                        </div>
                        <DeclarativeSurfaceRenderer
                          blocks={cv.resolvedBlocks}
                          onOpenFile={
                            onOpenFile && (cv.view.projectId ?? activeProject?.id)
                              ? (relPath, line) =>
                                  onOpenFile(
                                    (cv.view.projectId ?? activeProject?.id)!,
                                    null,
                                    "system",
                                    relPath,
                                    line,
                                  )
                              : undefined
                          }
                          onAction={act => {
                            const pid = cv.view.projectId ?? activeProject?.id ?? null;
                            switch (act.intent) {
                              case "refresh_view":
                                void onRefreshMesh();
                                break;
                              case "copy_text":
                                if (act.value) void copyPlainText(act.value, "已复制");
                                break;
                              case "open_file":
                                if (act.value && pid && onOpenFile) onOpenFile(pid, null, "system", act.value, act.line);
                                break;
                              case "navigate_page":
                                if (act.value) {
                                  if (onNavigatePage) onNavigatePage(act.value);
                                  else if (act.value === "projects.governance") onNavigateGovernance();
                                  else if (act.value === "projects.storage") onNavigateStorage();
                                }
                                break;
                              case "run_governance_tier": {
                                const tier = act.value === "full" || act.value === "pre_commit" ? act.value : "quick";
                                onRunGovernanceTier?.(tier);
                                break;
                              }
                              case "open_storage_cleanup":
                                if (onNavigatePage) onNavigatePage("projects.storage");
                                else onNavigateStorage();
                                break;
                              case "open_style_panel":
                                onOpenStylePanel?.();
                                break;
                              case "build_handoff":
                                setHandoffTarget({
                                  projectId: pid,
                                  projectName: activeProject?.name ?? null,
                                  sessionKey: act.value ?? null,
                                });
                                break;
                              case "add_lesson":
                                setSelection({ kind: "lessons" });
                                break;
                              case "open_agent_terminal": {
                                const targetAgent = act.value?.trim() || "claude";
                                if (pid && bridge?.meshLaunchAgentTerminal) {
                                  void bridge.meshLaunchAgentTerminal(pid, targetAgent, {}).then(res => {
                                    if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
                                  });
                                } else {
                                  toast.show("请先选择一个项目再打开 Agent 终端", { tone: "warn" });
                                }
                                break;
                              }
                              default:
                                break;
                            }
                          }}
                        />
                      </section>
                    ))}

                  {/* Immediate Attention Worktrees Strip (never leaves overview hollow when worktrees need you!) */}
                  {itemFilter === "all" && needsYouSeats.length > 0 ? (
                    <section className="pj-hub-section" data-hub-overview-attention>
                      <div className="pj-hub-section-head">
                        <span className="text-caption font-semibold text-foreground">
                          {`需要介入的工作树 (${needsYouSeats.length})`}
                        </span>
                      </div>
                      <div className="flex flex-col">
                        {needsYouSeats.map(seat => (
                          <HairlineRow
                            key={seatKey(seat)}
                            leading={<span className="pj-seat-dot" data-tone="err" aria-hidden="true" />}
                            title={
                              <span className="inline-flex flex-wrap items-center gap-2">
                                <span>{`${seat.projectName} · ${seat.taskTitle || seat.branch || seat.worktreeName}`}</span>
                                <span className="pj-pill pj-pill-error">{seat.statusLabel}</span>
                              </span>
                            }
                            meta={
                              <>
                                <span className="font-mono">{seat.branch || "detached"}</span>
                                {seat.dirtyCount > 0 ? <span className="tabular-nums">{`${seat.dirtyCount} 处改动`}</span> : null}
                                {seat.estimatedCostUsd > 0 ? <span className="tabular-nums">{`$${seat.estimatedCostUsd.toFixed(2)}`}</span> : null}
                              </>
                            }
                            trailing={
                              <>
                                <Button
                                  variant="secondary"
                                  size="compact"
                                  onClick={() => setSelection({ kind: "seat", key: seatKey(seat) })}
                                >
                                  {"介入处理"}
                                </Button>
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  trailingIcon={IconArrowRight}
                                  onClick={() => openSeatTarget(seat, seat.targetTab)}
                                >
                                  {"去工作台"}
                                </Button>
                              </>
                            }
                          />
                        ))}
                      </div>
                    </section>
                  ) : null}

                  {/* Active Reviews */}
                  {activeReviews.length > 0 ? (
                    <section className="pj-hub-section" data-board-active-reviews>
                      <div className="pj-hub-section-head">
                        <span className="text-caption font-semibold text-foreground">
                          {`活跃审查闭环 (${activeReviews.length})`}
                        </span>
                      </div>
                      <div className="flex flex-col">
                        {activeReviews.slice(0, 5).map(sess => (
                          <HairlineRow
                            key={sess.sessionId}
                            leading={<IconShieldCheck size={14} aria-hidden="true" />}
                            title={
                              <span className="inline-flex flex-wrap items-center gap-2">
                                <span>{sess.title}</span>
                                <span
                                  className="kit-status-tag"
                                  data-tone={
                                    sess.status === "escalated"
                                      ? "error"
                                      : sess.status === "in_progress"
                                        ? "accent"
                                        : "neutral"
                                  }
                                >
                                  {sess.status === "escalated"
                                    ? "需你决定"
                                    : sess.status === "waiting_for_agent" || sess.status === "open"
                                      ? "待 Agent 接单"
                                      : "进行中"}
                                </span>
                              </span>
                            }
                            meta={`${sess.projectName} · 第 ${sess.currentRound}/${sess.maxRounds} 轮`}
                            trailing={
                              <>
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  trailingIcon={IconArrowRight}
                                  onClick={() => {
                                    if (onInspectReview) onInspectReview(sess);
                                    else onNavigateGovernance();
                                  }}
                                >
                                  {"查看账本"}
                                </Button>
                                <InlineConfirmAction
                                  label="取消"
                                  confirmLabel="确认取消"
                                  busy={cancellingId === sess.sessionId}
                                  onConfirm={() => handleCancelReview(sess)}
                                />
                              </>
                            }
                          />
                        ))}
                      </div>
                    </section>
                  ) : null}

                  {/* Program-Level Agent Workspace Surface */}
                  {visibleBoardItems.length > 0 ? (
                    <section className="pj-hub-section">
                      <AgentSurfaceSlot
                        page="projects.board"
                        items={workspaceItems}
                        projectId={project?.id ?? null}
                        filterKind={itemFilter}
                        showClosed={showClosed}
                        includeFallbackUnmounted
                        onChanged={onRefreshMesh}
                        onOpenFile={
                          onOpenFile
                            ? (pid, wtId, relPath, line) => onOpenFile(pid, wtId, "system", relPath, line)
                            : undefined
                        }
                        onNavigatePage={target => {
                          if (onNavigatePage) onNavigatePage(target);
                          else if (target === "projects.governance") onNavigateGovernance();
                          else if (target === "projects.storage") onNavigateStorage();
                        }}
                        onRunGovernanceTier={onRunGovernanceTier}
                        onOpenStylePanel={onOpenStylePanel}
                        onBuildHandoff={sessKey =>
                          setHandoffTarget({
                            projectId: project?.id ?? activeProject?.id ?? null,
                            projectName: project?.name ?? activeProject?.name ?? null,
                            sessionKey: sessKey ?? null,
                          })
                        }
                        onOpenAddLesson={() => setSelection({ kind: "lessons" })}
                        onOpenAgentTerminal={(agentId, pid, wtId) => {
                          if (!bridge?.meshLaunchAgentTerminal) return;
                          void bridge.meshLaunchAgentTerminal(pid, agentId, { worktreeId: wtId }).then(res => {
                            if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
                          });
                        }}
                      />
                    </section>
                  ) : boardItems.length > 0 ? (
                    <div className="py-6">
                      <EmptyState
                        message={itemFilter !== "all" ? "当前筛选下没有内容。" : "所有协同事项均已完结。"}
                        action={
                          <div className="flex flex-wrap items-center gap-2">
                            {itemFilter !== "all" ? (
                              <Button variant="secondary" size="compact" onClick={() => setItemFilter("all")}>
                                {"显示全部"}
                              </Button>
                            ) : null}
                            {!showClosed ? (
                              <Button variant="ghost" size="compact" onClick={() => setShowClosed(true)}>
                                {"查看已完结"}
                              </Button>
                            ) : null}
                          </div>
                        }
                      />
                    </div>
                  ) : (
                    /* Actionable Hub Launchpad when no workspace items exist yet */
                    <section className="pj-hub-section" data-hub-launchpad>
                      <div className="pj-hub-section-head">
                        <span className="text-caption font-semibold text-foreground">{"Agent 协同空间"}</span>
                        <span className="text-micro text-muted-foreground">
                          {"外部 Agent 通过 MCP 同步的计划、待拍板与新发现会实时落在这里"}
                        </span>
                      </div>
                      <div className="flex flex-col">
                        <HairlineRow
                          leading={<IconPlugConnected size={14} aria-hidden="true" />}
                          title={connectedAgents.length > 0 ? "管理本机 Agent 连接与护栏" : "先连接一个本机 Agent"}
                          meta={
                            connectedAgents.length > 0
                              ? `已接通 ${connectedAgents.map(a => a.label).slice(0, 4).join("、")}`
                              : "支持自动识别全部已安装工具，写入前自动备份"
                          }
                          trailing={
                            <Button
                              variant={connectedAgents.length === 0 ? "primary" : "secondary"}
                              size="compact"
                              onClick={onOpenConnect}
                            >
                              {connectedAgents.length === 0 ? "立即连接" : "连接管理"}
                            </Button>
                          }
                        />
                        {onOpenCreateWorktree ? (
                          <HairlineRow
                            leading={<IconGitFork size={14} aria-hidden="true" />}
                            title="分配隔离工作树并行开发"
                            meta="为不同 Agent 分配独立分支与允许修改目录，避免工作区冲突"
                            trailing={
                              <Button variant="secondary" size="compact" onClick={onOpenCreateWorktree}>
                                {"分配工作树"}
                              </Button>
                            }
                          />
                        ) : null}
                        <HairlineRow
                          leading={<IconChecks size={14} aria-hidden="true" />}
                          title="发起代码检查或视觉独立精审"
                          meta={activeProject ? `当前目标：${activeProject.name}` : "在代码检查页触发专项闭环"}
                          trailing={
                            <Button variant="ghost" size="compact" trailingIcon={IconArrowRight} onClick={onNavigateGovernance}>
                              {"去代码检查"}
                            </Button>
                          }
                        />
                      </div>
                    </section>
                  )}

                  {/* Collapsible Recent Live MCP & Hook Activity */}
                  {activities.length > 0 ? (
                    <section className="pj-hub-section">
                      <button
                        type="button"
                        aria-expanded={activityOpen}
                        onClick={() => setActivityOpen(v => !v)}
                        className="pj-hub-activity-toggle"
                      >
                        <span className="inline-flex items-center gap-1.5 tabular-nums">
                          <TreeChevron open={activityOpen} />
                          <span>{`最近 MCP 与护栏动态 (${activities.length})`}</span>
                        </span>
                      </button>
                      {activityOpen ? (
                        <div className="flex flex-col pt-1">
                          {activities.slice(0, 12).map(act => (
                            <div key={act.id} className="pj-mesh-activity-row">
                              <AgentMark agent={act.agent} variant="icon" size={14} />
                              <span className="min-w-0 flex-1 truncate text-micro text-foreground" title={act.summary}>
                                {act.summary}
                              </span>
                              <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                                {formatRunWhen(act.timestamp)}
                              </span>
                            </div>
                          ))}
                        </div>
                      ) : null}
                    </section>
                  ) : null}
                </div>
              </div>
            )}
          </section>
        }
      />

      <SessionBloatSheet
        open={Boolean(bloatSessionKey)}
        onOpenChange={open => {
          if (!open) setBloatSessionKey(null);
        }}
        sessionKey={bloatSessionKey}
        onStartHandoff={(sk, title) =>
          setHandoffTarget({
            projectId: activeProject?.id ?? null,
            projectName: activeProject?.name ?? null,
            sessionKey: sk,
            sessionTitle: title,
          })
        }
      />

      <HandoffBundleSheet
        open={Boolean(handoffTarget)}
        onOpenChange={open => {
          if (!open) setHandoffTarget(null);
        }}
        projectId={handoffTarget?.projectId ?? activeProject?.id ?? null}
        projectName={handoffTarget?.projectName ?? activeProject?.name ?? null}
        worktreeId={handoffTarget?.worktreeId ?? null}
        sessionKey={handoffTarget?.sessionKey ?? null}
        sessionTitle={handoffTarget?.sessionTitle ?? null}
      />
    </div>
  );
}
